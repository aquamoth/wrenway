//! What a plugin says, as a signed-in owner may see it. A plugin that was taken over must not be able
//! to write anything but plain lines, nor lead the owner anywhere but to a site whose name they see.

use std::net::Ipv4Addr;

use crate::{Filter, Link, NameList, Status, Step};

/// The most characters of a plugin's text, or of its link's label, that are shown.
pub const MOST_TEXT: usize = 100;

/// The most steps that are shown.
pub const MOST_STEPS: usize = 20;

/// The most lines of how a step is done that are shown.
pub const MOST_HOW: usize = 5;

/// The most lists a filter may name, and the most addresses of one.
pub const MOST_LISTS: usize = 10;

/// The longest address a link may have, in bytes.
pub const MOST_URL: usize = 2048;

/// The longest name of a site, and of each part of it between two dots: DNS's own limits.
const MOST_HOST: usize = 253;
const MOST_LABEL: usize = 63;

/// The most marks and joiners in a row that a character of a text keeps: what writing and emoji need,
/// and too few to stack out of the line.
const MOST_MARKS: usize = 4;

impl Status {
    /// This status as the owner may see it: each text and link's label one line, of at most
    /// [`MOST_TEXT`] characters, a link only when it leads to a site over HTTPS, and at most
    /// [`MOST_STEPS`] steps. What nothing is left of isn't there.
    /// [`Client::status`](crate::Client::status) answers it this way.
    pub fn shown(self) -> Status {
        Status {
            health: self.health,
            text: self.text.and_then(|text| words(&text)),
            link: self.link.and_then(Link::shown),
            steps: self.steps.into_iter().filter_map(Step::shown).take(MOST_STEPS).collect(),
            filter: self.filter.map(Filter::cleaned),
        }
    }
}

impl Filter {
    /// This filter with only the addresses of lists that the core takes, as it takes a link's. Its names
    /// are the core's to check, by what the resolver takes.
    fn cleaned(self) -> Filter {
        let clean = |list: NameList| NameList {
            urls: list.urls.into_iter().filter(|url| site(url).is_some()).take(MOST_LISTS).collect(),
        };
        let lists = self.lists.into_iter().map(clean).filter(|list| !list.urls.is_empty()).take(MOST_LISTS);
        Filter { lists: lists.collect(), ..self }
    }
}

impl Step {
    fn shown(self) -> Option<Step> {
        Some(Step {
            text: words(&self.text)?,
            done: self.done,
            how: self.how.iter().filter_map(|how| words(how)).take(MOST_HOW).collect(),
            link: self.link.and_then(Link::shown),
        })
    }
}

/// `text` as one line ([`line`]); none when nothing of it shows.
fn words(text: &str) -> Option<String> {
    Some(line(text)).filter(|line| !line.is_empty())
}

impl Link {
    fn shown(self) -> Option<Link> {
        self.host()?;
        Some(Link { label: words(&self.label)?, ..self })
    }

    /// The site it leads to, as the page shows it beside the link; none of an address the core doesn't
    /// take: one that isn't `https`, is longer than [`MOST_URL`], has a user name in it (`https://a@b`
    /// reads as if it led to `a`), or has a character or a host that a browser might read otherwise.
    pub fn host(&self) -> Option<&str> {
        site(&self.url)
    }
}

/// The site that `url` leads to; none of one that [`Link::host`] says the core doesn't take.
fn site(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://").filter(|_| url.len() <= MOST_URL)?;
    if !rest.bytes().all(|b| b.is_ascii_graphic() && b != b'\\') {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let (host, port) = authority.split_once(':').unwrap_or((authority, "443"));
    // Digits alone: a u16 reads from "+443" too.
    let port_ok = port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok();
    (port_ok && is_host(host)).then_some(host)
}

/// Whether `host` is the name of a site, or an IPv4 address, that a browser reads as it is written.
fn is_host(host: &str) -> bool {
    let label = |label: &str| {
        (1..=MOST_LABEL).contains(&label.len())
            && !label.starts_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if host.len() > MOST_HOST || !host.split('.').all(label) {
        return false;
    }
    // A browser takes a host that ends in a number for an IPv4 address, in any of its old spellings:
    // 3221225985 and 0xc0.0.2.1 are both 192.0.2.1. Only the plain one says where it leads.
    let last = host.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    let number = match last.strip_prefix("0x") {
        Some(hex) => hex.bytes().all(|b| b.is_ascii_hexdigit()),
        None => last.bytes().all(|b| b.is_ascii_digit()),
    };
    !number || host.parse::<Ipv4Addr>().is_ok()
}

/// `text` as one line of at most [`MOST_TEXT`] characters: control characters and line breaks are
/// spaces, runs of spaces one, and what would turn the text round or hide in it is left out. It starts
/// with a character that shows, so a text of none is empty.
pub(crate) fn line(text: &str) -> String {
    let mut line = String::new();
    let mut length = 0;
    let mut space = false;
    let mut marks = 0;
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() {
            space = length > 0;
        } else if !is_unseen(c) {
            marks = if is_mark(c) { marks + 1 } else { 0 };
            if marks > 0 && (length == 0 || marks > MOST_MARKS) {
                continue;
            }
            let more = 1 + usize::from(space);
            if length + more > MOST_TEXT {
                // Its last character makes room for the mark that says there was more.
                line.pop();
                line.truncate(line.trim_end().len());
                line.push('…');
                break;
            }
            if space {
                line.push(' ');
            }
            line.push(c);
            length += more;
            space = false;
        }
    }
    line
}

/// Whether `c` shows nothing itself but changes how the rest reads: Unicode's marks for the direction
/// of text, its unseen spaces and joiners but the two that writing needs (U+200C, U+200D), its fillers
/// (letters and patterns with nothing in them), its marks for music and its tags.
fn is_unseen(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff9}'..='\u{fffb}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e007f}')
}

