//! The web server's ports as systemd passes them. On the appliance systemd opens ports 443 and 80
//! itself (two socket units, `FileDescriptorName=https` and `http`) and hands them to the core when
//! it starts it. The core finds them by name, since the order of descriptors from several socket
//! units isn't fixed. When systemd passes none, as in development, the core binds its own.

use super::Listeners;

/// The listeners systemd passed this process, `https` and `http`; `None` when it passed none.
/// Passing some without both names is an error.
pub fn listeners() -> anyhow::Result<Option<Listeners>> {
    #[cfg(unix)]
    return by_name(passed()?);
    #[cfg(not(unix))]
    return Ok(None);
}

/// Every socket systemd passed, with its name.
#[cfg(unix)]
fn passed() -> anyhow::Result<Vec<(String, std::net::TcpListener)>> {
    use std::os::fd::{FromRawFd, OwnedFd};

    let passed = sd_notify::listen_fds_with_names().map_err(|e| anyhow::anyhow!("the sockets systemd passed: {e}"))?;
    Ok(passed
        .map(|(fd, name)| {
            // SAFETY: systemd passed this descriptor to this process (`LISTEN_PID` names it), and
            // nothing else here owns it. Rust can't check that; systemd's protocol guarantees it.
            let fd = unsafe { OwnedFd::from_raw_fd(fd) };
            (name, std::net::TcpListener::from(fd))
        })
        .collect())
}

/// The listeners named `https` and `http` among those passed. Any others are closed.
#[cfg(unix)]
fn by_name(passed: Vec<(String, std::net::TcpListener)>) -> anyhow::Result<Option<Listeners>> {
    if passed.is_empty() {
        return Ok(None);
    }
    let mut named: std::collections::HashMap<_, _> = passed.into_iter().collect();
    let mut take = |name: &str| {
        named.remove(name).ok_or_else(|| anyhow::anyhow!("systemd passed no socket named {name} (FileDescriptorName=)"))
    };
    let https = take("https")?;
    let http = take("http")?;
    Ok(Some(Listeners { https, http }))
}

#[cfg(all(test, unix))]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn listener() -> TcpListener {
        TcpListener::bind("127.0.0.1:0").unwrap()
    }

    #[test]
    fn none_passed_is_none() {
        assert!(by_name(vec![]).unwrap().is_none());
    }

    #[test]
    fn each_is_taken_by_its_name_whatever_the_order() {
        let (http, https) = (listener(), listener());
        let (http_address, https_address) = (http.local_addr().unwrap(), https.local_addr().unwrap());

        let listeners = by_name(vec![("http".into(), http), ("https".into(), https)]).unwrap().unwrap();

        assert_eq!(listeners.https.local_addr().unwrap(), https_address);
        assert_eq!(listeners.http.local_addr().unwrap(), http_address);
    }

    #[test]
    fn a_missing_name_is_an_error_that_names_it() {
        let err = by_name(vec![("https".into(), listener())]).err().unwrap();

        assert_eq!(err.to_string(), "systemd passed no socket named http (FileDescriptorName=)");
    }

    #[test]
    fn unnamed_sockets_are_an_error() {
        // systemd names a socket `unknown` when its unit gives it no name.
        let passed = vec![("unknown".into(), listener()), ("unknown".into(), listener())];

        let err = by_name(passed).err().unwrap();

        assert_eq!(err.to_string(), "systemd passed no socket named https (FileDescriptorName=)");
    }
}
