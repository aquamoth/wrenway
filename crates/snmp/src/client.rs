//! The client: reads values from one agent, with one community, and writes one when asked.

use std::{
    net::SocketAddr,
    sync::atomic::{AtomicI32, Ordering},
    time::Duration,
};

use rasn_snmp::v2::{GetNextRequest, GetRequest, Pdu, Pdus, SetRequest, VarBind, VarBindValue};
use tokio::net::UdpSocket;

use crate::{Answer, Oid, Value, answer_of, message, object_identifier, syntax};

/// Why a request got no answer, or was refused.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Nothing answered within the time allowed: nothing is there, it doesn't speak SNMP, or it
    /// doesn't answer this community (an agent drops a request with a community it hasn't without a
    /// word).
    #[error("no answer")]
    NoAnswer,
    /// The socket failed, or the system said nothing listens there (on the loopback it says so at
    /// once).
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// It answered with an error (`error-status`): such as 2, `noSuchName`, from an SNMPv1 agent, or,
    /// to a `SET`, 6 (`noAccess`), 4 (`readOnly`), 16 (`authorizationError`) or 17 (`notWritable`)
    /// from one whose community may not write.
    #[error("error-status {0}")]
    Status(u32),
    /// It answered with a message that doesn't read.
    #[error("refused: {0}")]
    Refused(String),
}

/// A client of one agent, at one address and port, with one community.
pub struct Client {
    socket: UdpSocket,
    community: Vec<u8>,
    timeout: Duration,
    next_request: AtomicI32,
}

impl Client {
    /// A client of the agent at `agent`, with `community`, which waits at most `timeout` for each
    /// answer.
    pub async fn connect(agent: SocketAddr, community: &str, timeout: Duration) -> Result<Client, Error> {
        let local: SocketAddr = match agent {
            SocketAddr::V4(_) => ([0, 0, 0, 0], 0).into(),
            SocketAddr::V6(_) => ([0u16; 8], 0).into(),
        };
        let socket = UdpSocket::bind(local).await?;
        // Connected, so only the agent's answers arrive, and the system's word that nothing listens
        // there ends the wait at once.
        socket.connect(agent).await?;
        Ok(Client { socket, community: community.as_bytes().to_vec(), timeout, next_request: AtomicI32::new(1) })
    }

    /// The values of `oids`, one answer for each, in the same order.
    pub async fn get(&self, oids: &[Oid]) -> Result<Vec<Answer>, Error> {
        let binds = oids.iter().map(|oid| (oid, VarBindValue::Unspecified)).collect();
        self.ask(binds, |pdu| Pdus::GetRequest(GetRequest(pdu))).await
    }

    /// The value after each of `oids`, in the agent's order: one answer for each, in the same order.
    /// Walking a table is asking again with the identifiers each answer named.
    pub async fn get_next(&self, oids: &[Oid]) -> Result<Vec<Answer>, Error> {
        let binds = oids.iter().map(|oid| (oid, VarBindValue::Unspecified)).collect();
        self.ask(binds, |pdu| Pdus::GetNextRequest(GetNextRequest(pdu))).await
    }

    /// Sets each of `values`, as one request, and gives the values the agent answered with. An agent
    /// whose community may not write refuses it with an error ([`Error::Status`]); one that drops
    /// it is no answer.
    pub async fn set(&self, values: &[(Oid, Value)]) -> Result<Vec<Answer>, Error> {
        let binds = values.iter().map(|(oid, value)| (oid, syntax(value))).collect();
        self.ask(binds, |pdu| Pdus::SetRequest(SetRequest(pdu))).await
    }

    /// Every value under `column`, in the agent's order, each with the identifier it is at, at most
    /// `most` of them: a walk with `GETNEXT` until the answer leaves the column. An agent that has
    /// none answers with none; one that stops answering partway gives what it gave until then.
    pub async fn walk(&self, column: &Oid, most: usize) -> Result<Vec<(Oid, crate::Value)>, Error> {
        let mut rows = Vec::new();
        let mut at = column.clone();
        while rows.len() < most {
            let answer = match self.get_next(std::slice::from_ref(&at)).await {
                Ok(mut answers) => answers.remove(0),
                Err(e) if rows.is_empty() => return Err(e),
                Err(_) => break,
            };
            let Answer::Value(name, value) = answer else { break };
            // An agent answers in order; one that doesn't move on would be walked for ever.
            if !column.contains(&name) || name <= at {
                break;
            }
            at = name.clone();
            rows.push((name, value));
        }
        Ok(rows)
    }

