//! A web page's form, read as a browser reads it and filled as a browser fills it (#210): a driver
//! sets only the fields it means to, and every other goes back as the page gave it, hidden ones, the
//! choices made and the button pressed among them. A field a firmware adds or reorders is then no
//! break; one the driver means to set that the form lacks, or a choice it doesn't offer, stops the
//! driver before it sends anything.

/// One form of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    /// Where it is sent, as its `action` says.
    pub action: String,
    /// How, lowercase: `post` or `get`.
    pub method: String,
    fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    name: String,
    value: String,
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    /// Sent as it holds: hidden, text, password and the like, and a text area.
    Text,
    /// A radio button or a checkbox: sent when checked.
    Choice { checked: bool },
    /// A list to pick from: sent as picked, one of its options.
    Select { options: Vec<String> },
    /// A submit button: sent only when it is the one pressed.
    Submit,
    /// Never sent: a plain button, a reset, a file.
    Inert,
}

impl Form {
    /// Every form of `page`, in order.
    pub fn all(page: &str) -> Vec<Form> {
        let lower = page.to_ascii_lowercase();
        let mut forms = Vec::new();
        let mut from = 0;
        while let Some(at) = find_tag(&lower, "form", from) {
            let Some(open_end) = tag_end(page, at) else { break };
            let attributes = attributes(&page[at + 1..open_end]);
            let end = lower[open_end..].find("</form").map_or(page.len(), |n| open_end + n);
            forms.push(Form {
                action: attribute(&attributes, "action").unwrap_or_default(),
                method: attribute(&attributes, "method").unwrap_or_else(|| "get".into()).to_ascii_lowercase(),
                fields: fields(&page[open_end + 1..end], &lower[open_end + 1..end]),
            });
            from = end;
        }
        forms
    }

    /// The form of `page` whose field `name` holds `value`: on a GS1900, the one that sends `cmd`.
    pub fn with(page: &str, name: &str, value: &str) -> Option<Form> {
        Form::all(page).into_iter().find(|form| form.value(name).as_deref() == Some(value))
    }

    /// What field `name` holds as the page gave it: its text, its pick, or its checked choice.
    pub fn value(&self, name: &str) -> Option<String> {
        self.fields.iter().filter(|f| f.name == name).find_map(|f| match &f.kind {
            Kind::Text | Kind::Select { .. } => Some(f.value.clone()),
            Kind::Choice { checked: true } => Some(f.value.clone()),
            _ => None,
        })
    }

    /// Whether it has a submit button named `name`.
    pub fn has_button(&self, name: &str) -> bool {
        self.fields.iter().any(|f| f.kind == Kind::Submit && f.name == name)
    }

    /// The name of each field, in order, each once.
    pub fn names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for field in &self.fields {
            if !names.contains(&field.name.as_str()) {
                names.push(&field.name);
            }
        }
        names
    }

    /// Its fields as a browser sends them, in order: `set` in place of what the page gave, and
    /// `button` the submit button pressed, or none, as when the page's script submits it. Refused,
    /// in words, for a field or a button it hasn't, or a choice it doesn't offer.
    pub fn filled(&self, set: &[(&str, &str)], button: Option<&str>) -> Result<Vec<(String, String)>, String> {
        for (name, value) in set {
            let fields: Vec<&Field> = self
                .fields
                .iter()
                .filter(|f| f.name == *name && !matches!(f.kind, Kind::Submit | Kind::Inert))
                .collect();
            if fields.is_empty() {
                return Err(format!("it has no field {name}"));
            }
            let offered = fields.iter().all(|f| match &f.kind {
                Kind::Text => true,
                Kind::Select { options } => options.iter().any(|o| o == value),
                Kind::Choice { .. } => fields.iter().any(|f| f.value == *value),
                Kind::Submit | Kind::Inert => false,
            });
            if !offered {
                return Err(format!("its field {name} doesn't offer {value}"));
            }
        }
        if let Some(button) = button
            && !self.fields.iter().any(|f| f.kind == Kind::Submit && f.name == button)
        {
            return Err(format!("it has no button {button}"));
        }
        let mut sent: Vec<(String, String)> = Vec::new();
        let mut done: Vec<&str> = Vec::new();
        for field in &self.fields {
            let wanted = set.iter().find(|(name, _)| *name == field.name).map(|(_, value)| *value);
            match (&field.kind, wanted) {
                (Kind::Inert, _) => {}
                (Kind::Submit, _) => {
                    if button == Some(field.name.as_str()) && !done.contains(&field.name.as_str()) {
                        sent.push((field.name.clone(), field.value.clone()));
                        done.push(&field.name);
                    }
                }
                (_, Some(value)) => {
                    if !done.contains(&field.name.as_str()) {
                        sent.push((field.name.clone(), value.to_string()));
                        done.push(&field.name);
                    }
                }
                (Kind::Choice { checked }, None) => {
                    if *checked {
                        sent.push((field.name.clone(), field.value.clone()));
                    }
                }
                (Kind::Text | Kind::Select { .. }, None) => sent.push((field.name.clone(), field.value.clone())),
            }
        }
        Ok(sent)
    }
}

