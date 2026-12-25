//! A GS1900's web UI, as an adoption uses it (`research/gs1900-adoption`, section 2): every page at
//! `/cgi-bin/dispatcher.cgi` by number (`cmd`), a session in a cookie
//! (`HTTPS_XSSID`) that its login's check sets, and an `XSSID` token on every page that
//! its form sends back.
//!
//! **As a browser uses it** (#210): each change is the form on its page, read from the page and sent
//! back whole ([`Form`]), the fields the driver sets changed and every other as the page gave it; a
//! deletion is the link on its page. A page whose form lacks a field the driver sets stops the step
//! before anything is sent. What the driver can't take from a page is the login, which its page's
//! script sends, the obfuscation that script and the password page's use ([`obfuscated`], checked
//! against the page's own script, [`ENCODE_SCRIPT`]), and the save, a GET of `cmd=6`.
//!
//! What firmware V2.90(AAZI.3) showed is in its real pages (`pages/`), which the tests and the fake
//! switch use: the session cookie; the forced password change's form (`cmd=31`: `usrOldPass`,
//! `usrPass`, `usrPass2` and `usrPassEncode`, each obfuscated as at the login, sent by its script, no
//! button); the communities' page, each name in a row's first cell and its delete link
//! (`cmd=2576&_del=N`, its index, kept after another row is deleted), and its Add form (`cmd=2573`);
//! the add page's form (`cmd=2575`: `comm_name`, 20 characters at most, `comm_access` 0 read-only or
//! 1 read-write, its button `sysSubmit`);
//! the IP page's form (`cmd=517`, `mode` 1 for DHCP, `management_vlan`, its button `sysSubmit`); the
//! restart (`cmd=5888`'s form, posting `cmd=5889` with `sysSubmit`).

use std::net::Ipv4Addr;

pub use wrenway_adoption::form::Form;
use wrenway_adoption::{
    Failure,
    http::{Web, encoded, form},
};

const DISPATCHER: &str = "/cgi-bin/dispatcher.cgi";
/// Its admin user's name.
const USER: &str = "admin";
/// The longest community name its add page takes (`comm_name`, `maxlength="20"`).
pub const COMMUNITY_NAME_MAX: usize = 20;

/// The lines of its pages' script that [`obfuscated`] copies, as firmware V2.90 has them: a page
/// that doesn't have every one encodes passwords some other way, and the driver stops before it
/// sends one.
pub const ENCODE_SCRIPT: &[&str] = &[
    "var possible = \"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789\";",
    "for( var i=1; i <= (321-len); i++ )",
    "if (0 == i % 5 && len > 0)",
    "text += input.charAt(--len);",
    "else if (i == 123)",
    "text += Math.floor(lenn/10);",
    "else if (i == 289)",
    "text += lenn%10;",
];

/// A client of one GS1900's web UI.
pub struct Ui {
    pub web: Web,
}

