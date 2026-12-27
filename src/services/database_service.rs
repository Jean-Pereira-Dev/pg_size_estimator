//! Read-only access to PostgreSQL: connection, catalog facts and row samples.

use crate::config::database::{DatabaseConfig, SslMode};
use crate::models::relation::{Column, ColumnStats, Relation, Storage, TypeInfo};
use crate::services::index_sql::quote_ident;
use crate::services::layout::{Attr, KeyGroup, PAGE};
use crate::services::other_indexes::GinKeys;
use crate::services::tls;
use crate::utils::error::{describe, AppError};
use log::{info, warn};
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command as ProcessCommand;
use tokio_postgres::config::{Host, SslMode as DriverSslMode};
use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, Config};

const MIN_VERSION: i32 = 140_000;
/// Pages read per table or partition when sampling row widths.
const SAMPLE_PAGES: u64 = 500;
/// Rows kept from those pages, spread evenly over them.
const SAMPLE_ROWS: u64 = 10_000;
/// Largest partitions sampled; the others are assumed to look alike.
pub const SAMPLED_PARTITIONS: usize = 5;

/// How a GIN index takes a value apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GinEntries {
    Array,
    TextSearch,
    Json,
    /// `jsonb_path_ops`
    JsonPaths,
}

impl GinEntries {
    /// A subquery with one row `k` for each key in `d.v`.
    fn sql(self) -> &'static str {
        match self {
            GinEntries::Array => "select distinct u.k from unnest(d.v) u(k)",
            GinEntries::TextSearch => "select u.k from unnest(tsvector_to_array(d.v)) u(k)",
            // Object keys and array strings share a kind. Long values are hashed.
            GinEntries::Json => {
                "with recursive w(v, in_array) as (
                     select d.v, false
                     union all
                     select x.v, x.in_array from w cross join lateral (
                         select value, false from jsonb_each(
                             case jsonb_typeof(w.v) when 'object' then w.v end)
                         union all
                         select value, true from jsonb_array_elements(
                             case jsonb_typeof(w.v) when 'array' then w.v end)
                     ) x(v, in_array)
                 )
                 select distinct case when octet_length(t) > 125 then left(md5(t), 9) else kind || t end
                 from (
                     select 'k' as kind, o.key as t from w cross join lateral jsonb_object_keys(
                         case jsonb_typeof(w.v) when 'object' then w.v end) o(key)
                     union all
                     select case jsonb_typeof(v)
                                when 'string' then case when in_array then 'k' else 's' end
                                when 'number' then 'n'
                                when 'boolean' then 'b'
                                else '0' end,
                            case jsonb_typeof(v)
                                when 'number' then trim_scale((v #>> '{}')::numeric)::text
                                when 'boolean' then left(v #>> '{}', 1)
                                else coalesce(v #>> '{}', '') end
                     from w where jsonb_typeof(v) not in ('object', 'array')
                 ) e"
            }
            GinEntries::JsonPaths => {
                "with recursive w(v, path) as (
                     select d.v, ''
                     union all
                     select x.v, x.path from w cross join lateral (
                         select value, w.path || '/' || key from jsonb_each(
                             case jsonb_typeof(w.v) when 'object' then w.v end)
                         union all
                         select value, w.path from jsonb_array_elements(
                             case jsonb_typeof(w.v) when 'array' then w.v end)
                     ) x(v, path)
                 )
                 select distinct hashtext(path || '=' || v::text) from w
                 where jsonb_typeof(v) not in ('object', 'array')"
            }
        }
    }
}

/// Keys of a GIN index in the rows that were read.
#[derive(Debug, Clone)]
pub struct GinSample {
    pub rows: f64,
    pub groups: Vec<GinKeys>,
}

/// The condition of an index on all rows.
pub const NO_FILTER: &str = "true";
/// Pages read to find the share of rows that meet a condition.
const CONDITION_PAGES: f64 = 5000.0;
/// Pages read to see how columns depend on each other, with about one row from each:
/// neighbouring rows are often alike.
const COMBINATION_PAGES: f64 = 3000.0;

/// How a B-tree stores a `name`.
const CSTRING: Attr = Attr { len: -2, align: 1 };

/// Sampled widths: one entry per row, one value per column, `None` for NULL.
pub type WidthSample = Vec<Vec<Option<u64>>>;

/// Statistics by relation OID and column name.
pub type StatsMap = HashMap<(u32, String), ColumnStats>;

/// Different values found in a sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SampledValues {
    pub rows: f64,
    pub distinct: f64,
    /// Values that occur once in the sample.
    pub once: f64,
}

