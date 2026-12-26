//! User-facing errors.

use thiserror::Error;

#[derive(Error, Debug)]
pub enum AppError {
    #[error("{0}")]
    Validation(String),
    #[error("database error: {0}")]
    Db(String),
    #[error("connection failed: {0}")]
    Connection(String),
    #[error("TLS setup failed: {0}")]
    Tls(String),
    #[error("unsupported PostgreSQL version: {version} (minimum required: {min_version})")]
    UnsupportedVersion {
        version: String,
        min_version: String,
    },
}

/// Message with its cause: the driver's own text often omits the useful part.
pub fn describe(e: &tokio_postgres::Error) -> String {
    if let Some(db) = e.as_db_error() {
        return match db.hint() {
            Some(hint) => format!("{} (hint: {hint})", db.message()),
            None => db.message().to_string(),
        };
    }
    match std::error::Error::source(e) {
        Some(source) if !e.to_string().contains(&source.to_string()) => format!("{e}: {source}"),
        _ => e.to_string(),
    }
}

impl From<tokio_postgres::Error> for AppError {
    fn from(e: tokio_postgres::Error) -> Self {
        AppError::Db(describe(&e))
    }
}
