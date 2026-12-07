//! A GS1900's web UI, as an adoption uses it (`research/gs1900-adoption`, section 2): every page at
//! `/cgi-bin/dispatcher.cgi` by number (`cmd`), a session per client address with no cookie, and an
//! `XSSID` token on every page that its form sends back.
//!
//! What the bench proved: the login, the communities' pages and fields, the management form, save
//! (`cmd=6`) and logout (`cmd=4`). What waits for a bench run: the forced password change's form
//! (`cmd=31` and its field names) and the restart form (`cmd=5890`, `sysSubmit=Reboot`), which the
//! research named only by their pages.

use std::net::Ipv4Addr;

use super::super::{
    Failure,
    http::{Web, encoded, form},
};

const DISPATCHER: &str = "/cgi-bin/dispatcher.cgi";
/// Its admin user's name.
const USER: &str = "admin";

/// A client of one GS1900's web UI.
pub struct Ui {
    pub web: Web,
}

impl Ui {
    /// Signs in at `at` as admin with `password`: `Ok(false)` when the password is refused.
    pub async fn login(&mut self, at: Ipv4Addr, password: &str, within: std::time::Duration) -> Result<bool, Failure> {
        let fields =
            form(&[("username", USER), ("password", &obfuscated(password, crate::random::below)), ("login", "true;")]);
        let Some(id) = self.web.request(at, "POST", DISPATCHER, Some(&fields)).await? else {
            return Err(Failure::new(format!("its web UI at {at} didn't answer a login")));
        };
        let id = id.trim().to_string();
        let check = form(&[("authId", &id), ("login_chk", "true")]);
        // It answers OK once it has checked the password, which may take a moment.
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let answer = self.web.request(at, "POST", DISPATCHER, Some(&check)).await?.unwrap_or_default();
            match answer.trim() {
                "OK" => return Ok(true),
                "FAIL" => return Ok(false),
                _ if tokio::time::Instant::now() >= deadline => return Ok(false),
                _ => tokio::time::sleep(within / 20).await,
            }
        }
    }

    /// Page `cmd`'s body, with the token its form must send back.
    pub async fn page(&mut self, at: Ipv4Addr, cmd: u32) -> Result<(String, String), Failure> {
        let body = self
            .web
            .request(at, "GET", &format!("{DISPATCHER}?cmd={cmd}"), None)
            .await?
            .ok_or_else(|| Failure::new(format!("its web UI at {at} didn't answer page {cmd}")))?;
        let token = field_value(&body, "XSSID")
            .ok_or_else(|| Failure::new(format!("its web UI's page {cmd} carried no token: it isn't signed in")))?;
        Ok((body, token))
    }

    /// Posts form `cmd` with `fields`, and the token of the page it came from: the answer's body, or
    /// `None` when it gave none.
    pub async fn post(
        &mut self,
        at: Ipv4Addr,
        cmd: u32,
        token: &str,
        fields: &[(&str, &str)],
    ) -> Result<Option<String>, Failure> {
        let cmd = cmd.to_string();
        let mut all = vec![("cmd", cmd.as_str()), ("XSSID", token)];
        all.extend_from_slice(fields);
        self.web.request(at, "POST", DISPATCHER, Some(&form(&all))).await
    }

    /// A GET of `cmd` with `query` after it: its answer's body.
    pub async fn get(&mut self, at: Ipv4Addr, cmd: u32, query: &[(&str, &str)]) -> Result<Option<String>, Failure> {
        let query: String = query.iter().map(|(name, value)| format!("&{name}={}", encoded(value))).collect();
        self.web.request(at, "GET", &format!("{DISPATCHER}?cmd={cmd}{query}"), None).await
    }

    /// Signs out, which it may not answer.
    pub async fn logout(&mut self, at: Ipv4Addr) {
        let _ = self.get(at, 4, &[]).await;
    }
}

/// The value of the form field named `name` in a page: `name="X" value="Y"`, in either order of the
/// two attributes.
pub fn field_value(page: &str, name: &str) -> Option<String> {
    let needle = format!("name=\"{name}\"");
    let at = page.find(&needle)?;
    let start = page[..at].rfind('<')?;
    let end = at + page[at..].find('>')?;
    let tag = &page[start..end];
    let value = tag.find("value=\"")? + "value=\"".len();
    let length = tag[value..].find('"')?;
    Some(tag[value..value + length].to_string())
}

/// The row index of `community` in the communities page: its delete checkbox's value.
pub fn community_row(page: &str, community: &str) -> Option<String> {
    page.split("<tr").find(|row| row.contains(&format!(">{community}<"))).and_then(|row| field_value(row, "_del"))
}

/// How its login page's script sends a password: 321 random characters, the password reversed into
/// every fifth (positions 5, 10, …, from 1), the tens of its length at position 123 and the units at
/// 289. It hides nothing: over plain HTTP the password is as good as in the clear.
pub fn obfuscated(password: &str, mut draw: impl FnMut(usize) -> usize) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut chars: Vec<char> = (0..321).map(|_| char::from(ALPHABET[draw(ALPHABET.len())])).collect();
    for (n, c) in password.chars().rev().enumerate() {
        chars[(n + 1) * 5 - 1] = c;
    }
    let length = password.chars().count();
    chars[122] = char::from_digit((length / 10 % 10) as u32, 10).unwrap_or('0');
    chars[288] = char::from_digit((length % 10) as u32, 10).unwrap_or('0');
    chars.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_is_obfuscated_as_its_login_page_does_it() {
        let text = obfuscated("Abc123", |n| n - 1);
        assert_eq!(text.chars().count(), 321);
        let at = |n: usize| text.chars().nth(n - 1).unwrap();
        assert_eq!([at(5), at(10), at(15), at(20), at(25), at(30)], ['3', '2', '1', 'c', 'b', 'A']);
        assert_eq!((at(123), at(289)), ('0', '6'));
        assert_eq!(wrenway_fakes::gs1900::deobfuscate(&text).as_deref(), Some("Abc123"));
    }

    #[test]
    fn a_page_s_token_and_a_community_s_row_are_read_from_its_markup() {
        let page = "<form><input type=\"hidden\" name=\"XSSID\" value=\"abc\"><table>\
            <tr><td><input type=\"checkbox\" name=\"_del\" value=\"1\"></td><td>public</td></tr>\
            <tr><td><input type=\"checkbox\" name=\"_del\" value=\"2\"></td><td>other</td></tr></table></form>";
        assert_eq!(field_value(page, "XSSID").as_deref(), Some("abc"));
        assert_eq!(community_row(page, "other").as_deref(), Some("2"));
        assert_eq!(community_row(page, "missing"), None);
    }
}
