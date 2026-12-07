use l4a_protocol::{DesktopError, DesktopErrorCode};
use l4a_workshop::WorkshopError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("Database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Config error: {0}")]
    Config(String),
    #[error("VPK error: {0}")]
    Vpk(String),
    #[error("Workshop error: {0}")]
    Workshop(#[from] WorkshopError),
    #[error("Network error: {0}")]
    Network(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    InvalidInput(String),
    #[error("{0}")]
    RecoveryRequired(String),
}

impl From<CoreError> for DesktopError {
    fn from(error: CoreError) -> Self {
        use DesktopErrorCode as Code;

        let code = match &error {
            CoreError::Db(_) => Code::Database,
            CoreError::Io(_) | CoreError::Workshop(WorkshopError::Io(_)) => Code::Io,
            CoreError::Config(_) => Code::Config,
            CoreError::Vpk(_) => Code::Vpk,
            CoreError::Workshop(WorkshopError::Cancelled) => Code::Cancelled,
            CoreError::Network(_)
            | CoreError::Workshop(WorkshopError::Network(_) | WorkshopError::HttpStatus { .. }) => {
                Code::Network
            }
            CoreError::Unsupported(_)
            | CoreError::Workshop(
                WorkshopError::Unsupported(_) | WorkshopError::ScraperNotImplemented(_),
            ) => Code::Unsupported,
            CoreError::Workshop(_) => Code::Workshop,
            CoreError::NotFound(_) => Code::NotFound,
            CoreError::Conflict(_) => Code::Conflict,
            CoreError::InvalidInput(_) => Code::InvalidInput,
            CoreError::RecoveryRequired(_) => Code::RecoveryRequired,
        };
        Self {
            code,
            message: error.to_string(),
        }
    }
}
