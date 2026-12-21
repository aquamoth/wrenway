//! What the unit's CLI prints, read without any I/O: its prompts, its error lines, the answers of
//! the `show` commands the driver uses, and its running configuration as blocks. Every shape here
//! is as the captured transcripts in `transcripts/` show it (V7.10(ACGE.4)).

use std::collections::BTreeMap;

/// The line the unit prints before its forced first password change, at a sign-in with the
/// password on its label.
pub const MUST_CHANGE: &str = "you are required to change the admin default password";
/// Its prompts during that change.
pub const NEW_PASSWORD: &str = "New password:";
pub const CONFIRM_PASSWORD: &str = "Confirm password:";
/// What it prints once the change is taken.
pub const CHANGED: &str = "Password changed successfully.";

/// Which mode a prompt says the CLI is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// `Router>`.
    User,
    /// `Router#`, after `enable`.
    Privileged,
    /// `Router(config)#`, after `configure terminal`, or a sub-mode such as
    /// `Router(config-wlan-ssid default)#`: what is inside the brackets.
    Config(String),
}

/// The prompt that ends `text`, if its last line is one: `Router>`, `Router#`,
/// `Router(config)#`, `Router(config-wlan-slot)#`; whatever the unit's name is.
pub fn prompt(text: &str) -> Option<Mode> {
    let last = text.rsplit('\n').next()?.trim();
    let (head, end) = last.split_at(last.len().checked_sub(1)?);
    let (name, mode) = match head.find('(') {
        Some(open) => {
            let inner = head[open + 1..].strip_suffix(')')?;
            if inner.is_empty() || inner.contains(['(', ')']) {
                return None;
            }
            (&head[..open], Some(inner))
        }
        None => (head, None),
    };
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return None;
    }
    match (end, mode) {
        (">", None) => Some(Mode::User),
        ("#", None) => Some(Mode::Privileged),
        ("#", Some(inner)) if inner.starts_with("config") => Some(Mode::Config(inner.to_string())),
        _ => None,
    }
}

/// Whether `text` ends waiting for a line of a pager (unproven on the unit: a long answer may stop
/// at one), so the reader sends a space for more.
pub fn paged(text: &str) -> bool {
    let last = text.rsplit('\n').next().unwrap_or_default().trim().to_ascii_lowercase();
    last.starts_with("--") && last.contains("more")
}

/// `raw` as plain text: carriage returns and terminal escape sequences dropped, backspaces applied.
pub fn plain(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' | '\0' | '\x07' => {}
            '\x08' => {
                out.pop();
            }
            '\x1b' => {
                // CSI: ESC [ … final byte in @..~; anything else: ESC and the next character.
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                } else {
                    chars.next();
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// What one command printed, between the echo of the command and the next prompt.
/// Whether `line` is a notice the unit prints of its own while it reconfigures its radios, such as
/// `Setup 5G 11AX HE160 channel 44`, before or after a prompt, rather than an answer.
pub fn notice(line: &str) -> bool {
    let line = line.trim();
    line.starts_with("Setup ") && line.contains(" channel ")
}

/// `text` without its notices ([`notice`]), and without the empty lines a notice after the prompt
/// leaves at its end.
pub fn without_notices(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut kept: Vec<&str> = lines.iter().copied().filter(|l| !notice(l)).collect();
    if kept.len() < lines.len() {
        while kept.len() > 1 && kept.last().is_some_and(|l| l.trim().is_empty()) {
            kept.pop();
        }
    }
    kept.join("\n")
}

pub fn answer_of(command: &str, text: &str) -> String {
    let mut lines: Vec<&str> = text.split('\n').collect();
    // The prompt it ends with.
    if lines.last().is_some_and(|l| prompt(l).is_some()) {
        lines.pop();
    }
    // The echo of what was typed, at the start, after the previous prompt or alone.
    if let Some(first) = lines.first()
        && !command.is_empty()
        && first.trim_end().ends_with(command.trim())
    {
        lines.remove(0);
    }
    lines.join("\n").trim_matches('\n').to_string()
}

/// Lines of an answer that say a command wasn't taken: `% (after 'show'): Parse error`,
/// `retval = -1`, `ERROR: Parse error/command not found!`, `% Insufficient privilege`. A line
/// starting `%` the unit is known to print when all is well isn't one.
pub fn refusal(answer: &str) -> Option<String> {
    const FINE: &[&str] = &["% Already started hardware watchdog", "% EnterpriseWLAN is going to reboot"];
    let refused: Vec<&str> = answer
        .lines()
        .map(str::trim)
        .filter(|line| {
            (line.starts_with('%') && !FINE.iter().any(|fine| line.starts_with(fine)))
                || line.starts_with("ERROR")
                || line.starts_with("retval = -")
        })
        .collect();
    (!refused.is_empty()).then(|| refused.join(" "))
}

/// `key: value` lines, as `show version`, `show hybrid-mode` and the other status answers print
/// them, keys lowercase and trimmed. Lines that aren't such are left out.
pub fn fields(answer: &str) -> BTreeMap<String, String> {
    answer
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_ascii_lowercase(), value.trim().to_string()))
        .filter(|(key, _)| !key.is_empty())
        .collect()
}

