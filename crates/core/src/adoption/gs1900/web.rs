//! A GS1900's web UI, as an adoption uses it (`research/gs1900-adoption`, section 2): every page at
//! `/cgi-bin/dispatcher.cgi` by number (`cmd`), a session in a cookie (`HTTPS_XSSID`, or
//! `HTTP_XSSID` over plain HTTP) that its login's check sets, and an `XSSID` token on every page that
//! its form sends back.
//!
//! What the bench proved: the login, the communities' pages and fields, the management form, save
//! (`cmd=6`) and logout (`cmd=4`). What firmware V2.90 showed: the session cookie, and the forced
//! password change's form (`cmd=31`: `usrOldPass`, `usrPass`, `usrPass2` and `usrPassEncode`, each
//! obfuscated as at the login), the communities' rows (each name in its first cell, its index in
//! its delete link, `cmd=2576&_del=N`, kept after another row is deleted), the restart (`cmd=5888`'s
//! form, posting `cmd=5889` with `sysSubmit=Reboot`; a GET of `cmd=5889` alone restarts it too), and
//! the management form's `sysSubmit=Apply`.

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

/// The index of `community`'s row in the communities page, from its delete link (`cmd=2576&_del=N`):
/// its name is the row's first cell's text, on a line of its own.
pub fn community_row(page: &str, community: &str) -> Option<String> {
    let first_cell = |row: &str| {
        let text = &row[row.find("<div")?..];
        let text = &text[text.find('>')? + 1..];
        Some(text[..text.find('<')?].trim().to_string())
    };
    let row = page.split("<tr").find(|row| first_cell(row).as_deref() == Some(community))?;
    let at = row.find("_del=")? + "_del=".len();
    let digits: String = row[at..].chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

/// How its pages' script sends a password, at the login and the password change: 321 less its length
/// random characters, the password reversed into every fifth (positions 5, 10, …, from 1), the tens
/// of its length at position 123 and the units at 289. It hides nothing: over plain HTTP the
/// password is as good as in the clear.
pub fn obfuscated(password: &str, mut draw: impl FnMut(usize) -> usize) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let length = password.chars().count();
    let mut chars: Vec<char> = (0..321 - length).map(|_| char::from(ALPHABET[draw(ALPHABET.len())])).collect();
    for (n, c) in password.chars().rev().enumerate() {
        chars[(n + 1) * 5 - 1] = c;
    }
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
        assert_eq!(text.chars().count(), 321 - 6, "as the page's script makes it");
        let at = |n: usize| text.chars().nth(n - 1).unwrap();
        assert_eq!([at(5), at(10), at(15), at(20), at(25), at(30)], ['3', '2', '1', 'c', 'b', 'A']);
        assert_eq!((at(123), at(289)), ('0', '6'));
        assert_eq!(wrenway_fakes::gs1900::deobfuscate(&text).as_deref(), Some("Abc123"));
    }

    #[test]
    fn a_page_s_token_and_a_community_s_row_are_read_from_its_markup() {
        // As firmware V2.90 writes it, its images left out.
        let row = |name: &str, access: &str, n: u32| {
            format!(
                "<tr>\n<td background=\"/image/bg_5.gif\" width=\"5\"></td>\n<td class=\"font-4\" ><div align=center>\n{name}\n</div></td>\n\
                 <td class=\"font-4\" ><div align=center>\n{access}\n</div></td>\n<td class=\"font-4\" ><div align=center>\n\
                 &nbsp;<a href=\"/cgi-bin/dispatcher.cgi?cmd=2573&_edit={n}\" title=\"Edit\"></a>\n\
                 &nbsp;<a href=\"javascript:deleteConfirm('/cgi-bin/dispatcher.cgi?cmd=2576&_del={n}', 'Are you sure? ');\" title=\"Delete\"></a>\n\
                 </div></td>\n</tr>\n"
            )
        };
        let page = format!(
            "<form method=\"post\" action=\"/cgi-bin/dispatcher.cgi\" >\n<input type=\"hidden\" name=\"XSSID\" value=\"E2F2\">\n<table>\
             <tr>\n<td><div align=center>Community Name</div></td></tr>\n{}{}</table></form>",
            row("public", "Read-Write", 0),
            row("other", "Read-Only", 3)
        );
        assert_eq!(field_value(&page, "XSSID").as_deref(), Some("E2F2"));
        assert_eq!(community_row(&page, "public").as_deref(), Some("0"));
        assert_eq!(community_row(&page, "other").as_deref(), Some("3"), "its index, not its place");
        assert_eq!(community_row(&page, "Read-Only"), None, "an access right isn't a community");
        assert_eq!(community_row(&page, "missing"), None);
    }
}
