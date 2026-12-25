//! The speed tests (#417): the box's own speed to the internet ([`internet`]), and one direction
//! between the box and a switch or an access point ([`node`]).
//!
//! **To the internet**, over the WAN port's interface alone, as the internet check goes
//! ([`crate::internet`]), against [`SERVER`]: how long connections take to open, then what
//! [`CONNECTIONS`] of them carry at once, down and then up ([`http`]). It is plain HTTP: what is sent is
//! only filler, and encrypting it would measure a small box's processor. The first second, while the
//! connections speed up, doesn't count. A phase ends after [`LONGEST`], or on a fast line once
//! [`ENOUGH`] has been carried: more tells no more, and the server turns away whoever asks for too much.
//!
//! **To a node**, with `iperf3`, whose server the node runs once for each direction ([`iperf`]).
//!
//! What a measurement is made of is pure ([`Meter`]); the sockets and `iperf3` are Linux only. A test
//! runs for as long as its stream is held: dropping it stops everything it started.

pub mod http;
pub mod iperf;

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// The server the box's internet is measured against: the one behind Cloudflare's own speed test, close
/// to most homes. It needs no account, and learns the household's public IP address, when a test ran and
/// how fast the line is.
pub const SERVER: &str = "speed.cloudflare.com";

/// How many connections carry a phase at once, so one slow one doesn't tell the line's speed.
pub const CONNECTIONS: usize = 4;

/// How long the connections speed up before a phase counts.
pub const WARM_UP: Duration = Duration::from_secs(1);

/// How long a phase lasts at most, its warm-up included.
pub const LONGEST: Duration = Duration::from_secs(8);

/// How much a phase carries before it may end early, and the shortest it then counted.
pub const ENOUGH: (u64, Duration) = (250_000_000, Duration::from_secs(1));

/// How often a running test says how fast it goes.
pub const EVERY: Duration = Duration::from_millis(250);

/// What a phase carried, over time.
#[derive(Debug)]
pub struct Meter {
    started: Instant,
    /// The bytes carried by the end of the warm-up, and when that was.
    warm: Option<(Instant, u64)>,
    /// The last readings, a second's worth and the one before.
    recent: VecDeque<(Instant, u64)>,
}

impl Meter {
    /// A phase that starts at `now`.
    pub fn new(now: Instant) -> Self {
        Meter { started: now, warm: None, recent: VecDeque::from([(now, 0)]) }
    }

    /// `bytes` were carried by `now`, since the phase started.
    pub fn read(&mut self, now: Instant, bytes: u64) {
        self.recent.push_back((now, bytes));
        while self.recent.len() > 2 && now - self.recent[1].0 >= Duration::from_secs(1) {
            self.recent.pop_front();
        }
        if self.warm.is_none() && now - self.started >= WARM_UP {
            self.warm = Some((now, bytes));
        }
    }

    /// How fast it goes now, in bits a second: over the last second or so.
    pub fn now(&self) -> u64 {
        rate(self.recent[0], self.recent[self.recent.len() - 1])
    }

    /// What it measured, in bits a second: since the warm-up; `None` while that is under a second.
    pub fn measured(&self) -> Option<u64> {
        let last = self.recent[self.recent.len() - 1];
        self.warm.filter(|warm| last.0 - warm.0 >= ENOUGH.1).map(|warm| rate(warm, last))
    }

    /// Whether the phase may end.
    pub fn over(&self) -> bool {
        let (now, bytes) = self.recent[self.recent.len() - 1];
        now - self.started >= LONGEST || bytes >= ENOUGH.0 && self.measured().is_some()
    }
}

/// The bits a second from one reading to another.
fn rate(from: (Instant, u64), to: (Instant, u64)) -> u64 {
    let seconds = (to.0 - from.0).as_secs_f64();
    if seconds <= 0.0 { 0 } else { (to.1.saturating_sub(from.1) as f64 * 8.0 / seconds) as u64 }
}

/// The middle one of `times`, in microseconds; `None` of none.
pub fn middle(mut times: Vec<Duration>) -> Option<u32> {
    times.sort_unstable();
    times.get(times.len() / 2).map(|t| u32::try_from(t.as_micros()).unwrap_or(u32::MAX))
}