/// How often the keys of an index occur in one table or partition.
#[derive(Debug, Clone, Default)]
pub struct KeyCounts {
    pub groups: Vec<KeyGroup>,
    /// Rows where every key column is NULL.
    pub null_rows: f64,
}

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
        if config.get_password().is_none() && !cfg.password.is_empty() {
            config.password(&cfg.password);
        }
        config.application_name("pg_size_estimator");

        let sockets = config
            .get_hosts()
            .iter()
            .filter(|h| matches!(h, Host::Unix(_)))
            .count();
        let uses_socket = sockets > 0;
        // The driver has one TLS setting for all hosts.
        if uses_socket && sockets < config.get_hosts().len() {
            match cfg.sslmode {
                SslMode::Require | SslMode::VerifyFull => {
                    return Err(AppError::Validation(
                        "this sslmode needs TLS for every host, but the DSN lists a socket as well; list only host names".into(),
                    ));
                }
                SslMode::Prefer => {
                    warn!("not using TLS, because the DSN lists a socket as well as a host name")
                }
                SslMode::Disable => {}
            }
        }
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
            .map_err(|e| AppError::Connection(connection_error(describe(&e))))?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                warn!("connection closed: {e}");
            }
        });

        let db = Self { client };
        db.check_version().await?;
        if let Some(schema) = &cfg.schema {
            let path = search_path(schema);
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
            // The sizes are NULL if the relation was dropped in the meantime.
            let (Some(heap), Some(indexes), Some(all)) = (
                r.get::<_, Option<i64>>(5),
                r.get::<_, Option<i64>>(6),
                r.get::<_, Option<i64>>(7),
            ) else {
                continue;
            };
            total += all.max(0) as u64;
            let relkind = r.get::<_, i8>(2) as u8 as char;
            // Plain inheritance keeps rows in the parent, partitioning does not.
            if !matches!(relkind, 'r' | 'm' | 't') {
                continue;
            }
            let pages = heap.max(0) as u64 / PAGE;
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
                index_bytes: indexes.max(0) as u64,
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
                "select attname::text, atttypid, atttypmod, attgenerated = 'v' from pg_attribute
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
            let name: String = r.get(0);
            columns.push(Column {
                sql: quote_ident(&name),
                stats_from: name.clone(),
                name,
                typmod: if typmod == -1 { ty.typmod } else { typmod },
                ty,
                is_virtual: r.get(3),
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
        // Support function 4 tells whether equal keys can be merged. As in the
        // server, a class for a binary-compatible type will do.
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
                        k.dedup, k.as_cstring
                 from stored s
                 left join lateral (
                     select exists (
                                select from pg_amproc p
                                where p.amprocfamily = oc.opcfamily
                                  and p.amproclefttype = oc.opcintype
                                  and p.amprocnum = 4
                            ) as dedup,
                            oc.opckeytype = 'cstring'::regtype as as_cstring
                     from pg_opclass oc
                     join pg_am am on am.oid = oc.opcmethod
                     join pg_type t on t.oid = oc.opcintype
                     where am.amname = 'btree'
                       and oc.opcdefault
                       and (oc.opcintype = s.keytype or exists (
                           select from pg_cast c
                           where c.castsource = s.keytype
                             and c.casttarget = oc.opcintype
                             and c.castmethod = 'b'
                             and c.castcontext = 'i'
                       ))
                     order by (oc.opcintype = s.keytype) desc,
                              t.typispreferred desc,
                              oc.oid
                     limit 1
                 ) k on true",
                &[&oid],
            )
            .await?;
        let attr = Attr {
            len: r.get(1),
            align: match r.get::<_, i8>(2) as u8 {
                b'd' => 8,
                b'i' => 4,
                b's' => 2,
                _ => 1,
            },
        };
        Ok(TypeInfo {
            name: r.get(0),
            attr,
            key_attr: if r.get::<_, Option<bool>>(5) == Some(true) {
                CSTRING
            } else {
                attr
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
                "select c.oid, s.attname::text, s.avg_width, s.null_frac::float8, s.n_distinct::float8,
                        coalesce(s.most_common_freqs::float8[], '{}'),
                        300 * coalesce(nullif(a.attstattarget::int, -1),
                                       current_setting('default_statistics_target')::int)::float8
                 from pg_class c
                 join pg_namespace n on n.oid = c.relnamespace
                 join pg_stats s on s.schemaname = n.nspname and s.tablename = c.relname
                 join pg_attribute a on a.attrelid = c.oid and a.attname = s.attname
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
                        common: r.get(5),
                        sampled_rows: r.get(6),
                    },
                )
            })
            .collect())
    }

    /// Stored widths of `columns` in a small random sample of pages. Returns
    /// `None` when the user may not read them or the sample came back empty.
    /// `thorough` reads ten times as many pages.
    pub async fn sample_widths(
        &self,
        relation: &Relation,
        columns: &[&Column],
        thorough: bool,
        filter: &str,
    ) -> Result<Option<WidthSample>, AppError> {
        let pages_wanted = SAMPLE_PAGES * if thorough { 10 } else { 1 };
        let sizes = columns
            .iter()
            .map(|c| match &c.sql {
                _ if c.is_virtual => "null::int4".into(),
                name if c.ty.attr == CSTRING => format!("octet_length({name}::text) + 1"),
                name if *name == quote_ident(&c.name) => format!("pg_column_size({name})"),
                // A computed value is not packed yet; a row packs it as an index does.
                value => format!(
                    "case when {value} is not null then pg_column_size(row({value})) - 24 end"
                ),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut parts: Vec<&Storage> = relation.storage.iter().filter(|s| s.pages > 0).collect();
        parts.sort_by_key(|s| std::cmp::Reverse(s.pages));
        let mut sample = Vec::new();

        for part in parts.iter().take(SAMPLED_PARTITIONS) {
            let percent = (100.0 * pages_wanted as f64 / part.pages as f64).min(100.0);
            let from = format!("only {}", part.sql_name);
            match self
                .sample(&sizes, &from, percent, SAMPLE_ROWS, filter)
                .await?
            {
                Some(rows) => sample.extend(rows),
                // SELECT is usually granted on the parent alone.
                None if part.oid != relation.oid => {
                    let pages = parts.iter().map(|s| s.pages).sum::<u64>();
                    let percent = (100.0 * pages_wanted as f64 * SAMPLED_PARTITIONS as f64
                        / pages as f64)
                        .min(100.0);
                    let wanted = SAMPLE_ROWS * SAMPLED_PARTITIONS as u64;
                    return Ok(self
                        .sample(&sizes, &relation.sql_name, percent, wanted, filter)
                        .await?
                        .filter(|rows| !rows.is_empty()));
                }
                None => return Ok(None),
            }
        }

        Ok((!sample.is_empty()).then_some(sample))
    }

    async fn sample(
        &self,
        sizes: &str,
        from: &str,
        percent: f64,
        wanted: u64,
        filter: &str,
    ) -> Result<Option<WidthSample>, AppError> {
        // Pages arrive in table order, so a LIMIT alone would keep only the oldest rows.
        let sql = format!(
            "select array[{sizes}]::int4[] from {from} tablesample system ({percent})
             where {filter} order by random() limit {wanted}"
        );
        match self.client.query(&sql, &[]).await {
            Ok(rows) => Ok(Some(
                rows.into_iter()
                    .map(|r| {
                        r.get::<_, Vec<Option<i32>>>(0)
                            .into_iter()
                            .map(|v| v.map(|v| v.max(0) as u64))
                            .collect()
                    })
                    .collect(),
            )),
            Err(e) if e.code() == Some(&SqlState::INSUFFICIENT_PRIVILEGE) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Rows per storage relation, read through the parent so that only it needs
    /// a grant. Relations without rows are absent.
    pub async fn exact_counts(
        &self,
        relation: &Relation,
        filter: &str,
    ) -> Result<HashMap<u32, f64>, AppError> {
        if relation.storage.len() == 1 && relation.storage[0].oid == relation.oid {
            let sql = format!(
                "select count(*) from only {} where {filter}",
                relation.sql_name
            );
            let row = self.client.query_one(&sql, &[]).await?;
            return Ok(HashMap::from([(relation.oid, row.get::<_, i64>(0) as f64)]));
        }

        let sql = format!(
            "select tableoid, count(*) from {} where {filter} group by tableoid",
            relation.sql_name
        );
        let rows = self.client.query(&sql, &[]).await?;
        Ok(rows
            .into_iter()
            .map(|r| (r.get::<_, u32>(0), r.get::<_, i64>(1) as f64))
            .collect())
    }

    /// How often each key occurs, per storage relation. Reads the whole table.
    pub async fn key_counts(
        &self,
        relation: &Relation,
        columns: &[&Column],
        filter: &str,
    ) -> Result<HashMap<u32, KeyCounts>, AppError> {
        let only = if relation.is_partitioned() {
            ""
        } else {
            "only "
        };
        let list = |f: &dyn Fn(usize) -> String| -> String {
            (0..columns.len()).map(f).collect::<Vec<_>>().join(", ")
        };
        let keys = list(&|i| format!("k{i}"));
        // A row value is laid out like an index entry, but has a larger header.
        // An index stores a `name` as text without padding.
        let row = list(&|i| {
            if columns[i].ty.attr == CSTRING {
                format!("k{i}::text")
            } else {
                format!("k{i}")
            }
        });
        let null_header = (23 + columns.len().div_ceil(8)).div_ceil(8) * 8;
        let sql = format!(
            "select part, is_null, n::float8, count(*)::float8,
                    avg(ceil((pg_column_size(row({row}))
                              - case when has_null then {null_header} - 16 else 24 - 8 end
                             ) / 8.0) * 8)::float8
             from (select part, n, {keys},
                          num_nonnulls({keys}) = 0 as is_null, num_nulls({keys}) > 0 as has_null
                   from (select t.tableoid as part, {}, count(*) as n
                         from {only}{} t where {filter} group by t.tableoid, {}) g) k
             group by part, is_null, n",
            list(&|i| format!("{} as k{i}", columns[i].sql)),
            relation.sql_name,
            list(&|i| columns[i].sql.clone()),
        );
        let mut counts: HashMap<u32, KeyCounts> = HashMap::new();
        for r in self.client.query(&sql, &[]).await? {
            let part = counts.entry(r.get(0)).or_default();
            let group = KeyGroup {
                count: r.get(2),
                keys: r.get(3),
                tuple: r.get(4),
            };
            if r.get(1) {
                part.null_rows += group.count * group.keys;
            } else {
                part.groups.push(group);
            }
        }
        Ok(counts)
    }

    /// Different values in a sample: one entry for each column, then one for all
    /// columns together. `None` when there is nothing to read.
    pub async fn sample_combinations(
        &self,
        storage: &Storage,
        rows: f64,
        columns: &[&Column],
        filter: &str,
    ) -> Result<Option<Vec<SampledValues>>, AppError> {
        if storage.pages == 0 || rows < 1.0 {
            return Ok(None);
        }
        // `rows` counts the rows that meet the condition; if they are few, read more pages.
        let per_page = rows / storage.pages as f64;
        let pages = COMBINATION_PAGES * (1.0 / per_page).clamp(1.0, 5.0);
        let percent = (100.0 * pages / storage.pages as f64).min(100.0);
        let keep = (COMBINATION_PAGES / (rows * percent / 100.0)).min(1.0);
        let names =
            |f: &dyn Fn(usize) -> String| -> Vec<String> { (0..columns.len()).map(f).collect() };
        let all = names(&|i| format!("k{i}")).join(", ");
        // With a single column, the column and the combination are the same.
        let mut sets = names(&|i| format!("(k{i})"));
        if sets.len() > 1 {
            sets.push(format!("({all})"));
        }
        let values = names(&|i| format!("{} as k{i}", columns[i].sql)).join(", ");
        let sql = format!(
            "select sum(n)::float8, count(*)::float8, count(*) filter (where n = 1)::float8
             from (select grouping({all}) as g, count(*) as n
                   from (select {values} from only {}
                         tablesample system ({percent})
                         where random() < {keep} and {filter}) s
                   group by grouping sets ({})) k
             group by g order by g desc",
            storage.sql_name,
            sets.join(", "),
        );
        match self.client.query(&sql, &[]).await {
            // The same column twice gives fewer groups; there is nothing to learn then.
            Ok(found) if found.len() == sets.len() => Ok(Some(
                found
                    .iter()
                    .map(|r| SampledValues {
                        rows: r.get(0),
                        distinct: r.get(1),
                        once: r.get(2),
                    })
                    .collect(),
            )),
            Ok(_) => Ok(None),
            Err(e) if e.code() == Some(&SqlState::INSUFFICIENT_PRIVILEGE) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Rows that meet a condition, as a share of all rows, and its relative error.
    /// `None` when the rows cannot be read.
    pub async fn share_of_rows(
        &self,
        storage: &Storage,
        filter: &str,
    ) -> Result<Option<(f64, f64)>, AppError> {
        if storage.pages == 0 {
            return Ok(Some((0.0, 0.0)));
        }
        let percent = (100.0 * CONDITION_PAGES / storage.pages as f64).min(100.0);
        let sql = format!(
            "select count(*)::float8, count(*) filter (where {filter})::float8,
                    count(distinct (ctid::text::point)[0]) filter (where {filter})::float8
             from only {} tablesample system ({percent})",
            storage.sql_name
        );
        match self.client.query_one(&sql, &[]).await {
            Ok(r) => {
                let (all, matching, pages): (f64, f64, f64) = (r.get(0), r.get(1), r.get(2));
                let share = matching / all.max(1.0);
                // Matching rows are often neighbours, so pages count, not rows.
                let error = if percent >= 100.0 {
                    0.0
                } else {
                    2.0 / pages.max(1.0).sqrt()
                };
                Ok(Some((share, error)))
            }
            Err(e) if e.code() == Some(&SqlState::INSUFFICIENT_PRIVILEGE) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Keys a GIN index would hold, from all rows or from about `SAMPLE_ROWS`.
    pub async fn gin_keys(
        &self,
        storage: &Storage,
        column: &Column,
        entries: GinEntries,
        filter: &str,
        all_rows: bool,
    ) -> Result<GinSample, AppError> {
        let percent = (100.0 * COMBINATION_PAGES / storage.pages.max(1) as f64).min(100.0);
        let (sample, limit) = if all_rows {
            (String::new(), String::new())
        } else {
            (
                format!("tablesample system ({percent})"),
                format!("order by random() limit {SAMPLE_ROWS}"),
            )
        };
        let sql = format!(
            "with d as materialized (
                 select {} as v, (ctid::text::point)[0] as page
                 from only {} {sample} where {filter} {limit}
             )
             select (select count(*) from d)::float8, n::float8, count(*)::float8,
                    avg(size)::float8, avg(span)::float8, avg(pages)::float8
             from (select sum(n) as n, max(size) as size, count(*) as pages,
                          max(page) - min(page) + 1 as span
                   from (select e.k, d.page, count(*) as n,
                                max(pg_column_size(row(e.k)) - 24) as size
                         from d left join lateral ({}) e(k) on true
                         group by e.k, d.page) p
                   group by k) g
             group by n, ceil(size / 8.0), floor(ln(span))", // entries are padded to 8 bytes
            column.sql,
            storage.sql_name,
            entries.sql()
        );
        let found = self.client.query(&sql, &[]).await?;
        Ok(GinSample {
            rows: found.first().map_or(0.0, |r| r.get(0)),
            groups: found
                .iter()
                .map(|r| GinKeys {
                    rows: r.get(1),
                    keys: r.get(2),
                    size: r.get(3),
                    span: r.get(4),
                    pages: r.get(5),
                })
                .collect(),
        })
    }

    /// Memory in bytes a GIN build may use before it writes, for a table of `pages`
    /// pages. Parallel builds, from PostgreSQL 18, always write all keys in order.
    pub async fn gin_build_limit(&self, pages: u64) -> Result<f64, AppError> {
        let row = self
            .client
            .query_one(
                "select memory::float8,
                        current_setting('server_version_num')::int >= 180000
                        and $1 >= pg_size_bytes(current_setting('min_parallel_table_scan_size'))
                        and workers > 0 and memory / 2 >= 32 * 1024 * 1024
                 from (select pg_size_bytes(current_setting('maintenance_work_mem')) as memory,
                              current_setting('max_parallel_maintenance_workers')::int as workers) s",
                &[&((pages * PAGE) as i64)],
            )
            .await?;
        Ok(if row.get(1) {
            f64::INFINITY
        } else {
            row.get(0)
        })
    }

    /// The type of an expression over the columns of a relation.
    pub async fn expression_type(
        &self,
        relation: &Relation,
        sql: &str,
    ) -> Result<TypeInfo, AppError> {
        let statement = self
            .client
            .prepare(&format!("select {sql} from {}", relation.sql_name))
            .await
            .map_err(|e| {
                AppError::Validation(format!("cannot use {sql} as a key: {}", describe(&e)))
            })?;
        self.type_info(statement.columns()[0].type_().oid()).await
    }

    /// Fails with the reason when PostgreSQL does not accept a condition.
    pub async fn check_condition(&self, relation: &Relation, sql: &str) -> Result<(), AppError> {
        self.client
            .prepare(&format!("select from {} where {sql}", relation.sql_name))
            .await
            .map_err(|e| AppError::Validation(format!("invalid condition: {}", describe(&e))))?;
        Ok(())
    }

    /// Column sets that a unique index or primary key covers, by relation OID.
    pub async fn unique_columns(
        &self,
        relation: &Relation,
    ) -> Result<Vec<(u32, Vec<String>)>, AppError> {
        let oids: Vec<u32> = relation.storage.iter().map(|s| s.oid).collect();
        let rows = self
            .client
            .query(
                "select i.indrelid, array_agg(a.attname::text)
                 from pg_index i
                 cross join lateral unnest(i.indkey::int2[]) with ordinality k(attnum, n)
                 left join pg_attribute a
                        on a.attrelid = i.indrelid and a.attnum = k.attnum and k.attnum > 0
                 where i.indrelid = any($1) and i.indisunique and i.indisvalid
                   and i.indpred is null and k.n <= i.indnkeyatts
                 group by i.indexrelid, i.indrelid
                 having bool_and(a.attname is not null)",
                &[&oids],
            )
            .await?;
        Ok(rows.into_iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// Most bytes one character can take in this database.
    pub async fn max_char_bytes(&self) -> Result<u32, AppError> {
        let row = self
            .client
            .query_one(
                "select pg_encoding_max_length(encoding) from pg_database where datname = current_database()",
                &[],
            )
            .await?;
        Ok(row.get::<_, i32>(0).max(1) as u32)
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

/// A `search_path` value from schema names written as in SQL.
fn search_path(input: &str) -> String {
    let mut entries: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quoted = false;

    for c in input.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        if c == ',' && !quoted {
            entries.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }
    entries.push(current);

    entries
        .into_iter()
        .map(|entry| entry.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|entry| {
            let name = match entry.strip_prefix('"').and_then(|e| e.strip_suffix('"')) {
                Some(inner) => inner.replace("\"\"", "\""),
                None => entry.to_lowercase(),
            };
            quote_ident(&name)
        })
        .collect::<Vec<String>>()
        .join(", ")
}

/// Explain a certificate that rustls cannot read; libpq accepts it.
fn connection_error(message: String) -> String {
    if message.contains("UnsupportedCertVersion") {
        format!("{}\nhint: the server's certificate uses the old X.509 version 1 format; have it reissued as version 3, or use --sslmode disable if you trust the network (the connection is then not encrypted)", message)
    } else {
        message
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_names_follow_sql_rules() {
        let cases = [
            (r#"Sales"#, r#""sales""#),
            (r#""Sales""#, r#""Sales""#),
            (r#"a, "B,c""#, r#""a", "B,c""#),
            (r#""we""ird""#, r#""we""ird""#),
            (r#"$user,public,"#, r#""$user", "public""#),
        ];

        for (input, expected) in cases {
            assert_eq!(search_path(input), expected);
        }
    }

    #[tokio::test]
    async fn a_socket_in_the_dsn_does_not_switch_off_verification() {
        let cfg = DatabaseConfig {
            dsn: Some("host=/nonexistent,localhost user=u dbname=d".into()),
            sslmode: SslMode::VerifyFull,
            ..Default::default()
        };
        assert!(matches!(
            DatabaseService::connect(cfg).await,
            Err(AppError::Validation(_))
        ));
    }

    #[test]
    fn old_certificates_get_a_hint() {
        let msg = "error performing TLS handshake: invalid peer certificate: Other(OtherError(UnsupportedCertVersion))";
        let result = connection_error(msg.to_string());
        assert!(result.starts_with(msg));
        assert!(result.contains("--sslmode disable"));
        assert_eq!(
            connection_error("connection refused".to_string()),
            "connection refused"
        );
    }
}
