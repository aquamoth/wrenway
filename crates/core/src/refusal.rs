//! Why the core says no to a request. Each kind maps onto one HTTP status in the API.

/// A clear "no", with a stable code for programs and a message for people.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Refusal {
    pub kind: RefusalKind,
    code: &'static str,
    message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalKind {
    /// What the request names doesn't exist (404).
    NotFound,
    /// The request is understood, but its values can't be used (422).
    Invalid,
    /// What the request would create exists already, or what it was made on changed meanwhile (409).
    Conflict,
    /// The password given isn't the account's (401).
    WrongPassword,
    /// The request needs a signed-in account, and it comes from none (401).
    NotSignedIn,
    /// The account signed in may not do it: only the root account may (403).
    Forbidden,
    /// It was tried too often, and may be tried again later (429).
    TooOften,
}

impl Refusal {
    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Refusal { kind: RefusalKind::NotFound, code, message: message.into() }
    }

    pub fn invalid(code: &'static str, message: impl Into<String>) -> Self {
        Refusal { kind: RefusalKind::Invalid, code, message: message.into() }
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Refusal { kind: RefusalKind::Conflict, code, message: message.into() }
    }

    pub fn wrong_password() -> Self {
        Refusal {
            kind: RefusalKind::WrongPassword,
            code: "wrong_password",
            message: "Incorrect admin password.".into(),
        }
    }

    /// A password that isn't the one asked for, with a code and words of its own (401), such as a
    /// file's password.
    pub fn wrong(code: &'static str, message: impl Into<String>) -> Self {
        Refusal { kind: RefusalKind::WrongPassword, code, message: message.into() }
    }

    pub fn not_signed_in() -> Self {
        Refusal {
            kind: RefusalKind::NotSignedIn,
            code: "not_signed_in",
            message: "Sign in with the admin password first.".into(),
        }
    }

    /// Only the root account, the owner who set the box up, may do `what` ("upgrade the router").
    pub fn root_only(what: &str) -> Self {
        Refusal {
            kind: RefusalKind::Forbidden,
            code: "root_only",
            message: format!("Only the root account may {what}."),
        }
    }

    /// Too many wrong passwords came from where this one does: it isn't looked at for `seconds` more.
    pub fn too_many_passwords(seconds: u64) -> Self {
        let unit = if seconds == 1 { "second" } else { "seconds" };
        Refusal {
            kind: RefusalKind::TooOften,
            code: "too_many_passwords",
            message: format!("Too many wrong passwords. Try again in {seconds} {unit}."),
        }
    }

    /// The same refusal, its message saying where it arose: `Operation 2: There is no device 9.`
    pub fn within(mut self, place: &str) -> Self {
        self.message = format!("{place}: {}", self.message);
        self
    }

    /// A stable, machine-readable code, such as `invalid_name`.
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}