#[cfg(target_os = "linux")]
pub use linux::{internet, node};

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        future::Future,
        net::{Ipv4Addr, SocketAddr},
        process::Stdio,
        sync::Arc,
        time::{Duration, Instant},
    };

    use futures_util::{StreamExt, stream::BoxStream};
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, BufReader},
        sync::mpsc,
        task::JoinSet,
        time::timeout,
    };
    use wrenway_hal::{HalError, SpeedPhase, SpeedProgress};

    use super::{
        CONNECTIONS, EVERY, Meter, SERVER,
        http::{self, Carried, Way},
        iperf::{self, Event},
        middle,
    };
    use crate::internet::{OPEN_WITHIN, resolve};

    /// Where a test says how it goes; closed once nobody listens.
    type Says = mpsc::Sender<Result<SpeedProgress, HalError>>;

    /// How many connections are opened to tell the delay by.
    const DELAYS: usize = 7;

    /// Measures the internet over `interface`, whose lease names the DNS servers `dns`.
    pub fn internet(interface: String, dns: Vec<Ipv4Addr>) -> BoxStream<'static, Result<SpeedProgress, HalError>> {
        streamed(async move |says: Says| {
            tell(&says, SpeedProgress::running(SpeedPhase::Delay, 0)).await?;
            let addresses = resolve(SERVER, &interface, &dns).await?;
            let way = Way { interface, to: SocketAddr::from((addresses[0], 80)), host: SERVER.into() };
            tell(&says, SpeedProgress::delay(delay(&says, &way).await?)).await?;
            for phase in [SpeedPhase::Download, SpeedPhase::Upload] {
                let measured = carried(&says, phase, &way).await?;
                tell(&says, SpeedProgress::measured(phase, measured)).await?;
            }
            Ok(())
        })
    }

    /// Runs `test` for as long as its stream is held. An error it ends with ends the stream.
    fn streamed<F>(test: impl FnOnce(Says) -> F) -> BoxStream<'static, Result<SpeedProgress, HalError>>
    where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        let (says, heard) = mpsc::channel(4);
        let running = test(says.clone());
        // Dropped with the stream, which stops the test.
        let mut tasks = JoinSet::new();
        tasks.spawn(async move {
            if let Err(why) = running.await {
                let _ = says.send(Err(HalError::Failed(why))).await;
            }
        });
        futures_util::stream::unfold((heard, tasks), |(mut heard, tasks)| async move {
            heard.recv().await.map(|item| (item, (heard, tasks)))
        })
        .boxed()
    }

    /// Says `progress`, unless nobody listens any more.
    async fn tell(says: &Says, progress: SpeedProgress) -> Result<(), String> {
        says.send(Ok(progress)).await.map_err(|_| "nobody listens".into())
    }

    /// A round trip to the server, in microseconds: the middle one of how long connections take to open.
    async fn delay(says: &Says, way: &Way) -> Result<u32, String> {
        let mut times = Vec::new();
        for _ in 0..DELAYS {
            let started = Instant::now();
            timeout(OPEN_WITHIN, way.open())
                .await
                .map_err(|_| format!("no_answer: {} didn't answer within {} s", way.host, OPEN_WITHIN.as_secs()))??;
            times.push(started.elapsed());
            tell(says, SpeedProgress::running(SpeedPhase::Delay, 0)).await?;
        }
        Ok(middle(times).unwrap_or_default())
    }

    /// Fills the line in one direction, and gives the bits a second it carried.
    async fn carried(says: &Says, phase: SpeedPhase, way: &Way) -> Result<u64, String> {
        let mut connections = JoinSet::new();
        let counted: Vec<Arc<Carried>> = (0..CONNECTIONS).map(|_| Arc::default()).collect();
        for counted in &counted {
            let (way, counted) = (way.clone(), counted.clone());
            connections.spawn(async move {
                match phase {
                    SpeedPhase::Upload => http::upload(&way, &counted).await,
                    _ => http::download(&way, &counted).await,
                }
            });
        }
        let mut meter = Meter::new(Instant::now());
        let mut ticks = tokio::time::interval(EVERY);
        let mut why = None;
        while !meter.over() {
            tokio::select! {
                _ = ticks.tick() => {
                    meter.read(Instant::now(), counted.iter().map(|c| c.bytes()).sum());
                    tell(says, SpeedProgress::running(phase, meter.now())).await?;
                }
                // A connection only ends because it failed. The others go on; once none does, what was
                // measured by then stands.
                Some(ended) = connections.join_next() => {
                    why = Some(ended.unwrap_or_else(|e| e.to_string()));
                    if connections.is_empty() {
                        break;
                    }
                }
            }
        }
        match (meter.measured(), why) {
            (Some(0) | None, Some(why)) => Err(why),
            (Some(0) | None, None) => Err(format!("no_answer: nothing came through to {}", way.host)),
            (Some(measured), _) => Ok(measured),
        }
    }

    /// Measures one direction to the iperf3 server at `address`:`port`: from it with `upload`.
    pub fn node(address: Ipv4Addr, port: u16, upload: bool) -> BoxStream<'static, Result<SpeedProgress, HalError>> {
        let phase = if upload { SpeedPhase::Upload } else { SpeedPhase::Download };
        streamed(async move |says: Says| {
            let until = Instant::now() + iperf::SERVES_WITHIN;
            loop {
                match iperf3(&says, phase, &iperf::arguments(address, port, upload)).await? {
                    Ok(measured) => return tell(&says, SpeedProgress::measured(phase, measured)).await,
                    // Its server is only just starting.
                    Err(why) if iperf::refused(&why) && Instant::now() < until => {
                        tokio::time::sleep(EVERY).await;
                    }
                    Err(why) if iperf::unanswered(&why) => return Err(format!("no_answer: {why}")),
                    Err(why) => return Err(why),
                }
            }
        })
    }

    /// One run of `iperf3`: what it measured, or why it didn't.
    async fn iperf3(says: &Says, phase: SpeedPhase, arguments: &[String]) -> Result<Result<u64, String>, String> {
        let mut child = tokio::process::Command::new("iperf3")
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("can't run iperf3: {e}"))?;
        let mut lines = BufReader::new(child.stdout.take().ok_or("iperf3 has no output")?).lines();
        let mut ticks = tokio::time::interval(Duration::from_millis(500));
        let (mut now, mut ended) = (0, None);
        loop {
            tokio::select! {
                line = lines.next_line() => match line.map_err(|e| format!("iperf3: {e}"))? {
                    None => break,
                    Some(line) => match iperf::event(&line) {
                        Some(Event::Now(bits)) => now = bits,
                        Some(Event::Measured(bits)) => ended = Some(Ok(bits)),
                        Some(Event::Failed(why)) => ended = Some(Err(why)),
                        None => {}
                    },
                },
                // Said again and again, so that whoever hung up is noticed.
                _ = ticks.tick() => tell(says, SpeedProgress::running(phase, now)).await?,
            }
        }
        let mut complaint = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            let _ = stderr.read_to_string(&mut complaint).await;
        }
        Ok(ended.unwrap_or_else(|| Err(format!("iperf3 told nothing: {}", complaint.trim()))))
    }
    #[cfg(test)]
    mod tests {
        use tokio::{
            io::AsyncWriteExt,
            net::{TcpListener, TcpStream},
        };

        use super::*;

        /// A server on the loopback that sends and takes pieces as fast as it can, or answers every
        /// request with `refusal`.
        async fn server(refusal: Option<&'static str>) -> Way {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let to = listener.local_addr().unwrap();
            tokio::spawn(async move {
                loop {
                    let (connection, _) = listener.accept().await.unwrap();
                    tokio::spawn(serve(connection, refusal));
                }
            });
            Way { interface: "lo".into(), to, host: "speed.example.com".into() }
        }

        async fn serve(connection: TcpStream, refusal: Option<&str>) -> std::io::Result<()> {
            let mut connection = BufReader::new(connection);
            let filler = vec![0; 1_000_000];
            loop {
                let (mut request, mut length) = (String::new(), 0);
                if connection.read_line(&mut request).await? == 0 {
                    return Ok(());
                }
                loop {
                    let mut line = String::new();
                    connection.read_line(&mut line).await?;
                    if let Some(said) = line.strip_prefix("Content-Length: ") {
                        length = said.trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                }
                if let Some(refusal) = refusal {
                    return connection.write_all(refusal.as_bytes()).await;
                }
                if request.starts_with("POST /__up ") {
                    tokio::io::copy(&mut (&mut connection).take(length), &mut tokio::io::sink()).await?;
                    connection.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await?;
                } else {
                    assert!(request.starts_with("GET /__down?bytes=25000000 "), "{request}");
                    connection.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 25000000\r\n\r\n").await?;
                    for _ in 0..25 {
                        connection.write_all(&filler).await?;
                    }
                }
            }
        }

        #[tokio::test]
        async fn a_phase_fills_the_line_and_says_how_fast_it_goes_as_it_runs() {
            let way = server(None).await;
            for phase in [SpeedPhase::Download, SpeedPhase::Upload] {
                let (says, mut heard) = mpsc::channel(100);

                let measured = carried(&says, phase, &way).await.unwrap();

                drop(says);
                let mut fastest = 0;
                while let Some(Ok(progress)) = heard.recv().await {
                    assert_eq!((progress.phase, progress.done), (phase, false));
                    fastest = fastest.max(progress.bits_per_second);
                }
                assert!(measured > 100_000_000, "{phase:?} over the loopback: {measured} bit/s");
                assert!(fastest >= measured / 2, "{phase:?}: {fastest} at its fastest, {measured} measured");
            }
        }

        #[tokio::test]
        async fn a_server_that_was_asked_for_too_much_fails_the_test_and_says_for_how_long() {
            let way = server(Some("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1800\r\n\r\n")).await;
            let (says, _heard) = mpsc::channel(100);

            for phase in [SpeedPhase::Download, SpeedPhase::Upload] {
                let failed = carried(&says, phase, &way).await.unwrap_err();
                assert_eq!(failed, "busy: the test server takes no more tests for 30 minutes", "{phase:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A phase whose bytes are read every quarter second, `bits` a second carried from `from` on.
    fn phase(seconds: f64, carries: impl Fn(f64) -> f64) -> Meter {
        let start = Instant::now();
        let mut meter = Meter::new(start);
        let mut at = 0.0;
        while at < seconds {
            at += 0.25;
            meter.read(start + Duration::from_secs_f64(at), carries(at) as u64);
        }
        meter
    }

    #[test]
    fn what_a_phase_measured_leaves_its_warm_up_out() {
        // 1 MB in the first second, 10 MB in each after it.
        let meter = phase(5.0, |at| if at <= 1.0 { at * 1e6 } else { 1e6 + (at - 1.0) * 10e6 });

        assert_eq!(meter.measured(), Some(80_000_000));
        assert_eq!(meter.now(), 80_000_000);
    }

    #[test]
    fn how_fast_it_goes_now_is_the_last_second() {
        let meter = phase(4.0, |at| if at <= 3.0 { at * 10e6 } else { 30e6 + (at - 3.0) * 1e6 });

        assert_eq!(meter.now(), 8_000_000);
    }

    #[test]
    fn a_slow_line_is_measured_for_eight_seconds_and_a_fast_one_until_it_carried_enough() {
        let (slow, gigabit) = (|at: f64| at * 1e6, |at: f64| at * 125e6);

        assert!(!phase(7.75, slow).over());
        assert!(phase(8.0, slow).over());
        assert_eq!(phase(1.75, gigabit).measured(), None, "under a second counts for nothing");
        assert!(!phase(1.75, gigabit).over());
        assert!(phase(2.0, gigabit).over());
    }

    #[test]
    fn the_delay_is_the_middle_one() {
        let ms = |ms: u64| Duration::from_millis(ms);

        assert_eq!(middle(vec![ms(90), ms(9), ms(11), ms(10), ms(8)]), Some(10_000));
        assert_eq!(middle(vec![]), None);
    }
}