impl Ui {
    /// Signs in at `at` as admin with `password`: `Ok(false)` when the password is refused.
    pub async fn login(&mut self, at: Ipv4Addr, password: &str, within: std::time::Duration) -> Result<bool, Failure> {
        let fields = form(&[
            ("username", USER),
            ("password", &obfuscated(password, wrenway_adoption::random::below)),
            ("login", "true;"),
        ]);
        let Some(id) = self.web.request(at, "POST", DISPATCHER, Some(&fields)).await? else {
            return Err(Failure::new(format!("its web UI at {at} didn't answer a login")));
        };
        let id = id.trim().to_string();
        let check = form(&[("authId", &id), ("login_chk", "true")]);
        // It answers OK once it has checked the password, which may take a moment.
        let deadline = tokio::time::Instant::now() + within;
        let poll = (within / 20).min(std::time::Duration::from_millis(100));
        loop {
            let answer = self.web.request(at, "POST", DISPATCHER, Some(&check)).await?.unwrap_or_default();
            match answer.trim() {
                "OK" => return Ok(true),
                "FAIL" => return Ok(false),
                _ if tokio::time::Instant::now() >= deadline => return Ok(false),
                _ => tokio::time::sleep(poll).await,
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

    /// Sends `form`, from page `cmd`, as a browser does: filled with `set`, and `button` pressed, or
    /// none, as when its page's script submits it ([`fill`]). Its answer's body, or `None` when it
    /// gave none. Refused before anything is sent when the form lacks a field of `set`, a choice, or
    /// the button.
    pub async fn submit(
        &mut self,
        at: Ipv4Addr,
        cmd: u32,
        form: &Form,
        set: &[(&str, &str)],
        button: Option<&str>,
    ) -> Result<Option<String>, Failure> {
        let fields = fill(form, cmd, set, button)?;
        self.send(at, form, &fields).await
    }

    /// Sends `form` with `fields`, as [`fill`] gave them, where its action says.
    pub async fn send(
        &mut self,
        at: Ipv4Addr,
        form: &Form,
        fields: &[(String, String)],
    ) -> Result<Option<String>, Failure> {
        let fields: Vec<(&str, &str)> = fields.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        // Where a browser sends it: its action, or the dispatcher, whose page it is.
        let action = match form.action.as_str() {
            "" => DISPATCHER.to_string(),
            path if path.starts_with('/') => path.to_string(),
            path => format!("/cgi-bin/{path}"),
        };
        match form.method.as_str() {
            "post" => self.web.request(at, "POST", &action, Some(&self::form(&fields))).await,
            _ => self.web.request(at, "GET", &format!("{action}?{}", self::form(&fields)), None).await,
        }
    }

    /// Follows `link`, from a page whose token is `token`, which goes with it.
    pub async fn follow(&mut self, at: Ipv4Addr, link: &str, token: &str) -> Result<Option<String>, Failure> {
        let joined = if link.contains('?') { '&' } else { '?' };
        self.web.request(at, "GET", &format!("{link}{joined}XSSID={}", encoded(token)), None).await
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

/// The form on page `cmd` that sends `sends` (its field `cmd`): refused in words when the page has
/// none, as when a firmware moved it.
pub fn form_on(page: &str, cmd: u32, sends: u32) -> Result<Form, Failure> {
    Form::with(page, "cmd", &sends.to_string()).ok_or_else(|| unknown(cmd, &format!("it has no form for cmd={sends}")))
}

/// `form`'s fields, from page `cmd`, as a browser sends them ([`Form::filled`]): refused in words
/// when it lacks a field of `set`, a choice, or the button.
pub fn fill(
    form: &Form,
    cmd: u32,
    set: &[(&str, &str)],
    button: Option<&str>,
) -> Result<Vec<(String, String)>, Failure> {
    form.filled(set, button).map_err(|why| unknown(cmd, &why))
}

/// The button the owner would press on `form`, its Apply (`sysSubmit`), when it is one that submits
/// it; none when its page's script submits it, as the password page's does.
pub fn pressed(form: &Form) -> Option<&'static str> {
    form.has_button("sysSubmit").then_some("sysSubmit")
}

/// A page that isn't as the router knows it, in words.
fn unknown(cmd: u32, why: &str) -> Failure {
    Failure::new(format!("its web UI's page {cmd} isn't as the router knows it ({why})"))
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

/// The delete link of `community`'s row in the communities page, as its Delete asks to confirm it
/// (`deleteConfirm('…?cmd=2576&_del=N', …)`): its name is the row's first cell's text, on a line of
/// its own.
pub fn delete_link(page: &str, community: &str) -> Option<String> {
    let first_cell = |row: &str| {
        let text = &row[row.find("<div")?..];
        let text = &text[text.find('>')? + 1..];
        Some(text[..text.find('<')?].trim().to_string())
    };
    let row = page.split("<tr").find(|row| first_cell(row).as_deref() == Some(community))?;
    let at = row.find("deleteConfirm('")? + "deleteConfirm('".len();
    let link = &row[at..at + row[at..].find('\'')?];
    link.starts_with('/').then(|| link.to_string())
}

/// The name of every community the communities page lists with a Delete, in its order: each row's
/// first cell, as [`delete_link`] reads it.
pub fn communities(page: &str) -> Vec<String> {
    let first_cell = |row: &str| {
        let text = &row[row.find("<div")?..];
        let text = &text[text.find('>')? + 1..];
        Some(text[..text.find('<')?].trim().to_string())
    };
    page.split("<tr").filter(|row| row.contains("deleteConfirm('")).filter_map(first_cell).collect()
}

/// How its pages' script sends a password, at the login and the password change: 321 less its length
/// random characters, the password reversed into every fifth (positions 5, 10, …, from 1), the tens
/// of its length at position 123 and the units at 289. It hides nothing: only
/// HTTPS keeps the password from who listens.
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
    fn a_page_s_token_and_a_community_s_delete_link_are_read_from_its_markup() {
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
        assert_eq!(delete_link(&page, "public").as_deref(), Some("/cgi-bin/dispatcher.cgi?cmd=2576&_del=0"));
        assert_eq!(delete_link(&page, "other").as_deref(), Some("/cgi-bin/dispatcher.cgi?cmd=2576&_del=3"));
        assert_eq!(delete_link(&page, "Read-Only"), None, "an access right isn't a community");
        assert_eq!(delete_link(&page, "missing"), None);
    }

    /// The real pages of each firmware version adoption was tested on (`pages/`).
    mod real_pages {
        use super::*;

        macro_rules! page {
            ($file:literal) => {
                include_str!(concat!("../pages/v2.90-aazi.3/", $file))
            };
        }

        fn sent(form: &Form, set: &[(&str, &str)], button: Option<&str>) -> Vec<(String, String)> {
            form.filled(set, button).unwrap()
        }

        fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
            list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
        }

        const TOKEN: &str = "0123456789ABCDEF0123456789ABCDEF";

        #[test]
        fn every_tested_firmware_has_its_pages() {
            for version in crate::CONFIRMED_FIRMWARE {
                let folder = version.to_ascii_lowercase().replace('(', "-").replace(')', "");
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("pages").join(&folder);
                for file in [
                    "30-change-password.html",
                    "31-password-changed.html",
                    "2572-communities.html",
                    "2573-community-add.html",
                    "516-ip.html",
                    "5889-rebooting.html",
                ] {
                    assert!(path.join(file).is_file(), "{version}: no {folder}/{file}");
                }
            }
        }

        /// So what the tests below say of V2.90(AAZI.3)'s holds for V2.90(AAZI.4) too.
        #[test]
        fn v2_90_aazi_4_serves_the_pages_v2_90_aazi_3_does() {
            macro_rules! same {
                ($($file:literal),+) => {
                    $(assert_eq!(
                        include_str!(concat!("../pages/v2.90-aazi.4/", $file)).trim_end(),
                        page!($file).trim_end(),
                        "{}",
                        $file
                    );)+
                };
            }
            same!(
                "30-change-password.html",
                "31-password-changed.html",
                "2572-communities.html",
                "2573-community-add.html",
                "516-ip.html",
                "5889-rebooting.html"
            );
        }

        #[test]
        fn its_password_page_has_the_form_the_driver_fills_and_encodes_as_it_encodes() {
            let page = page!("30-change-password.html");
            let form = form_on(page, 30, 31).unwrap();
            assert_eq!(
                form.names(),
                [
                    "XSSID",
                    "usrName",
                    "usrOldPass",
                    "usrPass",
                    "usrPass2",
                    "usrPassEncode",
                    "cmd",
                    "sysSubmit",
                    "Cancel"
                ]
            );
            let set = [("usrOldPass", "a"), ("usrPass", "b"), ("usrPass2", "c"), ("usrPassEncode", "d")];
            assert_eq!(
                sent(&form, &set, None),
                pairs(&[
                    ("XSSID", TOKEN),
                    ("usrName", "admin"),
                    ("usrOldPass", "a"),
                    ("usrPass", "b"),
                    ("usrPass2", "c"),
                    ("usrPassEncode", "d"),
                    ("cmd", "31"),
                ])
            );
            for line in ENCODE_SCRIPT {
                assert!(page.contains(line), "its script no longer has: {line}");
            }
            for line in [
                "oldPwd.value=encode(oldPwd.value);",
                "pwd.value=encode(pass.value);",
                "pass.value=encode(pass.value);",
                "passChk.value=encode(passChk.value);",
            ] {
                assert!(page.contains(line), "its script no longer has: {line}");
            }
        }

        #[test]
        fn its_answer_to_the_password_change_signs_out() {
            let page = page!("31-password-changed.html");
            assert!(page.contains("top.location.replace(\"/cgi-bin/dispatcher.cgi?cmd=4\")"));
            assert_eq!(field_value(page, "XSSID"), None, "no token: a new login follows");
        }

        #[test]
        fn its_communities_list_public_alone_with_its_delete_link_and_an_add_form() {
            let page = page!("2572-communities.html");
            assert_eq!(delete_link(page, "public").as_deref(), Some("/cgi-bin/dispatcher.cgi?cmd=2576&_del=0"));
            assert_eq!(delete_link(page, "Read-Write"), None);
            assert_eq!(delete_link(page, "Community Name"), None, "the header isn't a row");
            let add = form_on(page, 2572, 2573).unwrap();
            assert_eq!(
                sent(&add, &[], Some("sysSubmit")),
                pairs(&[("XSSID", TOKEN), ("cmd", "2573"), ("sysSubmit", " Add ")])
            );
        }

        #[test]
        fn its_communities_add_page_sends_a_community_that_writes_as_the_driver_fills_it() {
            let page = page!("2573-community-add.html");
            let form = form_on(page, 2573, 2575).unwrap();
            let name_max = format!("name=\"comm_name\" id=\"comm_name\" value=\"\" maxlength=\"{COMMUNITY_NAME_MAX}\"");
            assert!(page.contains(&name_max), "a name of {COMMUNITY_NAME_MAX} characters at most");
            assert_eq!(form.names(), ["XSSID", "comm_name", "comm_access", "cmd", "sysSubmit", "Cancel"]);
            assert_eq!(form.value("comm_access").as_deref(), Some("0"), "read-only unless chosen");
            let set = [("comm_name", "wrenwayw0123456789ab"), ("comm_access", "1")];
            assert_eq!(
                sent(&form, &set, pressed(&form)),
                pairs(&[
                    ("XSSID", TOKEN),
                    ("comm_name", "wrenwayw0123456789ab"),
                    ("comm_access", "1"),
                    ("cmd", "2575"),
                    ("sysSubmit", "Apply"),
                ])
            );
            assert!(form.filled(&[("comm_access", "2")], None).is_err(), "read-only (0) or read-write (1) alone");
        }

        #[test]
        fn its_ip_page_s_form_sends_back_every_field_with_dhcp_and_the_management_vlan_set() {
            let form = form_on(page!("516-ip.html"), 516, 517).unwrap();
            assert_eq!(
                sent(&form, &[("mode", "1"), ("management_vlan", "99")], Some("sysSubmit")),
                pairs(&[
                    ("XSSID", TOKEN),
                    ("mode", "1"),
                    ("ip", "192.0.2.145"),
                    ("netmask", "255.255.255.0"),
                    ("gateway", "192.0.2.1"),
                    ("dns1", "192.0.2.1"),
                    ("dns2", "0.0.0.0"),
                    ("management_vlan", "99"),
                    ("cmd", "517"),
                    ("sysSubmit", "Apply"),
                ])
            );
            assert!(form.filled(&[("mode", "2")], None).is_err(), "static (0) or DHCP (1) alone");
        }

        #[test]
        fn its_answer_to_a_restart_says_it_reboots() {
            assert!(page!("5889-rebooting.html").contains("Rebooting now..."));
        }
    }
}
