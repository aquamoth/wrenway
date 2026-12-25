//! The internet speed test's HTTP: one request after another on a connection, each for a piece of
//! filler from the server ([`download`]) or to it ([`upload`]), counted as it is carried. What an
//! answer's head says is pure ([`Head`]).

/// How large each piece is. The server refuses some larger ones.
pub const PIECE: u64 = 25_000_000;

/// The head of an answer: what the test needs of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub status: u16,
    /// How long the body is; `None` where it only ends with the connection.
    pub length: Option<u64>,
    /// How many seconds to wait before asking again, where the server says.
    pub retry_after: Option<u64>,
}

impl Head {
    /// The head `text` is, up to its empty line; `None` where it isn't one.
    pub fn of(text: &str) -> Option<Head> {
        let mut lines = text.lines();
        let status = lines.next()?.strip_prefix("HTTP/1.")?.split(' ').nth(1)?.parse().ok()?;
        let mut head = Head { status, length: None, retry_after: None };
        for (name, value) in lines.filter_map(|line| line.split_once(':')) {
            let number = value.trim().parse().ok();
            match name.to_ascii_lowercase().as_str() {
                "content-length" => head.length = number,
                "retry-after" => head.retry_after = number,
                _ => {}
            }
        }
        Some(head)
    }