    async fn ask(
        &self,
        binds: Vec<(&Oid, VarBindValue)>,
        request: impl FnOnce(Pdu) -> Pdus,
    ) -> Result<Vec<Answer>, Error> {
        let request_id = self.next_request.fetch_add(1, Ordering::Relaxed);
        let asked = binds.len();
        let variable_bindings =
            binds.into_iter().map(|(oid, value)| VarBind { name: object_identifier(oid), value }).collect();
        let pdu = Pdu { request_id, error_status: Pdu::ERROR_STATUS_NO_ERROR, error_index: 0, variable_bindings };
        let bytes =
            rasn::ber::encode(&message(&self.community, request(pdu))).map_err(|e| Error::Refused(e.to_string()))?;
        self.socket.send(&bytes).await?;
        let answer =
            tokio::time::timeout(self.timeout, self.response(request_id)).await.map_err(|_| Error::NoAnswer)??;
        if answer.error_status != Pdu::ERROR_STATUS_NO_ERROR {
            return Err(Error::Status(answer.error_status));
        }
        if answer.variable_bindings.len() != asked {
            return Err(Error::Refused("an answer for another number of values".into()));
        }
        Ok(answer.variable_bindings.into_iter().map(answer_of).collect())
    }

    /// The answer to request `id`. Anything else that arrives meanwhile, such as a late answer to an
    /// earlier request, is passed over.
    async fn response(&self, id: i32) -> Result<Pdu, Error> {
        let mut buffer = vec![0; 65_535];
        loop {
            let n = self.socket.recv(&mut buffer).await?;
            let Ok(message) = rasn::ber::decode::<rasn_snmp::v2c::Message<Pdus>>(&buffer[..n]) else { continue };
            if let Pdus::Response(response) = message.data
                && response.0.request_id == id
            {
                return Ok(response.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr};

    use super::*;
    use crate::{
        Access, Agent, PUBLIC,
        mib::{IF_TYPE, SYS_DESCR, SYS_NAME, SYS_SERVICES},
    };

    fn switch() -> Agent {
        Agent::new([
            (Oid::new(SYS_DESCR), Value::text("Example GS-8")),
            (Oid::new(SYS_NAME), Value::text("hall-switch")),
            (Oid::new(SYS_SERVICES), Value::Integer(2)),
            (Oid::new(IF_TYPE).child(&[1]), Value::Integer(6)),
            (Oid::new(IF_TYPE).child(&[2]), Value::Integer(6)),
        ])
    }

    /// An agent answering on a free port of 127.0.0.1, and a client of it.
    async fn serving(agent: Agent) -> Client {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let at = socket.local_addr().unwrap();
        tokio::spawn(agent.serve(socket));
        Client::connect(at, PUBLIC, Duration::from_secs(2)).await.unwrap()
    }

    #[tokio::test]
    async fn a_get_reads_each_value_asked_for_in_order() {
        let client = serving(switch()).await;

        let answers = client.get(&[Oid::new(SYS_NAME), Oid::new(SYS_SERVICES)]).await.unwrap();

        assert_eq!(
            answers,
            vec![
                Answer::Value(Oid::new(SYS_NAME), Value::text("hall-switch")),
                Answer::Value(Oid::new(SYS_SERVICES), Value::Integer(2)),
            ]
        );
    }

    #[tokio::test]
    async fn a_value_the_agent_does_not_have_is_missing() {
        let client = serving(switch()).await;

        let answers = client.get(&[Oid::new(&[1, 3, 6, 1, 2, 1, 1, 6, 0]), Oid::new(SYS_NAME)]).await.unwrap();

        assert_eq!(answers[0], Answer::Missing);
        assert_eq!(answers[1], Answer::Value(Oid::new(SYS_NAME), Value::text("hall-switch")));
    }

    #[tokio::test]
    async fn get_next_walks_a_column_and_past_the_end_of_it() {
        let client = serving(switch()).await;
        let column = Oid::new(IF_TYPE);

        let first = client.get_next(std::slice::from_ref(&column)).await.unwrap();
        assert_eq!(first, vec![Answer::Value(column.child(&[1]), Value::Integer(6))]);
        let second = client.get_next(&[column.child(&[1])]).await.unwrap();
        assert_eq!(second, vec![Answer::Value(column.child(&[2]), Value::Integer(6))]);
        let last = client.get_next(&[column.child(&[2])]).await.unwrap();
        assert_eq!(last, vec![Answer::Missing], "nothing after the last value");
    }

    #[tokio::test]
    async fn a_walk_reads_every_value_of_a_column_and_stops_at_its_end() {
        let client = serving(switch()).await;

        let rows = client.walk(&Oid::new(IF_TYPE), 100).await.unwrap();

        assert_eq!(
            rows,
            vec![
                (Oid::new(IF_TYPE).child(&[1]), Value::Integer(6)),
                (Oid::new(IF_TYPE).child(&[2]), Value::Integer(6))
            ]
        );
        assert_eq!(client.walk(&Oid::new(IF_TYPE), 1).await.unwrap().len(), 1, "at most as many as asked");
        assert_eq!(client.walk(&Oid::new(&[1, 3, 6, 1, 2, 1, 99]), 100).await.unwrap(), vec![], "a column it hasn't");
    }

    #[tokio::test]
    async fn a_gauge_reads_as_one() {
        let speed = Oid::new(crate::mib::IF_HIGH_SPEED).child(&[1]);
        let client = serving(Agent::new([(speed.clone(), Value::Gauge(1000))])).await;

        assert_eq!(
            client.get(std::slice::from_ref(&speed)).await.unwrap(),
            vec![Answer::Value(speed, Value::Gauge(1000))]
        );
    }

    #[tokio::test]
    async fn counters_read_as_counters_of_their_size() {
        let (small, big) =
            (Oid::new(crate::mib::IF_IN_OCTETS).child(&[1]), Oid::new(crate::mib::IF_HC_IN_OCTETS).child(&[1]));
        let client = serving(Agent::new([
            (small.clone(), Value::Counter32(u32::MAX)),
            (big.clone(), Value::Counter64(5_000_000_000)),
        ]))
        .await;

        assert_eq!(
            client.get(&[small.clone(), big.clone()]).await.unwrap(),
            vec![Answer::Value(small, Value::Counter32(u32::MAX)), Answer::Value(big, Value::Counter64(5_000_000_000))]
        );
    }

    #[tokio::test]
    async fn an_agent_that_counts_octets_serves_them_for_each_interface_rising_at_its_rate_and_32_bit_ones_wrap() {
        let agent = Agent::answering_as(crate::Kind::Switch, [2, 0, 0, 0, 0, 1], "hall", "Example GS-5");
        agent.counts_octets(false);
        agent.set_octets(1, (1 << 32) + 5, 7);
        let client = serving(agent.clone()).await;
        let (received, hc) =
            (Oid::new(crate::mib::IF_IN_OCTETS).child(&[1]), Oid::new(crate::mib::IF_HC_IN_OCTETS).child(&[1]));

        let answers = client.get(&[received.clone(), hc.clone()]).await.unwrap();
        assert_eq!(answers, vec![Answer::Value(received.clone(), Value::Counter32(5)), Answer::Missing]);

        agent.counts_octets(true);
        agent.traffic(1, 8_000_000_000, 0);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let answers = client.get(std::slice::from_ref(&hc)).await.unwrap();
        let Answer::Value(_, Value::Counter64(now)) = answers[0] else { panic!("{answers:?}") };
        assert!(now > (1 << 32) + 5 + 40_000_000, "a gigabyte a second rose by {}", now - (1 << 32) - 5);
    }

    #[tokio::test]
    async fn nothing_listening_on_the_loopback_is_no_answer_at_once() {
        // A port that was free a moment ago: the system says at once that nothing listens there.
        let free = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap().local_addr().unwrap();
        let client = Client::connect(free, PUBLIC, Duration::from_secs(30)).await.unwrap();

        let started = std::time::Instant::now();
        assert!(client.get(&[Oid::new(SYS_NAME)]).await.is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn an_agent_that_never_answers_is_no_answer_once_the_time_is_up() {
        // A socket that is there but never answers, as an agent reading with another community.
        let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let at: SocketAddr = silent.local_addr().unwrap();
        let client = Client::connect(at, PUBLIC, Duration::from_millis(100)).await.unwrap();

        assert!(matches!(client.get(&[Oid::new(SYS_NAME)]).await, Err(Error::NoAnswer)));
        drop(silent);
    }

    /// An agent answering on a free port of 127.0.0.1, with its location set, and where it is.
    async fn located() -> (Agent, SocketAddr) {
        let location = Oid::new(crate::mib::SYS_LOCATION);
        let agent = Agent::new([(Oid::new(SYS_NAME), Value::text("hall-switch")), (location, Value::text("hall"))]);
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let at = socket.local_addr().unwrap();
        tokio::spawn(agent.clone().serve(socket));
        (agent, at)
    }

    #[tokio::test]
    async fn a_set_with_a_community_that_may_write_changes_the_value() {
        let (agent, at) = located().await;
        let location = Oid::new(crate::mib::SYS_LOCATION);
        let client = Client::connect(at, PUBLIC, Duration::from_secs(2)).await.unwrap();

        let answers = client.set(&[(location.clone(), Value::text("attic"))]).await.unwrap();

        assert_eq!(answers, vec![Answer::Value(location.clone(), Value::text("attic"))]);
        assert_eq!(agent.value(&location), Some(Value::text("attic")));
    }

    #[tokio::test]
    async fn a_set_with_a_read_only_community_is_refused_with_no_access_and_changes_nothing() {
        let (agent, at) = located().await;
        let location = Oid::new(crate::mib::SYS_LOCATION);
        agent.communities([("kx7mq2r9tw4hb8np", Access::ReadOnly)]);
        let client = Client::connect(at, "kx7mq2r9tw4hb8np", Duration::from_secs(2)).await.unwrap();

        let refused = client.set(&[(location.clone(), Value::text("hall"))]).await;

        assert!(matches!(refused, Err(Error::Status(6))), "noAccess: {refused:?}");
        assert_eq!(agent.value(&location), Some(Value::text("hall")));
        let read = client.get(std::slice::from_ref(&location)).await.unwrap();
        assert_eq!(read, vec![Answer::Value(location, Value::text("hall"))], "it reads all the same");
    }

    #[tokio::test]
    async fn a_set_of_a_value_it_hasnt_or_of_another_kind_is_refused() {
        let (_, at) = located().await;
        let client = Client::connect(at, PUBLIC, Duration::from_secs(2)).await.unwrap();

        let missing = client.set(&[(Oid::new(&[1, 3, 6, 1, 2, 1, 1, 4, 0]), Value::text("someone"))]).await;
        let wrong = client.set(&[(Oid::new(SYS_NAME), Value::Integer(3))]).await;

        assert!(matches!(missing, Err(Error::Status(17))), "notWritable: {missing:?}");
        assert!(matches!(wrong, Err(Error::Status(7))), "wrongType: {wrong:?}");
    }

    #[tokio::test]
    async fn an_agent_set_up_with_another_community_no_longer_answers_public() {
        let (agent, at) = located().await;
        agent.communities([("kx7mq2r9tw4hb8np", Access::ReadOnly)]);
        let public = Client::connect(at, PUBLIC, Duration::from_millis(200)).await.unwrap();
        let own = Client::connect(at, "kx7mq2r9tw4hb8np", Duration::from_secs(2)).await.unwrap();

        assert!(matches!(public.get(&[Oid::new(SYS_NAME)]).await, Err(Error::NoAnswer)));
        assert_eq!(own.get(&[Oid::new(SYS_NAME)]).await.unwrap().len(), 1);
    }
}