/// Whether `c` only changes the character before it, and shows nothing without one: the two joiners, the
/// variation selectors (U+FE0F makes a sign an emoji), and the marks that stack: Unicode's blocks of
/// combining marks, and Hebrew's, Arabic's and Thai's.
fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{200c}' | '\u{200d}' | '\u{180b}'..='\u{180f}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}'
        | '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}'
        | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}' | '\u{591}'..='\u{5bd}' | '\u{610}'..='\u{61a}'
        | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(url: &str) -> Link {
        Link { label: "Sign in".into(), url: url.into() }
    }

    #[test]
    fn what_a_plugin_says_properly_is_shown_as_it_is() {
        let status =
            Status::attention("Väntar på inloggning 👨‍👩‍👧").with_link("Sign in", "https://login.example.com/a/1?b=c#d");
        assert_eq!(status.clone().shown(), status);
    }

    #[test]
    fn a_text_is_one_line_with_nothing_unseen_in_it() {
        assert_eq!(line("  Connected\r\n\tto\u{0} \u{1b}[31mhome\u{2028}now  "), "Connected to [31mhome now");
        assert_eq!(line("safe\u{202e}gnp.exe\u{2066}\u{200b}\u{feff}"), "safegnp.exe");
        assert_eq!(line("\u{e0041}\u{202e}\n"), "");
        assert_eq!(Status::well("\u{202e}\n").shown().text, None);
    }

    #[test]
    fn a_text_that_shows_nothing_isnt_there() {
        for c in [
            '\u{200d}',
            '\u{3164}',
            '\u{ffa0}',
            '\u{2800}',
            '\u{115f}',
            '\u{1160}',
            '\u{34f}',
            '\u{fe0f}',
            '\u{e0100}',
            '\u{180b}',
            '\u{1d173}',
            '\u{301}',
        ] {
            assert_eq!(line(&format!("{c} {c}{c}")), "", "{c:?}");
        }
    }

    #[test]
    fn a_character_keeps_a_few_marks_and_no_tower_of_them() {
        assert_eq!(line(&format!("a{}b", "\u{301}".repeat(500))), format!("a{}b", "\u{301}".repeat(MOST_MARKS)));
        for whole in ["e\u{302}\u{301}", "❤\u{fe0f}\u{200d}🔥", "1\u{fe0f}\u{20e3}", "ที่นี่", "می\u{200c}خواهم"]
        {
            assert_eq!(line(whole), whole);
        }
    }

    #[test]
    fn a_long_text_is_cut_at_a_hundred_characters() {
        let whole = "å".repeat(MOST_TEXT);
        assert_eq!(line(&whole), whole);
        let cut = line(&format!("{whole}å"));
        assert_eq!((cut.chars().count(), cut.chars().last()), (MOST_TEXT, Some('…')));
        let at_a_space = line(&format!("{} {}", "a".repeat(98), "b".repeat(50)));
        assert_eq!(at_a_space, format!("{}…", "a".repeat(98)), "no space before the mark");
        assert!(line(&"word ".repeat(1000)).chars().count() <= MOST_TEXT);
    }

    #[test]
    fn a_link_leads_only_to_a_site_over_https() {
        for (url, host) in [
            ("https://login.example.com/a", "login.example.com"),
            ("https://example.com", "example.com"),
            ("https://example.com:8443?x", "example.com"),
            ("https://192.0.2.1/", "192.0.2.1"),
            ("https://1.example.com/", "1.example.com"),
            ("https://0xc0.example/", "0xc0.example"),
        ] {
            assert_eq!(link(url).host(), Some(host), "{url}");
        }
        for url in [
            "",
            "https://",
            "https:///path",
            "http://example.com",
            "HTTPS://example.com",
            "javascript:alert(1)",
            " https://example.com",
            "https://example.com/a b",
            "https://example.com/\n",
            "https://example.com\\@evil.example",
            "https://example.com@evil.example",
            "https://exämple.com",
            "https://example.com/\u{202e}",
            "https://.example.com",
            "https://example.com:port",
            "https://example.com:99999",
            "https://example.com:+443/",
            "https://example.com:/",
            "https://example..com",
            "https://3221225985/",
            "https://0xc0.0.2.1/",
            "https://192.0.2.0X1/",
            "https://192.0.2.0x/",
            "https://127.1:8443/",
            "https://0300.0.2.1/",
            "https://1.2.3.999/",
            "https://example.1/",
            "https://192.0.2.1./",
            "//example.com",
            "/settings",
        ] {
            assert_eq!(link(url).host(), None, "{url:?}");
        }
        let longest = format!("https://example.com/{}", "a".repeat(MOST_URL - 20));
        assert!(link(&longest).host().is_some());
        assert_eq!(link(&format!("{longest}a")).host(), None);

        // A page that cuts a long host short would show its beginning alone.
        let labels = |n: usize| format!("https://login.example.com.{}example.net", "a.".repeat(n));
        assert!(link(&labels(112)).host().is_some_and(|host| host.len() <= MOST_HOST));
        assert_eq!(link(&labels(114)).host(), None);
        assert!(link(&format!("https://{}.example", "a".repeat(63))).host().is_some());
        assert_eq!(link(&format!("https://{}.example", "a".repeat(64))).host(), None);
    }

    #[test]
    fn a_link_that_isnt_taken_is_dropped_and_the_rest_stays() {
        let shown = Status::attention("Sign in").with_link("Sign in", "javascript:alert(1)").shown();
        assert_eq!(shown, Status::attention("Sign in"));
        let shown = Status::attention("Sign in").with_link("\u{202e}", "https://example.com").shown();
        assert_eq!(shown.link, None, "a link with nothing to press");
        let shown = Status::well("Fine").with_link("Sign\nin", "https://example.com").shown();
        assert_eq!(shown.link.unwrap().label, "Sign in");
    }

    #[test]
    fn a_filter_keeps_only_the_addresses_of_lists_that_the_core_takes() {
        let list = |urls: &[&str]| NameList { urls: urls.iter().map(ToString::to_string).collect() };
        let whole = "https://example.com/list.txt";
        let filter =
            |lists| Filter { groups: "groups".into(), lists, allowed: vec!["a b".into()], ..Filter::default() };
        let said = filter(vec![list(&["http://example.com", whole]), list(&["file:///etc/passwd"]), list(&[])]);
        let shown = Status::well("Fine").with_filter(said).shown();
        assert_eq!(shown.filter, Some(filter(vec![list(&[whole])])));

        let many = filter(vec![list(&[whole; MOST_LISTS + 1]); MOST_LISTS + 1]);
        let lists = Status::well("Fine").with_filter(many).shown().filter.unwrap().lists;
        assert_eq!((lists.len(), lists[0].urls.len()), (MOST_LISTS, MOST_LISTS));
    }

    #[test]
    fn a_step_is_shown_as_plainly_as_the_rest_and_there_are_only_so_many() {
        let proper = Status::well("Fine").with_steps(vec![
            Step::done("Home can be reached").with_link("Try it", "https://192.0.2.1"),
            Step::to_do("Approve it", ["Press Edit.", "Tick 192.0.2.0/24."]),
        ]);
        assert_eq!(proper.clone().shown(), proper);

        let odd = Step::to_do("Tick\nit\u{202e}", ["\u{200b}", "Press\tSave"]).with_link("Go", "javascript:alert(1)");
        let nothing = Step::done("\u{202e}\n");
        let shown = Status::well("Fine").with_steps(vec![nothing, odd]).shown().steps;
        assert_eq!(shown, [Step::to_do("Tick it", ["Press Save"])]);

        let many = vec![Step::to_do("Again", vec!["Press it"; MOST_HOW + 1]); MOST_STEPS + 1];
        let shown = Status::well("Fine").with_steps(many).shown().steps;
        assert_eq!((shown.len(), shown[0].how.len()), (MOST_STEPS, MOST_HOW));
    }
}
