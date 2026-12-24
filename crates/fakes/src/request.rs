use tokio::io::{AsyncRead, AsyncReadExt};

/// A request as the web UI reads it: its method, its fields, from the query and a form body, and
/// its cookies.
pub(crate) struct Request {
    pub target: String,
    pub method: String,
    fields: Vec<(String, String)>,
    cookies: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    pub fn field(&self, name: &str) -> Option<String> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    }

    /// Every value of field `name`, as a form sends one for each box ticked.
    pub fn all(&self, name: &str) -> Vec<String> {
        self.fields.iter().filter(|(n, _)| n == name).map(|(_, v)| v.clone()).collect()
    }

    /// The part named `name` of a form with files (`multipart/form-data`), as it was sent.
    pub fn part(&self, name: &str) -> Option<Vec<u8>> {
        let find = |of: &[u8], what: &[u8]| of.windows(what.len()).position(|w| w == what);
        let named = format!(" name=\"{name}\"");
        let at = find(&self.body, named.as_bytes())?;
        let start = at + find(&self.body[at..], b"\r\n\r\n")? + 4;
        let end = start + find(&self.body[start..], b"\r\n--")?;
        Some(self.body[start..end].to_vec())
    }

    pub fn cookie(&self, name: &str) -> Option<String> {
        self.cookies.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    }
}

pub(crate) async fn read_request(stream: &mut (impl AsyncRead + Unpin)) -> Option<Request> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut buffer).await.ok()?;
        if n == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..n]);
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if bytes.len() > 65_536 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
    let headers: Vec<(&str, &str)> =
        lines.filter_map(|l| l.split_once(':')).map(|(n, v)| (n.trim(), v.trim())).collect();
    let header =
        |name: &'static str| headers.iter().filter(move |(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| *v);
    let length: usize = header("content-length").next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let cookies = header("cookie")
        .flat_map(|v| v.split(';'))
        .filter_map(|c| c.split_once('='))
        .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
        .collect();
    while bytes.len() < head_end + length {
        let n = stream.read(&mut buffer).await.ok()?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..n]);
    }
    let body = String::from_utf8_lossy(&bytes[head_end..]).into_owned();
    let query = target.split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
    let fields = [query.as_str(), body.as_str()].iter().flat_map(|part| form_fields(part)).collect();
    let body = bytes[head_end..].to_vec();
    Some(Request { method, target, fields, cookies, body })
}

/// The fields of a form, `a=1&b=2`, decoded.
pub(crate) fn form_fields(text: &str) -> Vec<(String, String)> {
    text.split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decoded(name), decoded(value))
        })
        .collect()
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match u8::from_str_radix(&text[i + 1..i + 3], 16) {
                Ok(b) => {
                    out.push(b);
                    i += 2;
                }
                Err(_) => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
