use thiserror::Error;

/// Unified error type across all BlitzPlay playback backends.
#[derive(Debug, Error)]
pub enum EngineError {
    #[error("backend is not initialized")]
    NotInitialized,

    #[error("unsupported operation on active backend: {0}")]
    Unsupported(String),

    #[error("invalid media source: {0}")]
    InvalidSource(String),

    #[error("invalid parameter `{name}`: {reason}")]
    InvalidParameter { name: &'static str, reason: String },

    #[error("backend error: {0}")]
    Backend(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type EngineResult<T> = Result<T, EngineError>;
