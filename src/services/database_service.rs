//! DatabaseService: secure, partition-aware PostgreSQL access,
//! with Unix socket autodiscovery (Debian/RedHat/EDB) and DSN support.

use crate::config::database::DatabaseConfig;
use crate::models::{column::Column, table::Table};
use log::{info, warn};
use regex::Regex;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::Command as ProcessCommand;
use tokio_postgres::{Client, Config, NoTls};

pub struct DatabaseService {
    client: Client,
}

impl DatabaseService {
    /// Connect using DSN, socket, or TCP. Requires dbname.
    pub async fn connect(cfg: DatabaseConfig) -> Result<Self, Box<dyn std::error::Error>> {
        if let Err(e) = cfg.require_dbname() {
            return Err(e.into());
        }

        let mut config = if let Some(dsn) = &cfg.dsn {
            info!("Connecting via DSN");
            dsn.parse::<Config>()?
        } else {
            let mut cfg_builder = Config::new();
            if let Some(sock) = &cfg.socket {
                info!("Connecting via socket override: {}", sock);
                cfg_builder.host(sock);
            } else if let Some(sock) = Self::detect_socket() {
                info!("Connecting via autodetected socket: {}", sock);
                cfg_builder.host(&sock);
            } else {
                info!(
                    "Connecting via TCP {}:{} db={}",
                    cfg.host, cfg.port, cfg.dbname
                );
                cfg_builder.host(&cfg.host);
                cfg_builder.port(cfg.port);
            }
            cfg_builder.user(&cfg.user);
            if !cfg.password.is_empty() {
                cfg_builder.password(&cfg.password);
            }
            cfg_builder.dbname(&cfg.dbname);
            cfg_builder
        };

        // Controlled search_path if schema provided
        if let Some(schema) = &cfg.schema {
            config.options(format!(
                "-c search_path={}",
                Self::sanitize_identifier(schema)
            ));
        }

        let (client, connection) = config.connect(NoTls).await?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                log::error!("connection error: {}", e);
            }
        });

        // Verify database
        let row = client.query_one("select current_database()", &[]).await?;
        let current_db: String = row.get(0);
        if current_db != cfg.dbname {
            warn!(
                "Connected to '{}' but expected '{}'",
                current_db, cfg.dbname
            );
        }

        Ok(Self { client })
    }

    /// Autodetect Unix socket directory (includes EDB /var/run/edb-pge).
    fn detect_socket() -> Option<String> {
        let candidates = [
            "/var/run/postgresql", // Debian/Ubuntu
            "/tmp",                // RedHat default
            "/var/lib/postgresql",
            "/usr/local/var/postgres", // macOS Homebrew
            "/var/lib/pgsql/data",
            "/var/run/edb-pge", // EnterpriseDB socket (requested)
            // Common EDB installs (some place sockets under data)
            "/opt/PostgreSQL/15/data",
            "/opt/PostgreSQL/16/data",
            "/var/lib/edb-as/15/data",
            "/var/lib/edb-as/16/data",
        ];
        for dir in candidates {
            if let Some(p) = Self::socket_in_dir(Path::new(dir)) {
                return Some(p);
            }
        }
        for base in ["/opt/PostgreSQL", "/var/lib/edb-as"] {
            if let Ok(entries) = fs::read_dir(base) {
                for ent in entries.flatten() {
                    let p = ent.path();
                    if p.is_dir() {
                        if let Some(s) = Self::socket_in_dir(&p) {
                            return Some(s);
                        }
                        let data = p.join("data");
                        if let Some(s) = Self::socket_in_dir(&data) {
                            return Some(s);
                        }
                    }
                }
            }
        }
        None
    }

    fn socket_in_dir(dir: &Path) -> Option<String> {
        if !dir.exists() {
            return None;
        }
        if let Ok(rd) = fs::read_dir(dir) {
            for ent in rd.flatten() {
                let name = ent.file_name();
                let s = name.to_string_lossy();
                if s.starts_with(".s.PGSQL.") {
                    return Some(dir.to_string_lossy().to_string());
                }
            }
        }
        None
    }

    fn sanitize_identifier(s: &str) -> String {
        let re = Regex::new(r#"[^a-zA-Z0-9_, ]"#).unwrap();
        re.replace_all(s, "").to_string()
    }

    /// Smoke-test connection and log server/database, validate PostgreSQL version.
    pub async fn test_connection(&self) -> Result<(), Box<dyn std::error::Error>> {
        let row = self
            .client
            .query_one("select version(), current_database()", &[])
            .await?;
        let version: String = row.get(0);
        let db: String = row.get(1);

        // Validate PostgreSQL version (14+ required)
        self.validate_postgresql_version(&version)?;

        info!("Connected to {} on {}", version, db);
        Ok(())
    }

    /// Validate PostgreSQL version meets minimum requirements (14+)
    fn validate_postgresql_version(
        &self,
        version_string: &str,
    ) -> Result<(), crate::utils::error::AppError> {
        const MIN_MAJOR_VERSION: u32 = 14;
        const MIN_VERSION_STRING: &str = "14.0";

        // Extract version number from string like "PostgreSQL 16.9 on x86_64-pc-linux-gnu..."
        let version_regex = Regex::new(r"PostgreSQL (\d+)\.(\d+)").unwrap();

        if let Some(captures) = version_regex.captures(version_string) {
            let major_version: u32 = captures[1].parse().unwrap_or(0);
            let minor_version: u32 = captures[2].parse().unwrap_or(0);

            if major_version < MIN_MAJOR_VERSION {
                return Err(crate::utils::error::AppError::UnsupportedVersion {
                    version: format!("{}.{}", major_version, minor_version),
                    min_version: MIN_VERSION_STRING.to_string(),
                });
            }

            info!(
                "PostgreSQL version {}.{} validated (>= {} required)",
                major_version, minor_version, MIN_VERSION_STRING
            );
        } else {
            warn!(
                "Could not parse PostgreSQL version from: {}",
                version_string
            );
            // Allow connection but warn - might be a compatible version with different format
        }

        Ok(())
    }

    /// Execute SQL statement (for testing and setup)
    #[cfg(test)]
    pub async fn execute_sql(
        &self,
        sql: &str,
        params: &[&(dyn tokio_postgres::types::ToSql + Sync)],
    ) -> Result<u64, Box<dyn std::error::Error>> {
        let rows = self.client.execute(sql, params).await?;
        Ok(rows)
    }

    /// Get minimal column metadata for base table.
    pub async fn get_columns(
        &self,
        table_name: &str,
    ) -> Result<Vec<Column>, Box<dyn std::error::Error>> {
        let (schema, rel) = Self::split_schema_rel(table_name);
        let (sql, params): (&str, Vec<&(dyn tokio_postgres::types::ToSql + Sync)>) =
            if let Some(schema) = schema.as_ref() {
                (
                    "select column_name, data_type, is_nullable, character_maximum_length \
                 from information_schema.columns \
                 where table_schema = $1 and table_name = $2 order by ordinal_position",
                    vec![schema, &rel],
                )
            } else {
                (
                    "select column_name, data_type, is_nullable, character_maximum_length \
                 from information_schema.columns \
                 where table_name = $1 order by ordinal_position",
                    vec![&rel],
                )
            };
        let rows = self.client.query(sql, &params).await?;

        let mut cols = Vec::with_capacity(rows.len());
        for r in rows {
            let name: String = r.get(0);
            let dt: String = r.get(1);
            let nulls: String = r.get(2);
            let maxlen: Option<i32> = r.get(3);
            cols.push(Column::new(name, dt, nulls == "YES", maxlen));
        }
        Ok(cols)
    }

    /// Partition-aware row count estimate (sum reltuples across partitions).
    pub async fn get_row_count_estimate(
        &self,
        table_name: &str,
    ) -> Result<i64, Box<dyn std::error::Error>> {
        // Use dynamic SQL to avoid regclass parameter binding issues
        let quoted_table = format!("'{}'", table_name.replace("'", "''"));
        let sql = format!(
            "
            with root as (select {}::regclass as oid)
            select coalesce(sum(c.reltuples), 0)::bigint
            from root
            join pg_class p on p.oid = root.oid
            left join pg_inherits i on i.inhparent = p.oid
            left join pg_class c on c.oid = coalesce(i.inhrelid, p.oid)",
            quoted_table
        );
        let row = self.client.query_one(&sql, &[]).await?;
        Ok(row.get::<_, i64>(0))
    }

    /// Check if table is partitioned.
    pub async fn is_partitioned(
        &self,
        table_name: &str,
    ) -> Result<bool, Box<dyn std::error::Error>> {
        let quoted_table = format!("'{}'", table_name.replace("'", "''"));
        let sql = format!(
            "
            select exists(
              select 1
              from pg_partitioned_table pt
              join pg_class c on c.oid = pt.partrelid
              where c.oid = {}::regclass
            )",
            quoted_table
        );
        let row = self.client.query_one(&sql, &[]).await?;
        Ok(row.get::<_, bool>(0))
    }

    /// Count partitions for table.
    pub async fn partition_count(
        &self,
        table_name: &str,
    ) -> Result<usize, Box<dyn std::error::Error>> {
        let quoted_table = format!("'{}'", table_name.replace("'", "''"));
        let sql = format!(
            "select count(*) from pg_inherits i where i.inhparent = {}::regclass",
            quoted_table
        );
        let row = self.client.query_one(&sql, &[]).await?;
        let n: i64 = row.get(0);
        Ok(n.max(0) as usize)
    }

    /// Partition-aware total relation size (includes toast & indexes).
    pub async fn total_relation_size(
        &self,
        table_name: &str,
    ) -> Result<i64, Box<dyn std::error::Error>> {
        let quoted_table = format!("'{}'", table_name.replace("'", "''"));
        let sql = format!(
            "
            with root as (select {}::regclass as oid)
            select (
                coalesce((
                    select sum(pg_total_relation_size(c.oid))
                    from pg_inherits i
                    join pg_class c on c.oid = i.inhrelid
                    where i.inhparent = (select oid from root)
                ), 0)
            + pg_total_relation_size((select oid from root)))::bigint as total",
            quoted_table
        );
        let row = self.client.query_one(&sql, &[]).await?;
        Ok(row.get::<_, i64>(0))
    }

    async fn current_setting_safe(&self, name: &str) -> String {
        match self
            .client
            .query_one("select current_setting($1, true)", &[&name])
            .await
        {
            Ok(row) => row
                .get::<_, Option<String>>(0)
                .unwrap_or_else(|| "unavailable".to_string()),
            Err(e) => format!("unavailable ({e})"),
        }
    }

    fn fs_type_for_path(path: &str) -> String {
        let output = ProcessCommand::new("stat")
            .args(["-f", "-c", "%T", path])
            .output();
        match output {
            Ok(out) if out.status.success() => String::from_utf8(out.stdout)
                .unwrap_or_default()
                .trim()
                .to_string(),
            Ok(out) => {
                let stderr = String::from_utf8(out.stderr).unwrap_or_default();
                format!("unknown ({})", stderr.trim())
            }
            Err(e) => format!("unknown ({e})"),
        }
    }

    /// Inspect environment factors that can affect physical size observations and predictions.
    pub async fn environment_factors(
        &self,
        table_name: Option<&str>,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        let server_version = self.current_setting_safe("server_version").await;
        let block_size = self.current_setting_safe("block_size").await;
        let wal_block_size = self.current_setting_safe("wal_block_size").await;
        let wal_segment_size = self.current_setting_safe("wal_segment_size").await;
        let segment_size = self.current_setting_safe("segment_size").await;
        let default_toast_compression =
            self.current_setting_safe("default_toast_compression").await;
        let default_table_access_method = self
            .current_setting_safe("default_table_access_method")
            .await;
        let data_directory = self.current_setting_safe("data_directory").await;

        let fs_type = if !data_directory.starts_with("unavailable") {
            Self::fs_type_for_path(&data_directory)
        } else {
            "unknown (data_directory not accessible)".to_string()
        };

        if let Some(table) = table_name {
            let quoted_table = format!("'{}'", table.replace('\'', "''"));

            let filepath_sql = format!(
                "select pg_relation_filepath({}::regclass)::text",
                quoted_table
            );
            let relation_filepath = match self.client.query_one(&filepath_sql, &[]).await {
                Ok(row) => row.get::<_, String>(0),
                Err(e) => format!("unavailable ({e})"),
            };

            let relopt_sql = format!(
                "select c.reloptions, ct.reloptions from pg_class c left join pg_class ct on ct.oid = c.reltoastrelid where c.oid = {}::regclass",
                quoted_table
            );
            let (table_reloptions, toast_reloptions) =
                match self.client.query_one(&relopt_sql, &[]).await {
                    Ok(row) => (
                        row.get::<_, Option<Vec<String>>>(0).unwrap_or_default(),
                        row.get::<_, Option<Vec<String>>>(1).unwrap_or_default(),
                    ),
                    Err(_) => (Vec::new(), Vec::new()),
                };

            return Ok(json!({
                "server_version": server_version,
                "filesystem_type": fs_type,
                "data_directory": data_directory,
                "postgres_settings": {
                    "block_size": block_size,
                    "wal_block_size": wal_block_size,
                    "wal_segment_size": wal_segment_size,
                    "segment_size": segment_size,
                    "default_toast_compression": default_toast_compression,
                    "default_table_access_method": default_table_access_method
                },
                "table": table,
                "table_relation_filepath": relation_filepath,
                "table_reloptions": table_reloptions,
                "toast_reloptions": toast_reloptions,
                "notes": [
                    "Filesystem type may affect allocated bytes reported by OS tools.",
                    "PostgreSQL relation-size functions report logical relation footprint.",
                    "Compression and reloptions can affect observed growth behavior."
                ]
            }));
        }

        Ok(json!({
            "server_version": server_version,
            "filesystem_type": fs_type,
            "data_directory": data_directory,
            "postgres_settings": {
                "block_size": block_size,
                "wal_block_size": wal_block_size,
                "wal_segment_size": wal_segment_size,
                "segment_size": segment_size,
                "default_toast_compression": default_toast_compression,
                "default_table_access_method": default_table_access_method
            },
            "notes": [
                "Filesystem type may affect allocated bytes reported by OS tools.",
                "PostgreSQL relation-size functions report logical relation footprint.",
                "Use table-specific inspection for reloptions and relation filepath details."
            ]
        }))
    }

    /// Return row and byte growth observed in a lookback window based on a timestamp column.
    pub async fn growth_window_stats(
        &self,
        table_name: &str,
        timestamp_column: &str,
        lookback_days: u32,
    ) -> Result<(i64, i64), Box<dyn std::error::Error>> {
        let (schema, rel) = Self::split_schema_rel(table_name);
        let quoted_table = if let Some(schema) = schema {
            format!(
                "\"{}\".\"{}\"",
                schema.replace('"', "\"\""),
                rel.replace('"', "\"\"")
            )
        } else {
            format!("\"{}\"", rel.replace('"', "\"\""))
        };
        let quoted_column = format!("\"{}\"", timestamp_column.replace('"', "\"\""));

        let sql = format!(
            "select count(*)::bigint as rows_count, coalesce(sum(pg_column_size(t)), 0)::bigint as bytes_sum \
             from {} t \
             where t.{} >= now() - interval '{} days'",
            quoted_table, quoted_column, lookback_days
        );

        let row = self.client.query_one(&sql, &[]).await?;
        let rows_count: i64 = row.get(0);
        let bytes_sum: i64 = row.get(1);
        Ok((rows_count, bytes_sum))
    }

    fn split_schema_rel(name: &str) -> (Option<String>, String) {
        if let Some((l, r)) = name.split_once('.') {
            (Some(l.to_string()), r.to_string())
        } else {
            (None, name.to_string())
        }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }
    pub fn as_table_stub(
        &self,
        name: &str,
        columns: Vec<Column>,
        rows: i64,
        is_part: bool,
        parts: usize,
    ) -> Table {
        Table::new(name.to_string(), columns, rows, is_part, parts)
    }
}
