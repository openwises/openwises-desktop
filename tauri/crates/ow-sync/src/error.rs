use std::fmt;

/// An error with a stable code (STALE, OFFLINE, TIMEOUT, HOSTKEY, AUTH, NO_PYTHON,
/// LOCAL_MISSING, LOCAL_EMPTIED, CLOUD_EMPTIED, NOT_EMPTY, EXISTS, BAD_PATH,
/// PARTIAL, USE_KEEP_BOTH, BAD_CHOICE, VERSION, IO, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncError {
    pub code: String,
    pub message: String,
}

impl SyncError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        let message = message.into();
        SyncError { code: code.to_string(), message: if message.is_empty() { code.to_string() } else { message } }
    }
    pub fn is(&self, code: &str) -> bool {
        self.code == code
    }
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SyncError {}

impl From<std::io::Error> for SyncError {
    fn from(e: std::io::Error) -> Self {
        SyncError::new("IO", e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, SyncError>;
