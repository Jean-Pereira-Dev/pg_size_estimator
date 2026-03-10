//! Database configuration and connection string building.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub dbname: String,         // REQUIRED
    pub dsn: Option<String>,    // If provided, used as-is
    pub socket: Option<String>, // Unix socket directory
    pub schema: Option<String>, // Optional schema for search_path
}

impl DatabaseConfig {
    pub fn from_env_defaults() -> Self {
        let host = std::env::var("DB_HOST")
            .ok()
            .or_else(|| std::env::var("PGHOST").ok())
            .unwrap_or_else(|| "localhost".to_string());
        let port = std::env::var("DB_PORT")
            .ok()
            .or_else(|| std::env::var("PGPORT").ok())
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(5432);
        let user = std::env::var("DB_USER")
            .ok()
            .or_else(|| std::env::var("PGUSER").ok())
            .unwrap_or_else(|| "postgres".to_string());
        let password = std::env::var("DB_PASSWORD")
            .ok()
            .or_else(|| std::env::var("PGPASSWORD").ok())
            .unwrap_or_default();
        let dbname = std::env::var("DB_NAME")
            .ok()
            .or_else(|| std::env::var("PGDATABASE").ok())
            .unwrap_or_default(); // Must be provided by CLI
        let dsn = std::env::var("DB_DSN").ok().and_then(|value| {
            let trimmed = value.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        });
        Self {
            host,
            port,
            user,
            password,
            dbname,
            dsn,
            socket: None,
            schema: None,
        }
    }

    pub fn require_dbname(&self) -> Result<(), String> {
        if self.dbname.trim().is_empty() {
            return Err(
                "Database name is required. Provide -d/--database or DB_NAME/PGDATABASE.".into(),
            );
        }
        Ok(())
    }
}
