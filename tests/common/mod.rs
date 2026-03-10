#![allow(dead_code)]

use pg_size_estimator::config::database::DatabaseConfig;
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

fn config_from_env() -> DatabaseConfig {
    DatabaseConfig {
        dbname: env::var("PGDATABASE").unwrap_or_else(|_| "dev_test".to_string()),
        host: env::var("PGHOST").unwrap_or_else(|_| "localhost".to_string()),
        port: env::var("PGPORT")
            .unwrap_or_else(|_| "5432".to_string())
            .parse()
            .unwrap_or(5432),
        user: env::var("PGUSER").unwrap_or_else(|_| "dev_test".to_string()),
        password: env::var("PGPASSWORD").unwrap_or_else(|_| "dev_test".to_string()),
        dsn: env::var("DATABASE_URL").ok(),
        socket: None,
        schema: None,
    }
}

pub async fn connect_required() -> Result<DatabaseService, Box<dyn std::error::Error>> {
    let env_cfg = config_from_env();

    let mut candidates = vec![env_cfg.clone()];

    if env_cfg.dsn.is_none() {
        candidates.push(DatabaseConfig {
            dbname: "dev_test".to_string(),
            host: "localhost".to_string(),
            port: 5432,
            user: "dev_test".to_string(),
            password: "dev_test".to_string(),
            dsn: None,
            socket: None,
            schema: None,
        });

        candidates.push(DatabaseConfig {
            dbname: "postgres".to_string(),
            host: "localhost".to_string(),
            port: 5432,
            user: "postgres".to_string(),
            password: "postgres".to_string(),
            dsn: None,
            socket: None,
            schema: None,
        });

        candidates.push(DatabaseConfig {
            dbname: "postgres".to_string(),
            host: "localhost".to_string(),
            port: 5432,
            user: "postgres".to_string(),
            password: "".to_string(),
            dsn: None,
            socket: None,
            schema: None,
        });
    }

    let mut errors = Vec::new();

    for cfg in candidates {
        match DatabaseService::connect(cfg.clone()).await {
            Ok(db) => return Ok(db),
            Err(e) => {
                errors.push(format!(
                    "host={} port={} db={} user={}: {}",
                    cfg.host, cfg.port, cfg.dbname, cfg.user, e
                ));
            }
        }
    }

    Err(format!(
        "Database connection is required for this test. Tried multiple configs and failed: {}",
        errors.join(" | ")
    )
    .into())
}
