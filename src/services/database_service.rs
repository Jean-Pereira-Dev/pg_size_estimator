//! Read-only access to PostgreSQL: connection, catalog facts and row samples.

use crate::config::database::{DatabaseConfig, SslMode};
use crate::models::relation::{Column, ColumnStats, Relation, Storage, TypeInfo};
use crate::services::layout::{Attr, PAGE};
use crate::services::tls;
use crate::utils::error::{describe, AppError};
use log::{info, warn};
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command as ProcessCommand;
use tokio_postgres::config::SslMode as DriverSslMode;
use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, Config};

const MIN_VERSION: i32 = 140_000;
/// Pages read per table or partition when sampling row widths.
const SAMPLE_PAGES: u64 = 100;
const SAMPLE_ROWS: i64 = 3000;
/// Largest partitions sampled; the others are assumed to look alike.
const SAMPLED_PARTITIONS: usize = 5;

/// Sampled widths: one entry per row, one value per column, `None` for NULL.
pub type WidthSample = Vec<Vec<Option<u64>>>;

/// Statistics by relation OID and column name.
pub type StatsMap = HashMap<(u32, String), ColumnStats>;

pub struct DatabaseService {
    client: Client,
}

impl DatabaseService {
    pub async fn connect(cfg: DatabaseConfig) -> Result<Self, AppError> {
        let mut config = match &cfg.dsn {
            Some(dsn) => dsn
                .parse::<Config>()
                .map_err(|e| AppError::Validation(format!("invalid DSN: {}", describe(&e))))?,
            None => {
                let mut c = Config::new();
                let host = cfg
                    .host
                    .clone()
                    .or_else(|| detect_socket(cfg.port))
                    .unwrap_or_else(|| "localhost".into());
                c.host(host).port(cfg.port).user(&cfg.user);
                if !cfg.password.is_empty() {
                    c.password(&cfg.password);
                }
                c
            }
        };
        if !cfg.dbname.is_empty() {
            config.dbname(&cfg.dbname);
        }
        config.application_name("pg_size_estimator");

        let uses_socket = config
            .get_hosts()
            .iter()
            .any(|h| matches!(h, tokio_postgres::config::Host::Unix(_)));
        config.ssl_mode(match cfg.sslmode {
            // A Unix socket never leaves the machine and has no TLS.
            _ if uses_socket => DriverSslMode::Disable,
            SslMode::Disable => DriverSslMode::Disable,
            SslMode::Prefer => DriverSslMode::Prefer,
            SslMode::Require | SslMode::VerifyFull => DriverSslMode::Require,
        });
        let connector = tls::connector(
            if uses_socket {
                SslMode::Disable
            } else {
                cfg.sslmode
            },
            cfg.sslrootcert.as_deref(),
        )?;

        info!("connecting to {:?}", config.get_hosts());
        let (client, connection) = config
            .connect(connector)
            .await
            .map_err(|e| AppError::Connection(describe(&e)))?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                warn!("connection closed: {e}");
            }
        });

        let db = Self { client };
        db.check_version().await?;
        if let Some(schema) = &cfg.schema {
            let path = schema
                .split(',')
                .map(|s| quote_ident(s.trim()))
                .collect::<Vec<_>>()
                .join(", ");
            db.client
                .execute("select set_config('search_path', $1, false)", &[&path])
                .await?;
        }
        Ok(db)
    }

    /// Make the server reject any write for the rest of the session.
    pub async fn set_read_only(&self) -> Result<(), AppError> {
        self.client
            .batch_execute("set default_transaction_read_only = on")
            .await?;
        Ok(())
    }

    async fn check_version(&self) -> Result<(), AppError> {
        let row = self
            .client
            .query_one(
                "select current_setting('server_version_num')::int, current_setting('server_version')",
                &[],
            )
            .await?;
        if row.get::<_, i32>(0) < MIN_VERSION {
            return Err(AppError::UnsupportedVersion {
                version: row.get(1),
                min_version: "14".into(),
            });
        }
        Ok(())
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    /// Resolve a name exactly as SQL would and read its catalog facts.
    pub async fn relation(&self, name: &str) -> Result<Relation, AppError> {
        if name.trim().is_empty() {
            return Err(AppError::Validation("name cannot be empty".into()));
        }
        let row = self
            .client
            .query_one(
                "select c.oid, c.oid::regclass::text, c.relkind
                 from pg_class c where c.oid = $1::text::regclass",
                &[&name],
            )
            .await
            .map_err(|e| match e.code() {
                Some(c) if *c == SqlState::UNDEFINED_TABLE => AppError::Validation(format!(
                    "relation '{name}' does not exist (use double quotes for names with capitals: '\"MyTable\"')"
                )),
                _ => e.into(),
            })?;
        let oid: u32 = row.get(0);
        let sql_name: String = row.get(1);
        let kind = row.get::<_, i8>(2) as u8 as char;

        let (storage, total_bytes) = self.storage(oid, kind).await?;
        Ok(Relation {
            oid,
            name: name.to_string(),
            sql_name,
            kind,
            columns: self.columns(oid).await?,
            storage,
            total_bytes,
        })
    }

    /// Every relation holding rows at or below `oid`, at any partition depth.
    async fn storage(&self, oid: u32, kind: char) -> Result<(Vec<Storage>, u64), AppError> {
        let rows = self
            .client
            .query(
                "with recursive tree(oid) as (
                     select $1::oid
                     union
                     select i.inhrelid from pg_inherits i join tree t on i.inhparent = t.oid
                 )
                 select c.oid, c.oid::regclass::text, c.relkind, c.reltuples::float8,
                        c.relpages::int8,
                        case when c.relkind in ('r', 'm', 't') then pg_relation_size(c.oid) else 0 end,
                        case when c.relkind in ('r', 'm', 't') then pg_indexes_size(c.oid) else 0 end,
                        case when c.relkind in ('r', 'm', 't') then pg_total_relation_size(c.oid) else 0 end,
                        (select o.option_value::int from pg_options_to_table(c.reloptions) o
                         where o.option_name = 'fillfactor')
                 from tree join pg_class c using (oid)
                 order by c.oid",
                &[&oid],
            )
            .await?;

        let mut storage = Vec::new();
        let mut total = 0u64;
        for r in rows {
            total += r.get::<_, i64>(7).max(0) as u64;
            let relkind = r.get::<_, i8>(2) as u8 as char;
            // Plain inheritance keeps rows in the parent, partitioning does not.
            if !matches!(relkind, 'r' | 'm' | 't') {
                continue;
            }
            let pages = r.get::<_, i64>(5).max(0) as u64 / PAGE;
            let (reltuples, relpages): (f64, i64) = (r.get(3), r.get(4));
            // The planner's method: keep the row density, use the current size.
            let row_count = if pages == 0 {
                Some(0.0)
            } else if reltuples < 0.0 || relpages == 0 {
                None
            } else {
                Some((reltuples / relpages as f64 * pages as f64).round())
            };
            storage.push(Storage {
                oid: r.get(0),
                sql_name: r.get(1),
                pages,
                rows: row_count,
                fillfactor: r.get::<_, Option<i32>>(8).unwrap_or(100) as u64,
                index_bytes: r.get::<_, i64>(6).max(0) as u64,
            });
        }
        if kind != 'p' && storage.is_empty() {
            total = 0;
        }
        Ok((storage, total))
    }

    async fn columns(&self, oid: u32) -> Result<Vec<Column>, AppError> {
        let rows = self
            .client
            .query(
                "select attname::text, atttypid, atttypmod from pg_attribute
                 where attrelid = $1 and attnum > 0 and not attisdropped order by attnum",
                &[&oid],
            )
            .await?;
        let mut types: HashMap<u32, TypeInfo> = HashMap::new();
        let mut columns = Vec::with_capacity(rows.len());
        for r in rows {
            let type_oid: u32 = r.get(1);
            if let std::collections::hash_map::Entry::Vacant(e) = types.entry(type_oid) {
                e.insert(self.type_info(type_oid).await?);
            }
            let ty = types[&type_oid].clone();
            let typmod: i32 = r.get(2);
            columns.push(Column {
                name: r.get(0),
                typmod: if typmod == -1 { ty.typmod } else { typmod },
                ty,
            });
        }
        Ok(columns)
    }

    /// Look up a type by the name used in DDL, such as `varchar(40)`.
    pub async fn type_by_name(&self, name: &str) -> Result<TypeInfo, AppError> {
        let lower = name.trim().to_lowercase();
        let lookup = match lower.as_str() {
            "smallserial" | "serial2" => "smallint",
            "serial" | "serial4" => "integer",
            "bigserial" | "serial8" => "bigint",
            _ => name.trim(),
        };
        let unknown = || AppError::Validation(format!("unknown column type '{name}'"));
        if lookup.is_empty() {
            return Err(unknown());
        }
        let oid: Option<u32> = self
            .client
            .query_one("select to_regtype($1::text)::oid", &[&lookup])
            .await
            .map_err(|e| {
                AppError::Validation(format!("invalid column type '{name}': {}", describe(&e)))
            })?
            .get(0);
        self.type_info(oid.ok_or_else(unknown)?).await
    }

    async fn type_info(&self, oid: u32) -> Result<TypeInfo, AppError> {
        // B-tree support function 4 tells whether equal keys can be merged.
        let r = self
            .client
            .query_one(
                "with recursive base(oid, typtype, typbasetype, typmod, depth) as (
                     select oid, typtype, typbasetype, typtypmod, 0 from pg_type where oid = $1
                     union all
                     select t.oid, t.typtype, t.typbasetype,
                            case when t.typtype = 'd' then t.typtypmod else b.typmod end,
                            b.depth + 1
                     from base b join pg_type t on t.oid = b.typbasetype
                     where b.typtype = 'd'
                 ), stored as (
                     select t.*, b.typmod,
                            case when t.typtype = 'e' then 'anyenum'::regtype::oid
                                 when t.typtype = 'r' then 'anyrange'::regtype::oid
                                 when t.typtype = 'm' then 'anymultirange'::regtype::oid
                                 when t.typtype = 'c' then 'record'::regtype::oid
                                 when t.typcategory = 'A' then 'anyarray'::regtype::oid
                                 when t.oid = 'varchar'::regtype then 'text'::regtype::oid
                                 when t.oid = 'cidr'::regtype then 'inet'::regtype::oid
                                 else t.oid end as keytype
                     from base b join pg_type t using (oid)
                     order by b.depth desc limit 1
                 )
                 select format_type(s.oid, null), s.typlen, s.typalign, s.typmod,
                        (select exists (select from pg_amproc p
                                        where p.amprocfamily = oc.opcfamily
                                          and p.amproclefttype = oc.opcintype
                                          and p.amprocnum = 4)
                         from pg_opclass oc join pg_am am on am.oid = oc.opcmethod
                         where am.amname = 'btree' and oc.opcdefault and oc.opcintype = s.keytype)
                 from stored s",
                &[&oid],
            )
            .await?;
        Ok(TypeInfo {
            name: r.get(0),
            attr: Attr {
                len: r.get(1),
                align: match r.get::<_, i8>(2) as u8 {
                    b'd' => 8,
                    b'i' => 4,
                    b's' => 2,
                    _ => 1,
                },
            },
            typmod: r.get(3),
            btree_dedup: r.get(4),
        })
    }

    /// Planner statistics the current user may read. Missing rows are normal:
    /// `pg_stats` hides columns the user cannot select.
    pub async fn stats(&self, relation: &Relation) -> Result<StatsMap, AppError> {
        let oids: Vec<u32> = relation.storage.iter().map(|s| s.oid).collect();
        let rows = self
            .client
            .query(
                "select c.oid, s.attname::text, s.avg_width, s.null_frac::float8, s.n_distinct::float8
                 from pg_class c
                 join pg_namespace n on n.oid = c.relnamespace
                 join pg_stats s on s.schemaname = n.nspname and s.tablename = c.relname
                 where c.oid = any($1) and not s.inherited",
                &[&oids],
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    (r.get(0), r.get(1)),
                    ColumnStats {
                        avg_width: r.get(2),
                        null_frac: r.get(3),
                        n_distinct: r.get(4),
                    },
                )
            })
            .collect())
    }

    /// Stored widths of `columns` in a small random sample of pages. Returns
    /// `None` when the user may not read them or the sample came back empty.
    pub async fn sample_widths(
        &self,
        relation: &Relation,
        columns: &[&Column],
    ) -> Result<Option<WidthSample>, AppError> {
        let sizes = columns
            .iter()
            .map(|c| format!("pg_column_size({})", quote_ident(&c.name)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut parts: Vec<&Storage> = relation.storage.iter().filter(|s| s.pages > 0).collect();
        parts.sort_by_key(|s| std::cmp::Reverse(s.pages));

        let mut sample = Vec::new();
        for part in parts.into_iter().take(SAMPLED_PARTITIONS) {
            let percent = (100.0 * SAMPLE_PAGES as f64 / part.pages as f64).min(100.0);
            let sql = format!(
                "select array[{sizes}]::int4[] from only {} tablesample system ({percent}) limit {SAMPLE_ROWS}",
                part.sql_name
            );
            match self.client.query(&sql, &[]).await {
                Ok(rows) => sample.extend(rows.into_iter().map(|r| {
                    r.get::<_, Vec<Option<i32>>>(0)
                        .into_iter()
                        .map(|v| v.map(|v| v.max(0) as u64))
                        .collect::<Vec<_>>()
                })),
                Err(e) if e.code() == Some(&SqlState::INSUFFICIENT_PRIVILEGE) => return Ok(None),
                Err(e) => return Err(e.into()),
            }
        }
        Ok((!sample.is_empty()).then_some(sample))
    }

    pub async fn exact_count(&self, storage: &Storage) -> Result<f64, AppError> {
        let sql = format!("select count(*) from only {}", storage.sql_name);
        Ok(self.client.query_one(&sql, &[]).await?.get::<_, i64>(0) as f64)
    }

    /// Rows and row bytes whose timestamp falls in the last `days` days.
    pub async fn growth_window(
        &self,
        relation: &Relation,
        column: &Column,
        days: u32,
    ) -> Result<(u64, u64), AppError> {
        let col = quote_ident(&column.name);
        let sql = format!(
            "select count(*), coalesce(sum(pg_column_size(t.*)), 0)::int8 from {} t
             where t.{col} >= now() - make_interval(days => $1) and t.{col} <= now()",
            relation.sql_name
        );
        let days = i32::try_from(days)
            .map_err(|_| AppError::Validation("lookback days is too large".into()))?;
        let r = self.client.query_one(&sql, &[&days]).await?;
        Ok((r.get::<_, i64>(0) as u64, r.get::<_, i64>(1) as u64))
    }

    async fn setting(&self, name: &str) -> String {
        let row = self
            .client
            .query_one("select current_setting($1, true)", &[&name])
            .await;
        match row {
            Ok(r) => r
                .get::<_, Option<String>>(0)
                .unwrap_or_else(|| "unavailable".into()),
            Err(e) => format!("unavailable ({})", describe(&e)),
        }
    }

    /// Settings and filesystem facts that affect observed sizes.
    pub async fn environment(&self, table: Option<&str>) -> Result<serde_json::Value, AppError> {
        let data_directory = self.setting("data_directory").await;
        let same_host: bool = self
            .client
            .query_one(
                "select inet_server_addr() is not distinct from inet_client_addr()",
                &[],
            )
            .await?
            .get(0);
        let filesystem = if !same_host {
            "unknown (the server runs on another machine)".into()
        } else if data_directory.starts_with("unavailable") {
            "unknown (data_directory is not readable by this user)".into()
        } else {
            filesystem_type(&data_directory)
        };

        let mut settings = serde_json::Map::new();
        for name in [
            "block_size",
            "wal_block_size",
            "wal_segment_size",
            "segment_size",
            "default_toast_compression",
            "default_table_access_method",
        ] {
            settings.insert(name.into(), self.setting(name).await.into());
        }
        let mut out = json!({
            "server_version": self.setting("server_version").await,
            "filesystem_type": filesystem,
            "data_directory": data_directory,
            "postgres_settings": settings,
        });

        if let Some(table) = table {
            let relation = self.relation(table).await?;
            let r = self
                .client
                .query_one(
                    "select pg_relation_filepath(c.oid), c.reloptions, t.reloptions
                     from pg_class c left join pg_class t on t.oid = c.reltoastrelid
                     where c.oid = $1",
                    &[&relation.oid],
                )
                .await?;
            out["table"] = table.into();
            out["table_relation_filepath"] = r.get::<_, Option<String>>(0).into();
            out["table_reloptions"] = r
                .get::<_, Option<Vec<String>>>(1)
                .unwrap_or_default()
                .into();
            out["toast_reloptions"] = r
                .get::<_, Option<Vec<String>>>(2)
                .unwrap_or_default()
                .into();
        }
        Ok(out)
    }
}

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Directory holding a local server socket for `port`.
fn detect_socket(port: u16) -> Option<String> {
    let file = format!(".s.PGSQL.{port}");
    [
        "/var/run/postgresql", // Debian, Ubuntu, RHEL
        "/tmp",                // source builds, macOS
        "/var/run/edb-pge",    // EDB Postgres Extended
        "/var/run/edb-as",     // EDB Postgres Advanced Server
    ]
    .into_iter()
    .find(|dir| Path::new(dir).join(&file).exists())
    .map(str::to_string)
}

fn filesystem_type(path: &str) -> String {
    match ProcessCommand::new("stat")
        .args(["-f", "-c", "%T", path])
        .output()
    {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        _ => "unknown (data directory is not accessible)".into(),
    }
}
