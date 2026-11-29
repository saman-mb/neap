#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("{0}")]
    Catalog(String),
    #[error("session is waiting for model output")]
    WaitingForModel,
    #[error("resume called with nothing in flight")]
    NothingToResume,
}