    /// Why the server gives nothing, unless it does: `busy` once it was asked for too much.
    pub fn refusal(&self) -> Option<String> {
        match (self.status, self.retry_after) {
            (200..=299, _) => None,
            (429 | 503, Some(seconds)) => {
                Some(format!("busy: the test server takes no more tests for {} minutes", seconds.div_ceil(60)))
            }
            (429 | 503, None) => Some("busy: the test server takes no more tests for now".into()),
            (status, _) => Some(format!("no_answer: the test server answered {status}")),
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::{Carried, Way, download, upload};

#[cfg(target_os = "linux")]
mod linux {
    use std::{net::SocketAddr, os::fd::AsRawFd, sync::Mutex, time::Duration};

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        time::timeout,
    };

    use super::{Head, PIECE};

    /// How often what the server has acknowledged is looked at while nothing can be sent.
    const LOOK_EVERY: Duration = Duration::from_millis(100);

    /// The bytes a connection has carried. A lock, not an atomic: a 32-bit MIPS box has none of 64 bits.
    #[derive(Debug, Default)]
    pub struct Carried(Mutex<u64>);

    impl Carried {
        pub fn bytes(&self) -> u64 {
            *self.0.lock().unwrap_or_else(|e| e.into_inner())
        }

        fn add(&self, bytes: u64) {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) += bytes;
        }

        fn set(&self, bytes: u64) {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = bytes;
        }
    }

    /// The way to the server: over the interface alone.
    #[derive(Debug, Clone)]
    pub struct Way {
        pub interface: String,
        pub to: SocketAddr,
        pub host: String,
    }

    impl Way {
        /// A connection to the server.
        pub async fn open(&self) -> Result<TcpStream, String> {
            let opened = crate::internet::connect(&self.interface, self.to).await;
            opened.map_err(|e| format!("no_answer: {} ({}): {e}", self.host, self.to))
        }
    }

    /// Fetches one piece after another, counting in `counted` as they arrive, until it fails: why.
    pub async fn download(way: &Way, counted: &Carried) -> String {
        let fetching = async {
            loop {
                let mut connection = way.open().await?;
                loop {
                    let request = format!("GET /__down?bytes={PIECE} HTTP/1.1\r\nHost: {}\r\n\r\n", way.host);
                    connection.write_all(request.as_bytes()).await.map_err(lost)?;
                    let (head, begun) = answer(&mut connection).await?;
                    counted.add(begun);
                    let length = head.length.ok_or("no_answer: the test server didn't say how much it sends")?;
                    let count = |read| {
                        counted.add(read);
                    };
                    if !carry(&mut connection, length.saturating_sub(begun), count).await? {
                        break;
                    }
                }
            }
        };
        ended(fetching.await)
    }

    /// Sends one piece after another, counting in `counted` what the server has acknowledged, until it
    /// fails: why. What waits in the box's own buffers isn't sent yet: a slow line would look fast.
    pub async fn upload(way: &Way, counted: &Carried) -> String {
        let filler: Vec<u8> = (0..256 * 1024_u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let sending = async {
            let mut before = 0;
            loop {
                let mut connection = way.open().await?;
                loop {
                    let request =
                        format!("POST /__up HTTP/1.1\r\nHost: {}\r\nContent-Length: {PIECE}\r\n\r\n", way.host);
                    connection.write_all(request.as_bytes()).await.map_err(lost)?;
                    let mut sent = 0;
                    let count = |connection: &TcpStream, sent: u64| {
                        counted.set(before + sent.saturating_sub(unacknowledged(connection)));
                    };
                    while sent < PIECE {
                        // Looked at again and again while the line is full too.
                        if timeout(LOOK_EVERY, connection.writable()).await.is_ok() {
                            let piece = filler.len().min((PIECE - sent) as usize);
                            match connection.try_write(&filler[..piece]) {
                                Ok(written) => sent += written as u64,
                                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                                // It may have said why before it hung up.
                                Err(e) => {
                                    return Err(answer(&mut connection)
                                        .await
                                        .err()
                                        .filter(|why| why.starts_with("busy"))
                                        .unwrap_or_else(|| lost(e)));
                                }
                            }
                        }
                        count(&connection, sent);
                    }
                    // The last of it is still on its way: counted as it gets there.
                    while timeout(LOOK_EVERY, connection.readable()).await.is_err() {
                        count(&connection, sent);
                    }
                    let (head, begun) = answer(&mut connection).await?;
                    before += PIECE;
                    counted.set(before);
                    // An answer whose end only the connection's end tells leaves none to go on with.
                    let Some(length) = head.length else { break };
                    if !carry(&mut connection, length.saturating_sub(begun), |_| {}).await? {
                        break;
                    }
                }
            }
        };
        ended(sending.await)
    }

    /// Reads `left` more bytes of an answer, each lot told to `count`. Whether the connection is still
    /// there after it.
    async fn carry(connection: &mut TcpStream, mut left: u64, count: impl Fn(u64)) -> Result<bool, String> {
        let mut buffer = vec![0; 256 * 1024];
        while left > 0 {
            match connection.read(&mut buffer).await.map_err(lost)? as u64 {
                0 => return Ok(false),
                read => {
                    count(read);
                    left = left.saturating_sub(read);
                }
            }
        }
        Ok(true)
    }

    /// Why a loop that only a failure ends did.
    fn ended(result: Result<std::convert::Infallible, String>) -> String {
        match result {
            Err(why) => why,
            Ok(never) => match never {},
        }
    }

    fn lost(e: std::io::Error) -> String {
        format!("no_answer: the test server hung up: {e}")
    }

    /// The head of the server's answer, and how many bytes of the body came with it. One that refuses
    /// is why the test failed.
    async fn answer(connection: &mut TcpStream) -> Result<(Head, u64), String> {
        let mut read = Vec::new();
        loop {
            if let Some(end) = read.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = Head::of(&String::from_utf8_lossy(&read[..end]));
                let head = head.ok_or("no_answer: the test server's answer isn't HTTP")?;
                return match head.refusal() {
                    Some(why) => Err(why),
                    None => Ok((head, (read.len() - end - 4) as u64)),
                };
            }
            if read.len() > 64 * 1024 || connection.read_buf(&mut read).await.map_err(lost)? == 0 {
                return Err("no_answer: the test server's answer isn't HTTP".into());
            }
        }
    }

    /// How many bytes written to `connection` the far end hasn't acknowledged.
    fn unacknowledged(connection: &TcpStream) -> u64 {
        let mut bytes: libc::c_int = 0;
        // SAFETY: the descriptor is open while `connection` is borrowed, and `TIOCOUTQ` writes one int.
        let asked = unsafe { libc::ioctl(connection.as_raw_fd(), libc::TIOCOUTQ, &mut bytes) };
        if asked == 0 { u64::try_from(bytes).unwrap_or(0) } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_head_says_how_much_follows() {
        let head = Head::of("HTTP/1.1 200 OK\r\nServer: example\r\nContent-Length: 25000000\r\n").unwrap();

        assert_eq!(head, Head { status: 200, length: Some(25_000_000), retry_after: None });
        assert_eq!(head.refusal(), None);
        assert_eq!(Head::of("SSH-2.0-example"), None);
    }

    #[test]
    fn a_server_asked_for_too_much_says_for_how_long() {
        let refusal = |text| Head::of(text).unwrap().refusal().unwrap();

        assert_eq!(
            refusal("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 3541\r\n"),
            "busy: the test server takes no more tests for 60 minutes"
        );
        assert!(refusal("HTTP/1.1 429 Too Many Requests\r\n").starts_with("busy: "));
        assert!(refusal("HTTP/1.1 403 Forbidden\r\n").starts_with("no_answer: "));
    }
}