/// The fields of a form's body, `page` as it is and `lower` the same in lowercase.
fn fields(page: &str, lower: &str) -> Vec<Field> {
    let mut fields = Vec::new();
    let mut from = 0;
    while let Some(at) = lower[from..].find('<').map(|n| from + n) {
        let name = tag_name(&lower[at + 1..]);
        // A script's `<` is no tag.
        if name == "script" || name == "style" {
            from = lower[at + 1..].find(&format!("</{name}")).map_or(page.len(), |n| at + 1 + n);
            continue;
        }
        if !["input", "select", "textarea", "button"].contains(&name) {
            from = at + 1;
            continue;
        }
        let Some(end) = tag_end(page, at) else { break };
        from = end + 1;
        let attributes = attributes(&page[at + 1..end]);
        let Some(field_name) = attribute(&attributes, "name").filter(|n| !n.is_empty()) else { continue };
        // A disabled field is never sent.
        if attribute(&attributes, "disabled").is_some() {
            continue;
        }
        let kind_of =
            |default: &str| attribute(&attributes, "type").unwrap_or_else(|| default.into()).to_ascii_lowercase();
        let field = match name {
            "input" => {
                let kind = kind_of("text");
                let value = attribute(&attributes, "value");
                let checked = attribute(&attributes, "checked").is_some();
                match kind.as_str() {
                    "radio" | "checkbox" => Field {
                        name: field_name,
                        value: value.unwrap_or_else(|| "on".into()),
                        kind: Kind::Choice { checked },
                    },
                    "submit" => Field { name: field_name, value: value.unwrap_or_default(), kind: Kind::Submit },
                    "button" | "reset" | "image" | "file" => {
                        Field { name: field_name, value: value.unwrap_or_default(), kind: Kind::Inert }
                    }
                    _ => Field { name: field_name, value: value.unwrap_or_default(), kind: Kind::Text },
                }
            }
            "button" => {
                let kind = if kind_of("submit") == "submit" { Kind::Submit } else { Kind::Inert };
                Field { name: field_name, value: attribute(&attributes, "value").unwrap_or_default(), kind }
            }
            "textarea" => {
                let close = lower[from..].find("</textarea").map_or(page.len(), |n| from + n);
                let value = decoded(&page[from..close]);
                from = close;
                Field { name: field_name, value, kind: Kind::Text }
            }
            _ => {
                let close = lower[from..].find("</select").map_or(page.len(), |n| from + n);
                let (options, picked) = options(&page[from..close], &lower[from..close]);
                from = close;
                let value = picked.or_else(|| options.first().cloned()).unwrap_or_default();
                Field { name: field_name, value, kind: Kind::Select { options } }
            }
        };
        fields.push(field);
    }
    fields
}

/// A select's options by value, and the one picked, if one is.
fn options(page: &str, lower: &str) -> (Vec<String>, Option<String>) {
    let (mut options, mut picked) = (Vec::new(), None);
    let mut from = 0;
    while let Some(at) = find_tag(lower, "option", from) {
        let Some(end) = tag_end(page, at) else { break };
        let attributes = attributes(&page[at + 1..end]);
        let text_end = lower[end + 1..].find('<').map_or(page.len(), |n| end + 1 + n);
        // An option without a value is its text.
        let value = attribute(&attributes, "value").unwrap_or_else(|| decoded(page[end + 1..text_end].trim()));
        if attribute(&attributes, "selected").is_some() && picked.is_none() {
            picked = Some(value.clone());
        }
        options.push(value);
        from = end + 1;
    }
    (options, picked)
}

/// Where the next tag named `name` opens in `lower`, from `from`.
fn find_tag(lower: &str, name: &str, from: usize) -> Option<usize> {
    let mut from = from;
    while let Some(at) = lower[from..].find('<').map(|n| from + n) {
        if tag_name(&lower[at + 1..]) == name {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

/// A tag's name: what follows its `<`, up to a space, a `/` or its end.
fn tag_name(tag: &str) -> &str {
    let end = tag.find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/').unwrap_or(tag.len());
    &tag[..end]
}

/// Where the tag opened at `at` ends: its `>`, past any in a quoted value.
fn tag_end(page: &str, at: usize) -> Option<usize> {
    let mut quote = None;
    for (n, c) in page[at..].char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(at + n),
            _ => {}
        }
    }
    None
}

/// A tag's attributes, its name left out: each name lowercase, its value decoded, or empty when it
/// has none (`checked`). Stray characters, as a comma between two, are read as names of their own.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let bytes = tag.as_bytes();
    let mut i = tag_name(tag).len();
    let mut found = Vec::new();
    loop {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            return found;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        if i == start {
            // A lone `=`.
            i += 1;
            continue;
        }
        let name = tag[start..i].to_ascii_lowercase();
        let mut j = i;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= bytes.len() || bytes[j] != b'=' {
            found.push((name, String::new()));
            continue;
        }
        i = j + 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = match bytes.get(i) {
            Some(&q @ (b'"' | b'\'')) => {
                let end = tag[i + 1..].find(char::from(q)).map_or(tag.len(), |n| i + 1 + n);
                let value = &tag[i + 1..end];
                i = (end + 1).min(tag.len());
                value
            }
            _ => {
                let start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                &tag[start..i]
            }
        };
        found.push((name, decoded(value)));
    }
}

