//! The client: reads values from one agent.

use std::{
    net::SocketAddr,
    sync::atomic::{AtomicI32, Ordering},
    time::Duration,
};

use rasn_snmp::v2::{GetNextRequest, GetRequest, Pdu, Pdus, VarBind, VarBindValue};
use tokio::net::UdpSocket;

use crate::{Answer, Oid, answer_of, message, object_identifier};

/// Why a read got no answer.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Nothing answered within the time allowed: nothing is there, it doesn't speak SNMP, or it
    /// reads with another community.
    #[error("no answer")]
    NoAnswer,
    /// The socket failed, or the system said nothing listens there (on the loopback it says so at
    /// once).
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// It answered, but with an error (`error-status`, such as 2 for `noSuchName` from an SNMPv1
    /// agent), or with a message that doesn't read.
    #[error("refused: {0}")]
    Refused(String),
}

/// A client of one agent, at one address and port.
pub struct Client {
    socket: UdpSocket,
    timeout: Duration,
    next_request: AtomicI32,
}

impl Client {
    /// A client of the agent at `agent`, which waits at most `timeout` for each answer.
    pub async fn connect(agent: SocketAddr, timeout: Duration) -> Result<Client, Error> {
        let local: SocketAddr = match agent {
            SocketAddr::V4(_) => ([0, 0, 0, 0], 0).into(),
            SocketAddr::V6(_) => ([0u16; 8], 0).into(),
        };
        let socket = UdpSocket::bind(local).await?;
        // Connected, so only the agent's answers arrive, and the system's word that nothing listens
        // there ends the wait at once.
        socket.connect(agent).await?;
        Ok(Client { socket, timeout, next_request: AtomicI32::new(1) })
    }

    /// The values of `oids`, one answer for each, in the same order.
    pub async fn get(&self, oids: &[Oid]) -> Result<Vec<Answer>, Error> {
        self.ask(oids, |pdu| Pdus::GetRequest(GetRequest(pdu))).await
    }

    /// The value after each of `oids`, in the agent's order: one answer for each, in the same order.
    /// Walking a table is asking again with the identifiers each answer named.
    pub async fn get_next(&self, oids: &[Oid]) -> Result<Vec<Answer>, Error> {
        self.ask(oids, |pdu| Pdus::GetNextRequest(GetNextRequest(pdu))).await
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

    async fn ask(&self, oids: &[Oid], request: impl FnOnce(Pdu) -> Pdus) -> Result<Vec<Answer>, Error> {
        let request_id = self.next_request.fetch_add(1, Ordering::Relaxed);
        let variable_bindings =
            oids.iter().map(|oid| VarBind { name: object_identifier(oid), value: VarBindValue::Unspecified }).collect();
        let pdu = Pdu { request_id, error_status: Pdu::ERROR_STATUS_NO_ERROR, error_index: 0, variable_bindings };
        let bytes = rasn::ber::encode(&message(request(pdu))).map_err(|e| Error::Refused(e.to_string()))?;
        self.socket.send(&bytes).await?;
        let answer =
            tokio::time::timeout(self.timeout, self.response(request_id)).await.map_err(|_| Error::NoAnswer)??;
        if answer.error_status != Pdu::ERROR_STATUS_NO_ERROR {
            return Err(Error::Refused(format!("error-status {}", answer.error_status)));
        }
        if answer.variable_bindings.len() != oids.len() {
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
        Agent, Value,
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
        Client::connect(at, Duration::from_secs(2)).await.unwrap()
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
    async fn nothing_listening_on_the_loopback_is_no_answer_at_once() {
        // A port that was free a moment ago: the system says at once that nothing listens there.
        let free = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap().local_addr().unwrap();
        let client = Client::connect(free, Duration::from_secs(30)).await.unwrap();

        let started = std::time::Instant::now();
        assert!(client.get(&[Oid::new(SYS_NAME)]).await.is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn an_agent_that_never_answers_is_no_answer_once_the_time_is_up() {
        // A socket that is there but never answers, as an agent reading with another community.
        let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let at: SocketAddr = silent.local_addr().unwrap();
        let client = Client::connect(at, Duration::from_millis(100)).await.unwrap();

        assert!(matches!(client.get(&[Oid::new(SYS_NAME)]).await, Err(Error::NoAnswer)));
        drop(silent);
    }
}
