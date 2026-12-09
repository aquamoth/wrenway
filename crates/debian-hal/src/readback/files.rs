//! A systemd-style configuration file, such as networkd's, read as what it says: its lines of
//! `key=value` in order, each under its `[section]`. Comments and blank lines say nothing, so a
//! file differs from another only where networkd would read it differently.

/// The settings in `text`: (section, key, value), in order.
pub fn settings(text: &str) -> Vec<(String, String, String)> {
    let mut section = String::new();
    let mut settings = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().into();
        } else {
            let (key, value) = line.split_once('=').unwrap_or((line, ""));
            settings.push((section.clone(), key.trim().into(), value.trim().into()));
        }
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_reads_as_its_settings_under_their_sections_without_comments_or_blank_lines() {
        let text = "# Written by hand.\n[Match]\nName=wp1\n\n[Network]\n; why\nDHCP = ipv4\n";

        let s = |section: &str, key: &str, value: &str| (section.into(), key.into(), value.into());
        assert_eq!(settings(text), [s("Match", "Name", "wp1"), s("Network", "DHCP", "ipv4")]);
    }

    #[test]
    fn a_setting_added_by_hand_is_a_difference_and_a_comment_is_none() {
        let written = "[Network]\nDHCP=ipv4\n";

        assert_eq!(settings(written), settings("# a note\n[Network]\nDHCP=ipv4\n"));
        assert_ne!(settings(written), settings("[Network]\nDHCP=ipv4\nIPv4Forwarding=no\n"));
    }
}