/// The model and firmware `show version` tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub model: String,
    pub firmware: String,
}

pub fn version(answer: &str) -> Option<Version> {
    let fields = fields(answer);
    Some(Version { model: fields.get("model")?.clone(), firmware: fields.get("firmware version")?.clone() })
}

/// The management interface as `show manager vlan` tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Management {
    pub vlan: u16,
    /// `tag` or `untag`.
    pub tagged: bool,
    /// `dhcp`, or a fixed address.
    pub dhcp: bool,
}

pub fn management(answer: &str) -> Option<Management> {
    let fields = fields(answer);
    let vlan = fields.get("vlan id")?.parse().ok()?;
    let tagged = match fields.get("vlan tag")?.as_str() {
        "tag" => true,
        "untag" => false,
        _ => return None,
    };
    Some(Management { vlan, tagged, dhcp: fields.get("ip status")? == "dhcp" })
}

/// One Wi-Fi client as `show wireless-hal station info` lists it: its hardware address
/// (lowercase, colons) and its signal in dBm.
pub fn stations(answer: &str) -> Vec<(String, i32)> {
    let mut found = Vec::new();
    let mut mac: Option<String> = None;
    for line in answer.lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        match key.trim() {
            "index" => mac = None,
            "MAC" => mac = hardware_address(value),
            "RSSI dBm" => {
                if let (Some(address), Ok(dbm)) = (mac.take(), value.parse::<i32>()) {
                    found.push((address, dbm));
                }
            }
            _ => {}
        }
    }
    found
}

/// A hardware address as the unit may write it (`AA:BB:CC:DD:EE:FF` or with dashes), lowercase with
/// colons; `None` for anything else.
fn hardware_address(text: &str) -> Option<String> {
    let parts: Vec<&str> = text.split([':', '-']).collect();
    (parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit())))
        .then(|| parts.join(":").to_ascii_lowercase())
}

/// The running configuration as `show running-config` prints it: its top-level lines, each with
/// the indented lines of its block, in order. `!` lines separate and are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    pub lines: Vec<Block>,
}

/// One top-level line, and the indented lines under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub head: String,
    pub body: Vec<String>,
}

impl Block {
    /// The value of the body line whose words start with `key`: `Some("localbridge")` for
    /// `data-forward` in a block with ` data-forward localbridge`; `Some("")` for a bare
    /// ` activate`.
    pub fn value(&self, key: &str) -> Option<&str> {
        self.body.iter().find_map(|line| {
            let rest = line.strip_prefix(key)?;
            if rest.is_empty() { Some("") } else { rest.strip_prefix(' ').map(str::trim) }
        })
    }

    /// Whether the body has `line` exactly.
    pub fn has(&self, line: &str) -> bool {
        self.body.iter().any(|l| l == line)
    }
}

impl Config {
    pub fn parse(answer: &str) -> Config {
        let mut lines: Vec<Block> = Vec::new();
        for line in answer.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('!') {
                continue;
            }
            if line.starts_with(' ') || line.starts_with('\t') {
                if let Some(block) = lines.last_mut() {
                    block.body.push(trimmed.to_string());
                }
                continue;
            }
            lines.push(Block { head: trimmed.to_string(), body: Vec::new() });
        }
        Config { lines }
    }

    /// The block whose top-level line is `head`.
    pub fn block(&self, head: &str) -> Option<&Block> {
        self.lines.iter().find(|b| b.head == head)
    }

    /// Whether there is a top-level line `head`.
    pub fn has(&self, head: &str) -> bool {
        self.block(head).is_some()
    }

    /// The top-level lines that start with `prefix`.
    pub fn starting<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a Block> + 'a {
        self.lines.iter().filter(move |b| b.head.starts_with(prefix))
    }

    /// The names of the blocks `<kind> <name>`, such as every `wlan-ssid-profile`.
    pub fn named(&self, kind: &str) -> Vec<String> {
        let prefix = format!("{kind} ");
        self.lines.iter().filter_map(|b| b.head.strip_prefix(&prefix).map(str::to_string)).collect()
    }

    /// Its radios: the `wlan slotN` blocks, by name (`slot1`, `slot2`, …).
    pub fn slots(&self) -> Vec<(String, &Block)> {
        self.lines
            .iter()
            .filter_map(|b| {
                let name = b.head.strip_prefix("wlan ")?;
                (name.starts_with("slot") && name[4..].chars().all(|c| c.is_ascii_digit()) && name.len() > 4)
                    .then(|| (name.to_string(), b))
            })
            .collect()
    }
}
