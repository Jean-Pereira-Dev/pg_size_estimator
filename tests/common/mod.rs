#![allow(dead_code)]

use pg_size_estimator::config::database::{ConnectionFlags, DatabaseConfig};
use pg_size_estimator::services::database_service::DatabaseService;
use std::env;
use std::process::Command;

pub struct SchemaCleanupGuard {
    schema: String,
    active: bool,
}

impl SchemaCleanupGuard {
    pub fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for SchemaCleanupGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }

        let dbname = env::var("PGDATABASE").unwrap_or_else(|_| "dev_test".to_string());
        let host = env::var("PGHOST").unwrap_or_else(|_| "localhost".to_string());
        let port = env::var("PGPORT").unwrap_or_else(|_| "5432".to_string());
        let user = env::var("PGUSER").unwrap_or_else(|_| "dev_test".to_string());
        let password = env::var("PGPASSWORD").unwrap_or_else(|_| "dev_test".to_string());

        let _ = Command::new("psql")
            .env("PGDATABASE", dbname)
            .env("PGHOST", host)
            .env("PGPORT", port)
            .env("PGUSER", user)
            .env("PGPASSWORD", password)
            .args([
                "-v",
                "ON_ERROR_STOP=1",
                "-c",
                &format!("drop schema if exists {} cascade;", self.schema),
            ])
            .output();
    }
}

pub fn schema_cleanup_guard(schema: &str) -> SchemaCleanupGuard {
    SchemaCleanupGuard {
        schema: schema.to_string(),
        active: true,
    }
}

/// Connects to the server named by the PG* variables, and to no other: these
/// tests create and drop schemas.
pub async fn connect_required() -> Result<DatabaseService, Box<dyn std::error::Error>> {
    let cfg = DatabaseConfig::resolve(ConnectionFlags::default(), |name| {
        if !name.starts_with("PG") {
            return None;
        }
        env::var(name).ok().or_else(|| match name {
            "PGDATABASE" | "PGUSER" | "PGPASSWORD" => Some("dev_test".into()),
            "PGHOST" => Some("localhost".into()),
            _ => None,
        })
    })?;
    Ok(DatabaseService::connect(cfg).await?)
}
