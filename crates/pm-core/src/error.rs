/// Errors shared across Penmail's crates. Each crate keeps its own detailed error and converts
/// into this one at its boundary, so the UI has one type to show.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("couldn't reach {0}")]
    Network(String),
    #[error("the server refused the sign-in: {0}")]
    Auth(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("storage: {0}")]
    Storage(String),
    #[error("keychain: {0}")]
    Keychain(String),
    #[error("{0} isn't available yet")]
    Unsupported(&'static str),
    #[error("{0}")]
    Other(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
