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
}

impl Refusal {
    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Refusal { kind: RefusalKind::NotFound, code, message: message.into() }
    }

    pub fn invalid(code: &'static str, message: impl Into<String>) -> Self {
        Refusal { kind: RefusalKind::Invalid, code, message: message.into() }
    }

    /// A stable, machine-readable code, such as `invalid_name`.
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}