fn attribute(attributes: &[(String, String)], name: &str) -> Option<String> {
    attributes.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
}

/// `text` with its character references in place: `&amp;`, `&quot;`, `&#39;` and the like.
fn decoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest[..rest.len().min(10)].find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let named = match entity {
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "nbsp" => Some('\u{a0}'),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|n| n.parse().ok()))
                .and_then(char::from_u32),
        };
        match named {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<html><form method="get" action="/search"><input name="q" value="x"></form>
<FORM method="POST" action="/cgi-bin/dispatcher.cgi" onsubmit="return check();">
<input type="hidden" name="XSSID" value="A&amp;B">
<input type="radio" name="mode" value="0" onclick="a()"><input type="radio" name="mode" value="1" checked onclick="b()">
<input type="checkbox" name="lldp" checked><input type="checkbox" name="stp">
<input type=text name=ip value="192.0.2.1" maxlength="15">
<input type="text" name="old" value="x" disabled>
<select name="access"><option value="0">Read-Only</option><option value="1" selected>Read-Write</option></select>
<select name="view"><option>all</option><option>none</option></select>
<textarea name="note">a &lt; b</textarea>
<input type="hidden" name="cmd" value="517">
<input name="sysSubmit" value="Apply" type="submit"> <input name="Cancel" value="Cancel" type="button", onclick="x('cmd=4');">
<input name="Reset" value="Reset" type="reset" onclick="if (a > b) c();">
</FORM>"#;

    #[test]
    fn a_form_is_found_by_a_field_s_value_and_read_as_a_browser_reads_it() {
        assert_eq!(Form::all(PAGE).len(), 2);
        let form = Form::with(PAGE, "cmd", "517").unwrap();
        assert_eq!((form.action.as_str(), form.method.as_str()), ("/cgi-bin/dispatcher.cgi", "post"));
        assert_eq!(form.value("XSSID").as_deref(), Some("A&B"));
        assert_eq!(form.value("mode").as_deref(), Some("1"), "the checked one");
        assert_eq!(form.value("access").as_deref(), Some("1"), "the picked one");
        assert_eq!(form.value("view").as_deref(), Some("all"), "none picked: the first");
        assert_eq!(form.value("old"), None, "a disabled field is no field");
        assert_eq!(
            form.names(),
            ["XSSID", "mode", "lldp", "stp", "ip", "access", "view", "note", "cmd", "sysSubmit", "Cancel", "Reset"]
        );
        assert_eq!(Form::with(PAGE, "cmd", "31"), None);
    }

    #[test]
    fn a_form_filled_sends_back_every_field_but_those_set_as_the_page_gave_them() {
        let form = Form::with(PAGE, "cmd", "517").unwrap();
        let sent = form.filled(&[("mode", "0"), ("ip", "192.0.2.9"), ("access", "0")], Some("sysSubmit")).unwrap();
        let sent: Vec<(&str, &str)> = sent.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        assert_eq!(
            sent,
            [
                ("XSSID", "A&B"),
                ("mode", "0"),
                ("lldp", "on"),
                ("ip", "192.0.2.9"),
                ("access", "0"),
                ("view", "all"),
                ("note", "a < b"),
                ("cmd", "517"),
                ("sysSubmit", "Apply"),
            ]
        );
        let script = form.filled(&[], None).unwrap();
        assert!(!script.iter().any(|(n, _)| n == "sysSubmit"), "no button pressed: none sent");
    }

    #[test]
    fn a_field_a_button_or_a_choice_the_form_lacks_is_refused() {
        let form = Form::with(PAGE, "cmd", "517").unwrap();
        assert_eq!(form.filled(&[("vlan", "99")], None), Err("it has no field vlan".into()));
        assert_eq!(form.filled(&[("old", "y")], None), Err("it has no field old".into()), "disabled");
        assert_eq!(form.filled(&[("mode", "2")], None), Err("its field mode doesn't offer 2".into()));
        assert_eq!(form.filled(&[("access", "2")], None), Err("its field access doesn't offer 2".into()));
        assert_eq!(form.filled(&[], Some("Cancel")), Err("it has no button Cancel".into()), "a plain button");
        assert_eq!(form.filled(&[("sysSubmit", "x")], None), Err("it has no field sysSubmit".into()));
    }
}
