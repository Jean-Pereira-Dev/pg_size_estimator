//! Turns catalog facts and the page model into estimates.

use crate::models::estimation::{Confidence, EstimationOutput, NewColumnAssumption};
use crate::models::relation::{Column, ColumnStats, Relation, Storage, TypeInfo};
use crate::services::database_service::{
    DatabaseService, GinEntries, GinSample, SampledValues, StatsMap, WidthSample, NO_FILTER,
    SAMPLED_PARTITIONS,
};
use crate::services::index_sql::{self, Key};
use crate::services::layout::{self, Attr, BtreeKeys, StoredRow, TupleSize, PAGE};
use crate::services::other_indexes::{self, GinKeys};
use crate::utils::error::AppError;
use serde_json::json;
use std::collections::BTreeMap;

pub struct EstimationController {
    db: DatabaseService,
    exact_count: bool,
}

/// The access method of an index.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum IndexMethod {
    #[default]
    Btree,
    /// For jsonb, arrays and full-text search
    Gin,
    /// For very large tables in the order of the column
    Brin,
}

/// Clauses of `CREATE INDEX` that change its size.
#[derive(Debug, Clone, Default)]
pub struct IndexOptions {
    pub method: IndexMethod,
    /// Use `jsonb_path_ops` in a GIN index.
    pub path_ops: bool,
    pub unique: bool,
    /// Columns stored in the index but not part of the key.
    pub include: Vec<String>,
    /// The condition of a partial index, in the forms `index_sql` accepts.
    pub condition: Option<String>,
}

/// Row counts, one per storage relation.
struct RowCounts {
    per_storage: Vec<f64>,
    total: f64,
}

/// Stored size of a value that does not exist yet.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Width {
    low: u64,
    typical: u64,
    high: u64,
    confidence: Confidence,
}

impl Width {
    fn exact(size: u64) -> Self {
        Self {
            low: size,
            typical: size,
            high: size,
            confidence: Confidence::High,
        }
    }
}

/// Number of different keys, and the limits it may lie between.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Distinct {
    low: f64,
    typical: f64,
    high: f64,
}

impl Distinct {
    fn exactly(n: f64) -> Self {
        Self {
            low: n,
            typical: n,
            high: n,
        }
    }
}

/// Collects what an estimate depends on.
struct Basis {
    confidence: Confidence,
    assumptions: Vec<String>,
}

impl Basis {
    fn new() -> Self {
        Self {
            confidence: Confidence::High,
            assumptions: Vec::new(),
        }
    }

    fn assume(&mut self, at_most: Confidence, text: impl Into<String>) {
        self.confidence = self.confidence.min(at_most);
        self.assumptions.push(text.into());
    }
}

impl EstimationController {
    pub fn new(db: DatabaseService) -> Self {
        Self {
            db,
            exact_count: false,
        }
    }

    /// Count rows with `count(*)` instead of using planner statistics.
    pub fn with_exact_count(mut self, exact: bool) -> Self {
        self.exact_count = exact;
        self
    }

    pub fn db_service(&self) -> &DatabaseService {
        &self.db
    }

    pub async fn estimate_table_size(&self, name: &str) -> Result<EstimationOutput, AppError> {
        let rel = self.db.relation(name).await?;
        require_kind(&rel, "rpmt", "a table")?;
        let rows: Option<f64> = if self.exact_count {
            Some(self.db.exact_counts(&rel, NO_FILTER).await?.values().sum())
        } else {
            rel.storage.iter().map(|s| s.rows).sum()
        };
        let mut notes = if rel.is_partitioned() {
            format!(
                "Partitioned table with {} partitions.",
                rel.partition_count()
            )
        } else {
            "Non-partitioned table.".to_string()
        };
        notes.push_str(" Size reported by PostgreSQL, including indexes and TOAST.");
        if rows.is_none() {
            notes.push_str(" The row count is unknown because the table was never analyzed.");
        }
        Ok(EstimationOutput {
            object: format!("table {}", rel.name),
            estimated_size_bytes: rel.total_bytes,
            confidence: Confidence::Measured,
            notes,
            assumptions: vec![],
            details: json!({
                "row_count_estimate": rows.map(|r| r as u64),
                "partitioned": rel.is_partitioned(),
                "partitions": rel.partition_count(),
                "index_bytes": index_bytes(&rel),
            }),
        })
    }

    /// Heap size the page model predicts for a table as it stands, without bloat.
    pub async fn model_heap_size(&self, name: &str) -> Result<u64, AppError> {
        let rel = self.db.relation(name).await?;
        let mut basis = Basis::new();
        let stats = self.db.stats(&rel).await?;
        let columns: Vec<&Column> = rel.columns.iter().collect();
        let widths = self.widths(&rel, &columns, &stats, &mut basis).await?;
        let attrs: Vec<Attr> = columns.iter().map(|c| c.ty.attr).collect();
        let tuple = tuple_size(widths.iter().map(|w| layout::stored_row(&attrs, w).heap));
        let rows = self.rows(&rel, tuple, &mut basis).await?;
        Ok(heap_bytes(&rel, &rows, tuple))
    }

    pub async fn estimate_add_column(
        &self,
        table: &str,
        column_type: &str,
        nullable: bool,
        assumption: NewColumnAssumption,
        avg_length: Option<u32>,
    ) -> Result<EstimationOutput, AppError> {
        let rel = self.db.relation(table).await?;
        require_kind(&rel, "rp", "a table")?;
        let ty = self.db.type_by_name(column_type).await?;
        let mut basis = Basis::new();
        let char_bytes = self.db.max_char_bytes().await?;
        let width = new_value_width(&ty, column_type, avg_length, char_bytes, &mut basis)?;

        let stats = self.db.stats(&rel).await?;
        let columns: Vec<&Column> = rel.columns.iter().collect();
        let sample = self.widths(&rel, &columns, &stats, &mut basis).await?;
        let mut attrs: Vec<Attr> = columns.iter().map(|c| c.ty.attr).collect();
        let stored: Vec<StoredRow> = sample
            .iter()
            .map(|w| layout::stored_row(&attrs, w))
            .collect();
        let before = tuple_size(stored.iter().map(|r| r.heap));
        let rows = self.rows(&rel, before, &mut basis).await?;
        let old_heap = heap_bytes(&rel, &rows, before);

        attrs.push(ty.attr);
        // Heap and added TOAST bytes once every row holds a value of `size`, and
        // whether values move to TOAST.
        let filled = |size: u64| -> (u64, bool) {
            let after: Vec<StoredRow> = sample
                .iter()
                .map(|w| layout::stored_row(&attrs, &[&w[..], &[Some(size)]].concat()))
                .collect();
            let moved = after.iter().map(|r| r.toast).sum::<f64>()
                - stored.iter().map(|r| r.toast).sum::<f64>();
            let toast = rows.total * moved.max(0.0) / sample.len().max(1) as f64;
            let heap = heap_bytes(&rel, &rows, tuple_size(after.iter().map(|r| r.heap)));
            (heap + toast as u64, moved > 0.0)
        };
        let growth = |size| filled(size).0.saturating_sub(old_heap);

        let (new_heap, toasted) = filled(width.typical);
        if toasted {
            basis.assume(
                Confidence::Low,
                "values are large enough for TOAST; compression is not modelled, so the real size may be much smaller",
            );
        }
        let eventual = growth(width.typical);
        // UPDATE writes a new version of every row and index entry; the old
        // ones stay until vacuum.
        let peak = if rows.total > 0.0 {
            new_heap + index_bytes(&rel)
        } else {
            0
        };
        let immediate = match assumption {
            NewColumnAssumption::Nulls => 0,
            NewColumnAssumption::Filled => eventual,
        };
        let notes = match assumption {
            NewColumnAssumption::Nulls => {
                "Adding the column changes only the catalog, so nothing grows at first. The estimate is the growth once every row has a value."
            }
            NewColumnAssumption::Filled => {
                "Growth when every existing row gets a value and old row versions are gone."
            }
        };

        Ok(EstimationOutput {
            object: format!("table {} add column {}", rel.name, column_type),
            estimated_size_bytes: eventual,
            confidence: basis.confidence,
            notes: notes.into(),
            assumptions: basis.assumptions,
            details: json!({
                "rows": rows.total as u64,
                "partitioned": rel.is_partitioned(),
                "partitions": rel.partition_count(),
                "per_row_bytes": per_row(eventual, rows.total),
                "immediate_increase_bytes": immediate,
                "eventual_increase_bytes": eventual,
                "eventual_increase_low_bytes": growth(width.low),
                "eventual_increase_high_bytes": growth(width.high),
                "backfill_peak_increase_bytes": peak,
                "value_bytes": width.typical,
                "nullable": nullable,
                "assumption": format!("{assumption:?}"),
                "avg_length_hint": avg_length,
            }),
        })
    }

    pub async fn estimate_create_index(
        &self,
        table: &str,
        columns: &[String],
    ) -> Result<EstimationOutput, AppError> {
        self.estimate_index(table, columns, &IndexOptions::default())
            .await
    }

    /// Like `estimate_create_index`, for `UNIQUE`, `INCLUDE`, conditions and simple
    /// expressions such as `lower(name)` or `data->>'city'`.
    pub async fn estimate_index(
        &self,
        table: &str,
        columns: &[String],
        options: &IndexOptions,
    ) -> Result<EstimationOutput, AppError> {
        if columns.is_empty() || columns.len() + options.include.len() > 32 {
            return Err(AppError::Validation(
                "an index needs between 1 and 32 columns".into(),
            ));
        }
        let mut rel = self.db.relation(table).await?;
        require_kind(&rel, "rpm", "a table or materialized view")?;
        if !rel.is_partitioned() {
            // Tables that merely inherit are not covered by the index.
            let oid = rel.oid;
            rel.storage.retain(|s| s.oid == oid);
        }
        let mut keys = Vec::new();
        for (i, name) in columns.iter().chain(&options.include).enumerate() {
            let included = i >= columns.len();
            let expression;
            let column = match rel.column(name) {
                Some(column) => column,
                None => {
                    expression = self.key_expression(&rel, name).await?;
                    &expression
                }
            };
            if included && column.sql != index_sql::quote_ident(&column.name) {
                return Err(AppError::Validation(
                    "INCLUDE accepts columns only, no expressions".into(),
                ));
            }
            if options.method == IndexMethod::Btree && !included && column.ty.btree_dedup.is_none()
            {
                return Err(AppError::Validation(format!(
                    "type {} of column '{}' cannot be used in a B-tree index",
                    column.ty.name, column.name
                )));
            }
            if column.is_virtual {
                return Err(AppError::Validation(format!(
                    "column '{}' is a virtual generated column, which PostgreSQL cannot index",
                    column.name
                )));
            }
            let mut key = column.clone();
            if !included && options.method == IndexMethod::Btree {
                key.ty.attr = key.ty.key_attr;
            }
            keys.push(key);
        }
        let keys: Vec<&Column> = keys.iter().collect();
        let filter = match &options.condition {
            Some(text) => self.condition(&rel, text).await?,
            None => NO_FILTER.to_string(),
        };
        if options.method != IndexMethod::Btree {
            return self
                .estimate_other_index(&rel, columns, &keys, options, &filter)
                .await;
        }
        let partial = options.condition.is_some();
        let no_stats = keys
            .iter()
            .any(|k| !rel.columns.iter().any(|c| c.name == k.stats_from));

        let mut basis = Basis::new();
        let stats = self.db.stats(&rel).await?;
        let sample = self
            .filtered_widths(&rel, &keys, &stats, &filter, &mut basis)
            .await?;
        let attrs: Vec<Attr> = keys.iter().map(|c| c.ty.attr).collect();
        // Inner pages hold the key columns only.
        let separator = tuple_size(
            sample
                .iter()
                .map(|r| layout::index_tuple(&attrs[..columns.len()], &r[..columns.len()])),
        )
        .avg;
        let null_only = sample
            .iter()
            .filter(|r| r.iter().all(Option::is_none))
            .count() as f64
            / sample.len().max(1) as f64;
        let sizes: Vec<u64> = sample
            .iter()
            .filter(|r| r.iter().any(Option::is_some))
            .map(|r| layout::index_tuple(&attrs, r))
            .collect();
        let tuple = tuple_size(sizes.iter().copied());
        if sizes.iter().any(|s| *s > layout::BTREE_MAX_ITEM) {
            basis.assume(
                Confidence::Low,
                "some values exceed the B-tree limit of 2704 bytes; CREATE INDEX fails unless they compress",
            );
        } else if tuple.avg > 512.0 {
            basis.assume(
                Confidence::Medium,
                "long keys may be compressed in the index, which is not modelled",
            );
        }

        // PostgreSQL never merges entries of these indexes when it builds them.
        let dedup = !options.unique
            && options.include.is_empty()
            && keys.iter().all(|c| c.ty.btree_dedup == Some(true));
        let btree = |groups, null_rows| {
            layout::btree_bytes(&BtreeKeys {
                groups,
                null_rows,
                uniform: tuple.uniform,
                separator,
                dedup,
            })
        };

        let (mut low, mut size, mut high) = (0, 0, 0);
        let total_rows;
        if self.exact_count && dedup {
            let mut counts = self.db.key_counts(&rel, &keys, &filter).await?;
            total_rows = counts
                .values()
                .map(|c| c.null_rows + c.groups.iter().map(|g| g.count * g.keys).sum::<f64>())
                .sum();
            for storage in &rel.storage {
                let c = counts.remove(&storage.oid).unwrap_or_default();
                size += btree(c.groups, c.null_rows);
            }
            (low, high) = (size, size);
            if total_rows == 0.0 {
                basis.assume(Confidence::High, "no rows to index");
            }
        } else {
            let heap_tuple = self.whole_row_size(&rel, &stats).await?;
            let rows = if self.exact_count {
                self.exact_rows(&rel, &filter).await?
            } else {
                self.rows(&rel, heap_tuple, &mut basis).await?
            };
            let mut matching_rows = 0.0;
            let unique = self.db.unique_columns(&rel).await?;
            let mut guessed_distinct = false;
            for (storage, all_rows) in rel.storage.iter().zip(&rows.per_storage) {
                let (share, share_error) = if self.exact_count || !partial {
                    (1.0, 0.0)
                } else if let Some(found) = self.db.share_of_rows(storage, &filter).await? {
                    found
                } else {
                    basis.assume(
                        Confidence::Low,
                        "the rows cannot be read, so the condition is assumed to match all of them",
                    );
                    (1.0, 0.0)
                };
                let count = &(all_rows * share).round();
                matching_rows += count;
                let column_stats: Vec<Option<&ColumnStats>> = keys
                    .iter()
                    .map(|c| stats.get(&(storage.oid, c.stats_from.clone())))
                    .collect();
                let null_share = match column_stats[..] {
                    [Some(s)] if !partial => s.null_frac,
                    _ => null_only,
                };
                let null_rows = (count * null_share).round();
                let key_rows = (count - null_rows).max(0.0);
                // A unique index allows repeated NULLs.
                let no_nulls = column_stats
                    .iter()
                    .all(|s| s.is_some_and(|s| s.null_frac == 0.0));
                let proven = (keys.len() == 1 || no_nulls)
                    && unique.iter().any(|(oid, names)| {
                        *oid == storage.oid
                            && names.iter().all(|n| keys.iter().any(|k| k.name == *n))
                    });
                // Statistics describe plain columns over all rows.
                let sampled_only = (partial || no_stats) && dedup && !proven;
                let found = if sampled_only {
                    self.db
                        .sample_combinations(storage, *count, &keys, &filter)
                        .await?
                        .and_then(|mut sets| sets.pop())
                } else {
                    None
                };
                if !proven && found.is_none() && *count > 0.0 {
                    guessed_distinct |= column_stats.iter().any(Option::is_none);
                }
                let distinct = if proven {
                    Distinct::exactly(key_rows)
                } else if let Some(found) = found {
                    sampled_keys(&found, key_rows)
                } else {
                    let independent = distinct_keys(&column_stats, *count, key_rows);
                    let sample =
                        if dedup && keys.len() > 1 && rel.storage.len() <= SAMPLED_PARTITIONS {
                            self.db
                                .sample_combinations(storage, *count, &keys, NO_FILTER)
                                .await?
                        } else {
                            None
                        };
                    match sample {
                        Some(sample) => dependent_keys(independent, &sample, key_rows),
                        None => independent,
                    }
                };
                let common: Vec<f64> = match column_stats[..] {
                    [Some(s)] if !proven && !partial => {
                        s.common.iter().map(|f| f * count).collect()
                    }
                    _ => Vec::new(),
                };
                let bytes = |keys, spread| {
                    let groups = layout::skewed_groups(key_rows, keys, tuple.avg, &common, spread);
                    btree(groups, null_rows)
                };
                let typical = bytes(distinct.typical, layout::random_groups);
                // The real spread is unknown, so the range covers both.
                let sizes = [distinct.low, distinct.typical, distinct.high].map(|keys| {
                    let even = bytes(keys, layout::even_groups);
                    let random = bytes(keys, layout::random_groups);
                    (even.min(random), even.max(random))
                });
                let least = sizes.iter().map(|s| s.0).min().unwrap_or(typical);
                let most = sizes.iter().map(|s| s.1).max().unwrap_or(typical);
                low += (least as f64 * (1.0 - share_error).max(0.0)) as u64;
                size += typical;
                high += (most as f64 * (1.0 + share_error)) as u64;
            }
            total_rows = matching_rows;
            if dedup && guessed_distinct {
                basis.assume(
                    Confidence::Low,
                    "no statistics on repeated values, so every key is assumed unique; run ANALYZE",
                );
            } else if let Some(confidence) = range_confidence(low, size, high) {
                basis.assume(
                    confidence,
                    if partial {
                        "the matching rows and how often their values repeat come from a sample (see the size range); --exact-count counts them, but reads the whole table"
                    } else {
                        "how often values repeat is not known precisely (see the size range); --exact-count counts it, but reads the whole table"
                    },
                );
            }
        }

        Ok(EstimationOutput {
            object: format!(
                "{}index on {} ({}){}",
                if options.unique { "unique " } else { "" },
                rel.name,
                columns.join(", "),
                if options.include.is_empty() {
                    String::new()
                } else {
                    format!(" include ({})", options.include.join(", "))
                } + &options
                    .condition
                    .as_ref()
                    .map(|c| format!(" where {c}"))
                    .unwrap_or_default()
            ),
            estimated_size_bytes: size,
            confidence: basis.confidence,
            notes: if rel.is_partitioned() {
                format!("Total for {} partitions.", rel.partition_count())
            } else {
                "B-tree with the default fillfactor, as written by CREATE INDEX.".into()
            },
            assumptions: basis.assumptions,
            details: json!({
                "rows": total_rows as u64,
                "partitioned": rel.is_partitioned(),
                "partitions": rel.partition_count(),
                "size_low_bytes": low,
                "size_high_bytes": high,
                "per_key_bytes": tuple.avg.round() as u64,
                "deduplication": dedup,
                "btree_page_size": PAGE,
            }),
        })
    }

    async fn estimate_other_index(
        &self,
        rel: &Relation,
        names: &[String],
        keys: &[&Column],
        options: &IndexOptions,
        filter: &str,
    ) -> Result<EstimationOutput, AppError> {
        let refuse = |text: &str| Err(AppError::Validation(text.into()));
        if options.unique || !options.include.is_empty() {
            return refuse("UNIQUE and INCLUDE are estimated for B-tree indexes only");
        }
        let mut basis = Basis::new();
        let stats = self.db.stats(rel).await?;
        let heap_tuple = self.whole_row_size(rel, &stats).await?;
        let rows = self.rows(rel, heap_tuple, &mut basis).await?;
        let (mut low, mut size, mut high) = (0, 0, 0);

        let name = if options.method == IndexMethod::Brin {
            if options.path_ops {
                return refuse("jsonb_path_ops belongs to GIN indexes");
            }
            if let Some(c) = keys.iter().find(|c| c.ty.btree_dedup.is_none()) {
                return Err(AppError::Validation(format!(
                    "BRIN is estimated for types with an order, not for {}",
                    c.ty.name
                )));
            }
            let sample = self.widths(rel, keys, &stats, &mut basis).await?;
            let sizes: Vec<f64> = (0..keys.len())
                .map(|i| {
                    let known: Vec<u64> = sample.iter().filter_map(|r| r[i]).collect();
                    known.iter().sum::<u64>() as f64 / known.len().max(1) as f64
                })
                .collect();
            for storage in &rel.storage {
                size += other_indexes::brin_bytes(storage.pages as f64, &sizes);
            }
            (low, high) = (size, size);
            "BRIN"
        } else {
            let [key] = keys else {
                return refuse("GIN is estimated for one column");
            };
            let entries = match (key.ty.name.as_str(), options.path_ops) {
                ("jsonb", false) => GinEntries::Json,
                ("jsonb", true) => GinEntries::JsonPaths,
                (_, true) => return refuse("jsonb_path_ops needs a jsonb column"),
                ("tsvector", _) => GinEntries::TextSearch,
                (name, _) if name.ends_with("[]") => GinEntries::Array,
                (name, _) => {
                    return Err(AppError::Validation(format!(
                        "GIN is estimated for jsonb, arrays and tsvector, not for {name}"
                    )))
                }
            };
            for (storage, all_rows) in rel.storage.iter().zip(&rows.per_storage) {
                let sample = self
                    .db
                    .gin_keys(storage, key, entries, filter, self.exact_count)
                    .await?;
                let memory = self.db.gin_build_limit(storage.pages).await?;
                let mut count = sample.rows;
                let mut share_error = 0.0;
                if !self.exact_count {
                    let (share, error) = self
                        .db
                        .share_of_rows(storage, filter)
                        .await?
                        .unwrap_or((1.0, 0.0));
                    (count, share_error) = ((all_rows * share).round(), error);
                    if options.condition.is_none() {
                        share_error = 0.0;
                    }
                }
                let pages = storage.pages as f64;
                let sizes = gin_groups(&sample, count, pages).map(|groups| {
                    let fits = other_indexes::gin_build_memory(&groups) <= memory;
                    let bytes = |fill| other_indexes::gin_bytes(&groups, fill);
                    if fits {
                        [bytes(other_indexes::GIN_FILL_SORTED); 3]
                    } else {
                        [
                            bytes(other_indexes::GIN_FILL_BEST),
                            bytes(other_indexes::GIN_FILL_ROUNDS),
                            bytes(other_indexes::GIN_FILL_SORTED),
                        ]
                    }
                });
                let least = sizes.iter().flatten().min().copied().unwrap_or(0);
                let most = sizes.iter().flatten().max().copied().unwrap_or(0);
                // The fill of the pages varies by a few percent.
                low += (least as f64 * 0.95 * (1.0 - share_error).max(0.0)) as u64;
                size += sizes[1][1];
                high += (most as f64 * 1.05 * (1.0 + share_error)) as u64;
            }
            basis.assume(
                Confidence::Medium,
                "a GIN index that CREATE INDEX writes; later changes, maintenance_work_mem and parallel workers affect its size",
            );
            "GIN"
        };
        if let Some(confidence) = range_confidence(low, size, high) {
            basis.assume(
                confidence,
                "how often keys repeat comes from a sample (see the size range); --exact-count counts them, but reads the whole table",
            );
        }

        Ok(EstimationOutput {
            object: format!(
                "{name} index on {} ({}{}){}",
                rel.name,
                names.join(", "),
                if options.path_ops {
                    " jsonb_path_ops"
                } else {
                    ""
                },
                options
                    .condition
                    .as_ref()
                    .map(|c| format!(" where {c}"))
                    .unwrap_or_default()
            ),
            estimated_size_bytes: size,
            confidence: basis.confidence,
            notes: format!("{name} index with default settings, as written by CREATE INDEX."),
            assumptions: basis.assumptions,
            details: json!({
                "rows": rows.total as u64,
                "partitioned": rel.is_partitioned(),
                "partitions": rel.partition_count(),
                "size_low_bytes": low,
                "size_high_bytes": high,
            }),
        })
    }

    /// A key that is not simply a column.
    async fn key_expression(&self, rel: &Relation, text: &str) -> Result<Column, AppError> {
        let missing =
            |name: &str| AppError::Validation(format!("column '{name}' not found in {}", rel.name));
        let key = index_sql::parse_key(text)
            .map_err(|e| AppError::Validation(format!("cannot read the key '{text}': {e}")))?;
        let (column, sql) = match key {
            Key::Column(name) => return Err(missing(&name)),
            Key::Expression { column, sql } => (column, sql),
        };
        let source = rel
            .columns
            .iter()
            .find(|c| c.name == column)
            .ok_or_else(|| missing(&column))?;
        if sql.starts_with("pg_catalog.date(") && source.ty.name == "timestamp with time zone" {
            return Err(AppError::Validation(format!(
                "date({column}) depends on the time zone, so PostgreSQL cannot index it"
            )));
        }
        let ty = self.db.expression_type(rel, &sql).await?;
        Ok(Column {
            name: text.to_string(),
            // Changing the case hardly changes how often values repeat.
            stats_from: if sql.starts_with("pg_catalog.lower(")
                || sql.starts_with("pg_catalog.upper(")
            {
                source.name.clone()
            } else {
                text.to_string()
            },
            sql,
            typmod: ty.typmod,
            ty,
            is_virtual: source.is_virtual,
        })
    }

    async fn condition(&self, rel: &Relation, text: &str) -> Result<String, AppError> {
        let condition = index_sql::parse_condition(text)
            .map_err(|e| AppError::Validation(format!("cannot read the condition: {e}")))?;
        for name in &condition.columns {
            if !rel.columns.iter().any(|c| c.name == *name) {
                return Err(AppError::Validation(format!(
                    "column '{name}' not found in {}",
                    rel.name
                )));
            }
        }
        self.db.check_condition(rel, &condition.sql).await?;
        Ok(condition.sql)
    }

    pub async fn estimate_view(
        &self,
        name: &str,
        materialized: bool,
    ) -> Result<EstimationOutput, AppError> {
        let rel = self.db.relation(name).await?;
        require_kind(&rel, "vm", "a view")?;
        let is_materialized = rel.kind == 'm';
        if materialized && !is_materialized {
            return Err(AppError::Validation(format!(
                "'{name}' is a regular view, not a materialized view"
            )));
        }
        let (object, notes) = if is_materialized {
            (
                format!("materialized view {name}"),
                "Size reported by PostgreSQL, including indexes and TOAST.",
            )
        } else {
            (
                format!("view {name}"),
                "Regular views store only their definition, not data.",
            )
        };
        Ok(EstimationOutput {
            object,
            estimated_size_bytes: rel.total_bytes,
            confidence: Confidence::Measured,
            notes: notes.into(),
            assumptions: vec![],
            details: json!({}),
        })
    }

    pub async fn estimate_growth(
        &self,
        table: &str,
        timestamp_column: &str,
        lookback_days: u32,
        years: u32,
    ) -> Result<EstimationOutput, AppError> {
        if lookback_days == 0 || years == 0 {
            return Err(AppError::Validation(
                "lookback days and years must be greater than 0".into(),
            ));
        }
        let rel = self.db.relation(table).await?;
        require_kind(&rel, "rp", "a table")?;
        let column = rel.column(timestamp_column).ok_or_else(|| {
            AppError::Validation(format!(
                "column '{timestamp_column}' not found in {}",
                rel.name
            ))
        })?;
        if !(column.ty.name.starts_with("timestamp") || column.ty.name == "date") {
            return Err(AppError::Validation(format!(
                "column '{}' is {}, not a date or timestamp",
                column.name, column.ty.name
            )));
        }

        let mut basis = Basis::new();
        let stats = self.db.stats(&rel).await?;
        let tuple = self.whole_row_size(&rel, &stats).await?;
        let rows = self.rows(&rel, tuple, &mut basis).await?;
        let (window_rows, window_bytes) =
            self.db.growth_window(&rel, column, lookback_days).await?;

        // Charge each new row its share of the whole table: heap, indexes, TOAST.
        let known_rows = rows.total.max(window_rows as f64);
        let bytes_per_row = if known_rows > 0.0 {
            rel.total_bytes as f64 / known_rows
        } else {
            0.0
        };
        let days = f64::from(years) * 365.0;
        let daily_rows = window_rows as f64 / f64::from(lookback_days);
        let daily_bytes = daily_rows * bytes_per_row;
        let growth = (daily_bytes * days).round() as u64;
        let total = rel.total_bytes.saturating_add(growth);
        basis.assume(
            Confidence::Medium,
            format!("the last {lookback_days} days are typical, and no rows are deleted"),
        );
        basis.assume(
            Confidence::Medium,
            format!(
                "'{}' records when a row was inserted; if it also changes on update, growth is overestimated",
                column.name
            ),
        );

        Ok(EstimationOutput {
            object: format!("growth forecast for {} using {}", rel.name, column.name),
            estimated_size_bytes: total,
            confidence: basis.confidence,
            notes: if window_rows == 0 {
                "No rows in the lookback window, so no growth is projected.".into()
            } else {
                format!("Projected total size after {years} year(s).")
            },
            assumptions: basis.assumptions,
            details: json!({
                "current_size_bytes": rel.total_bytes,
                "lookback_days": lookback_days,
                "window_rows": window_rows,
                "window_bytes": window_bytes,
                "bytes_per_row_on_disk": bytes_per_row.round() as u64,
                "daily_rows_avg": daily_rows,
                "daily_bytes_avg": daily_bytes,
                "projection_years": years,
                "projected_rows_next_period": (daily_rows * days).round() as u64,
                "projected_growth_bytes": growth,
                "projected_total_bytes": total,
            }),
        })
    }

    pub async fn estimate_environment(
        &self,
        table: Option<&str>,
    ) -> Result<EstimationOutput, AppError> {
        Ok(EstimationOutput {
            object: match table {
                Some(t) => format!("environment factors for {t}"),
                None => "environment factors".into(),
            },
            estimated_size_bytes: 0,
            confidence: Confidence::Measured,
            notes: "Settings that affect observed sizes.".into(),
            assumptions: vec![],
            details: self.db.environment(table).await?,
        })
    }

    /// Average row size over all columns, for tables without a row count.
    async fn whole_row_size(
        &self,
        rel: &Relation,
        stats: &StatsMap,
    ) -> Result<TupleSize, AppError> {
        if self.exact_count || rel.storage.iter().all(|s| s.rows.is_some()) {
            return Ok(tuple_size(std::iter::empty())); // not needed
        }
        let columns: Vec<&Column> = rel.columns.iter().collect();
        let attrs: Vec<Attr> = columns.iter().map(|c| c.ty.attr).collect();
        let sample = self.widths(rel, &columns, stats, &mut Basis::new()).await?;
        Ok(tuple_size(
            sample.iter().map(|w| layout::stored_row(&attrs, w).heap),
        ))
    }

    /// Rows that meet a condition, counted.
    async fn exact_rows(&self, rel: &Relation, filter: &str) -> Result<RowCounts, AppError> {
        let counts = self.db.exact_counts(rel, filter).await?;
        let per_storage: Vec<f64> = rel
            .storage
            .iter()
            .map(|s| counts.get(&s.oid).copied().unwrap_or(0.0))
            .collect();
        let total = per_storage.iter().sum();
        Ok(RowCounts { per_storage, total })
    }

    async fn rows(
        &self,
        rel: &Relation,
        tuple: TupleSize,
        basis: &mut Basis,
    ) -> Result<RowCounts, AppError> {
        if self.exact_count {
            let rows = self.exact_rows(rel, NO_FILTER).await?;
            if rows.total == 0.0 {
                basis.assume(Confidence::High, "the table is empty");
            }
            return Ok(rows);
        }
        let mut per_storage = Vec::with_capacity(rel.storage.len());
        let mut never_analyzed = 0;
        for s in &rel.storage {
            per_storage.push(if let Some(rows) = s.rows {
                rows
            } else {
                never_analyzed += 1;
                (s.pages as f64 * layout::heap_rows_per_page(tuple, s.fillfactor)).round()
            });
        }
        if never_analyzed > 0 {
            basis.assume(
                Confidence::Low,
                format!(
                    "{never_analyzed} table(s) or partition(s) were never analyzed, so the row count is derived from their size; run ANALYZE or use --exact-count"
                ),
            );
        }
        let total: f64 = per_storage.iter().sum();
        if total == 0.0 {
            basis.assume(Confidence::High, "the table is empty");
        }
        Ok(RowCounts { per_storage, total })
    }

    /// Stored widths per row: sampled, else from statistics, else from types.
    async fn widths(
        &self,
        rel: &Relation,
        columns: &[&Column],
        stats: &StatsMap,
        basis: &mut Basis,
    ) -> Result<WidthSample, AppError> {
        self.filtered_widths(rel, columns, stats, NO_FILTER, basis)
            .await
    }

    async fn filtered_widths(
        &self,
        rel: &Relation,
        columns: &[&Column],
        stats: &StatsMap,
        filter: &str,
        basis: &mut Basis,
    ) -> Result<WidthSample, AppError> {
        let thorough = self.exact_count || filter != NO_FILTER;
        if let Some(sample) = self
            .db
            .sample_widths(rel, columns, thorough, filter)
            .await?
        {
            return Ok(sample);
        }
        let largest = rel.storage.iter().max_by_key(|s| s.pages);
        let mut from_types = Vec::new();
        let mut known = Vec::new();
        for c in columns {
            let s = largest.and_then(|s: &Storage| stats.get(&(s.oid, c.name.clone())));
            known.push(match s {
                _ if c.is_virtual => (0, 1.0),
                // Statistics give the full width of a `name`, not its length.
                Some(s) if c.ty.attr.len != -2 => (s.avg_width.max(1) as u64, s.null_frac),
                _ => {
                    if c.ty.attr.len < 0 {
                        from_types.push(c.name.as_str());
                    }
                    (stored_width(&c.ty, c.typmod).typical, 0.0)
                }
            });
        }
        if largest.is_some_and(|s| s.pages > 0) {
            if from_types.is_empty() {
                basis.assume(
                    Confidence::Medium,
                    "rows could not be sampled, so average widths come from planner statistics",
                );
            } else {
                basis.assume(
                    Confidence::Low,
                    format!(
                        "widths of {} are guessed from their types, because neither rows nor statistics are readable",
                        from_types.join(", ")
                    ),
                );
            }
        }
        // Spread the NULLs of each column independently over synthetic rows.
        Ok((0..1000u64)
            .map(|row| {
                known
                    .iter()
                    .enumerate()
                    .map(|(i, (width, null_frac))| {
                        let point = (row * 617 + i as u64 * 389) % 1000;
                        (point as f64 / 1000.0 >= *null_frac).then_some(*width)
                    })
                    .collect()
            })
            .collect())
    }
}

fn require_kind(rel: &Relation, kinds: &str, wanted: &str) -> Result<(), AppError> {
    if kinds.contains(rel.kind) {
        return Ok(());
    }
    let actual = match rel.kind {
        'v' => "a view",
        'm' => "a materialized view",
        'r' | 'p' => "a table",
        'i' | 'I' => "an index",
        'S' => "a sequence",
        'f' => "a foreign table",
        _ => "another kind of object",
    };
    Err(AppError::Validation(format!(
        "'{}' is {actual}, not {wanted}",
        rel.name
    )))
}

/// Different values of one column. ANALYZE derives the number from pairs of equal
/// values in its sample: few pairs mean a rough guess, and when some values are far
/// more common than others, rare values go unnoticed.
fn distinct_values(stats: &ColumnStats, count: f64) -> Distinct {
    let filled = count * (1.0 - stats.null_frac);
    let n = if stats.n_distinct < 0.0 {
        -stats.n_distinct * count
    } else {
        stats.n_distinct
    }
    .clamp(1.0, filled.max(1.0));
    if stats.sampled_rows >= count || stats.common.len() as f64 >= n {
        return Distinct::exactly(n); // every row was read, or every value is listed
    }
    let sampled = stats.sampled_rows * (1.0 - stats.null_frac);
    let pairs = sampled * sampled / (2.0 * n);
    let error = 2.0 / pairs.sqrt();
    // By chance, a sample can hold far fewer pairs than expected, or even none.
    let most_pairs = pairs + 2.0 * (pairs + 1.0).sqrt() + 2.0;
    // With fewer rows in the sample than values, most values were seen once at most. A
    // few pairs then fit both evenly repeated values and a mix of repeated and unique ones.
    let high = if !stats.common.is_empty() || n > sampled {
        // Values not in the sample hold about as many rows as those seen once,
        // and at most `n` values were seen once.
        n + filled * (n / sampled).min(1.0)
    } else if error < 1.0 {
        n / (1.0 - error)
    } else {
        filled
    };
    // A random row is more likely to hold a common value. If rows are spread at random
    // with `rate` rows per value, ANALYZE therefore sees `rate + 1` rows per value.
    let rate = filled / n - 1.0;
    let corrected = if rate > 1e-6 {
        filled * -(-rate).exp_m1() / rate
    } else {
        filled
    };
    let unread = 1.0 - stats.sampled_rows / count;
    let typical = n + (corrected - n).max(0.0) * unread;
    Distinct {
        low: (n * pairs / most_pairs).max(1.0),
        typical,
        high: high.min(filled).max(typical),
    }
}

/// Different keys over all columns: at least as many as the most varied column has,
/// at most every combination, which is also the best guess.
fn distinct_keys(stats: &[Option<&ColumnStats>], count: f64, key_rows: f64) -> Distinct {
    let mut keys = Distinct::exactly(1.0);
    for s in stats {
        let d = match s {
            Some(s) => distinct_values(s, count),
            None => Distinct::exactly(count),
        };
        // In a key of several columns, NULL is one more value.
        let null = match s {
            Some(s) if stats.len() > 1 && s.null_frac > 0.0 => 1.0,
            _ => 0.0,
        };
        keys.low = keys.low.max(d.low + null);
        keys.typical *= d.typical + null;
        keys.high *= d.high + null;
    }
    Distinct {
        low: keys.low.min(key_rows),
        typical: keys.typical.min(key_rows),
        high: keys.high.min(key_rows),
    }
}

/// The estimator ANALYZE uses, by Haas and Stokes.
fn haas_stokes(s: &SampledValues, rows: f64) -> f64 {
    let n = s.rows * s.distinct / (s.rows - s.once + s.once * s.rows / rows.max(s.rows));
    n.clamp(s.distinct, rows.max(s.distinct))
}

/// Keys in a sample seen at least this often are common: their share is known well.
const COMMON_IN_SAMPLE: f64 = 10.0;

/// Project the keys of a GIN sample to `rows` rows: few, likely and many rare keys.
fn gin_groups(sample: &GinSample, rows: f64, table_pages: f64) -> [Vec<GinKeys>; 3] {
    let scale = if sample.rows > 0.0 {
        rows / sample.rows
    } else {
        0.0
    };
    if scale <= 1.0 {
        return [(); 3].map(|_| sample.groups.clone()); // every row was read
    }
    let (common, rare): (Vec<GinKeys>, Vec<GinKeys>) = sample
        .groups
        .iter()
        .partition(|g| g.rows >= COMMON_IN_SAMPLE);
    // Keys of one size often come from the same field, so they repeat in a similar way.
    let mut kinds: BTreeMap<u64, Vec<GinKeys>> = BTreeMap::new();
    for g in rare {
        kinds
            .entry((g.size / 8.0).ceil() as u64)
            .or_default()
            .push(g);
    }
    let mut result = [-2.0, 0.0, 2.0].map(|deviations: f64| {
        common
            .iter()
            .map(|g| {
                let found = (g.rows + deviations * g.rows.sqrt()) * scale;
                GinKeys::scattered(found.min(rows), g.keys, g.size, g.span)
            })
            .collect::<Vec<_>>()
    });
    for kind in kinds.values() {
        let seen = SampledValues {
            rows: kind.iter().map(|g| g.rows * g.keys).sum(),
            distinct: kind.iter().map(|g| g.keys).sum(),
            once: kind.iter().filter(|g| g.rows == 1.0).map(|g| g.keys).sum(),
        };
        let entries = seen.rows * scale;
        let bytes: f64 = kind.iter().map(|g| g.size * g.rows * g.keys).sum();
        let distinct = sampled_keys(&seen, entries);
        for (groups, keys) in result
            .iter_mut()
            .zip([distinct.low, distinct.typical, distinct.high])
        {
            groups.push(GinKeys::scattered(
                entries / keys,
                keys,
                bytes / seen.rows,
                table_pages,
            ));
        }
    }
    result
}

/// Different keys when only a sample is available, as for a partial index.
fn sampled_keys(sample: &SampledValues, key_rows: f64) -> Distinct {
    let n = haas_stokes(sample, key_rows);
    let stats = ColumnStats {
        avg_width: 0,
        null_frac: 0.0,
        n_distinct: n,
        // Whether some values are far more common is unknown, so allow for it.
        common: vec![0.0],
        sampled_rows: sample.rows,
    };
    distinct_values(&stats, key_rows)
}

/// Correct the number of keys for columns that depend on each other. `sample` holds
/// each column and then all of them; since every estimate from it has the same bias,
/// their ratio is more reliable than the numbers themselves.
fn dependent_keys(keys: Distinct, sample: &[SampledValues], key_rows: f64) -> Distinct {
    let Some((all, each)) = sample.split_last() else {
        return keys;
    };
    let together = haas_stokes(all, key_rows);
    let product: f64 = each.iter().map(|s| haas_stokes(s, key_rows)).product();
    let ratio = (together / product.min(key_rows).max(1.0)).min(1.0);
    // Skew and chance also lower the ratio somewhat, so only trust it fully when it is
    // below a tenth.
    let trust = (-ratio.log10()).clamp(0.0, 1.0);
    let typical = (keys.typical * ratio.powf(trust)).max(keys.low);
    // Keys missing from the sample hold about as many rows as those found once.
    let unseen = (all.once / all.rows + 2.0 / all.rows.sqrt()).min(1.0);
    Distinct {
        low: keys.low,
        typical,
        high: (typical + key_rows * unseen).min(keys.high).max(typical),
    }
}

/// Confidence for an uncertain size, or `None` when the range is within 5%.
fn range_confidence(low: u64, size: u64, high: u64) -> Option<Confidence> {
    let (low, size, high) = (low.max(1) as f64, size.max(1) as f64, high as f64);
    let error = (high / size).max(size / low) - 1.0;
    match error {
        e if e <= 0.05 => None,
        e if e <= 0.5 => Some(Confidence::Medium),
        _ => Some(Confidence::Low),
    }
}

fn index_bytes(rel: &Relation) -> u64 {
    rel.storage.iter().map(|s| s.index_bytes).sum()
}

fn tuple_size(sizes: impl Iterator<Item = u64>) -> TupleSize {
    let sizes: Vec<u64> = sizes.collect();
    TupleSize::of(&sizes).unwrap_or(TupleSize {
        avg: 24.0,
        uniform: true,
    })
}

fn heap_bytes(rel: &Relation, rows: &RowCounts, tuple: TupleSize) -> u64 {
    rel.storage
        .iter()
        .zip(&rows.per_storage)
        .map(|(s, r)| layout::heap_pages(*r, tuple, s.fillfactor) * PAGE)
        .sum()
}

fn per_row(bytes: u64, rows: f64) -> f64 {
    if rows > 0.0 {
        (bytes as f64 / rows * 10.0).round() / 10.0
    } else {
        0.0
    }
}

/// Numbers inside the parentheses of a type such as `numeric(12,2)`.
fn type_arguments(declared: &str) -> Vec<i32> {
    declared
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(args, _)| {
            args.split(',')
                .filter_map(|a| a.trim().parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn new_value_width(
    ty: &TypeInfo,
    declared: &str,
    avg_length: Option<u32>,
    char_bytes: u32,
    basis: &mut Basis,
) -> Result<Width, AppError> {
    if ty.attr.len > 0 {
        return Ok(Width::exact(ty.attr.len as u64));
    }
    let args = type_arguments(declared);
    let typmod = match (ty.name.as_str(), &args[..]) {
        ("character varying" | "character", [n, ..]) => n + 4,
        ("character", []) if ty.typmod == -1 => 5, // char means char(1)
        ("bit" | "bit varying", [n, ..]) => *n,
        ("bit", []) if ty.typmod == -1 => 1, // bit means bit(1)
        ("numeric", [p]) => (p << 16) + 4,
        ("numeric", [p, s, ..]) => ((p << 16) | (s & 0x7ff)) + 4,
        _ => ty.typmod,
    };
    if let Some(length) = avg_length {
        // The length is in bytes, the limit of the type in characters.
        let limit = i64::from(typmod - 4) * i64::from(char_bytes);
        if ty.name == "character varying" && typmod > 4 && i64::from(length) > limit {
            return Err(AppError::Validation(format!(
                "--avg-length {length} is longer than {declared} allows"
            )));
        }
        if !matches!(ty.name.as_str(), "character" | "bit") {
            return Ok(Width::exact(layout::varlena_size(u64::from(length))));
        }
    }
    let width = stored_width(ty, typmod);
    if width.confidence != Confidence::High {
        basis.assume(
            width.confidence,
            format!(
                "average value of {declared} takes {} bytes (range shown for {} to {}, one byte per character); set --avg-length for a precise estimate",
                width.typical, width.low, width.high
            ),
        );
    }
    Ok(width)
}

/// Stored size of a value judged only by its type.
fn stored_width(ty: &TypeInfo, typmod: i32) -> Width {
    if ty.attr.len > 0 {
        return Width::exact(ty.attr.len as u64);
    }
    let limit = (typmod > 4).then(|| (typmod - 4) as u64);
    let guess = |low: u64, typical: u64, high: u64, confidence| Width {
        low,
        typical,
        high,
        confidence,
    };
    match (ty.name.as_str(), limit) {
        ("character", Some(n)) => Width::exact(layout::varlena_size(n)),
        // Bits are packed after a four-byte length.
        ("bit", _) if typmod > 0 => Width::exact(layout::varlena_size(bit_bytes(typmod))),
        ("bit varying", _) if typmod > 0 => guess(
            layout::varlena_size(4),
            layout::varlena_size(bit_bytes(typmod.div_euclid(2).max(1))),
            layout::varlena_size(bit_bytes(typmod)),
            Confidence::Medium,
        ),
        // The range type, two bounds and a flag byte; open or empty ranges are smaller.
        ("int4range" | "daterange", _) => guess(6, 14, 14, Confidence::Medium),
        ("int8range" | "tsrange" | "tstzrange", _) => guess(6, 22, 22, Confidence::Medium),
        ("character varying", Some(n)) => guess(
            layout::varlena_size(1),
            layout::varlena_size(n.div_ceil(2)),
            layout::varlena_size(n),
            Confidence::Low,
        ),
        ("numeric", Some(packed)) => {
            let full = numeric_size(packed);
            guess(3, full, full, Confidence::Medium)
        }
        ("numeric", None) => guess(3, 9, 19, Confidence::Medium),
        ("name", _) => guess(2, 17, 64, Confidence::Low),
        ("inet" | "cidr", _) => guess(7, 7, 19, Confidence::Medium),
        _ => guess(
            layout::varlena_size(10),
            layout::varlena_size(100),
            layout::varlena_size(1000),
            Confidence::Low,
        ),
    }
}

/// Payload of a bit string.
fn bit_bytes(bits: i32) -> u64 {
    4 + (bits.max(0) as u64).div_ceil(8)
}

/// Stored size of a full `numeric(p,s)`: a header and two bytes for each group of
/// four digits on either side of the point. The scale is signed, 11 bits wide.
fn numeric_size(packed: u64) -> u64 {
    let precision = ((packed >> 16) & 0xffff) as i64;
    let raw = (packed & 0x7ff) as i64;
    let scale = (raw ^ 1024) - 1024;
    let before = (precision - scale).max(0) as u64;
    let after = scale.max(0) as u64;
    // Groups that are always zero are not stored.
    let zero_groups = (scale - precision).max(0) as u64 / 4 + (-scale).max(0) as u64 / 4;
    let groups = before.div_ceil(4) + after.div_ceil(4) - zero_groups;
    3 + 2 * groups.min((precision as u64).div_ceil(4) + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ty(name: &str, len: i16, align: u64) -> TypeInfo {
        TypeInfo {
            name: name.into(),
            attr: Attr { len, align },
            key_attr: Attr { len, align },
            typmod: -1,
            btree_dedup: Some(true),
        }
    }

    #[test]
    fn a_sample_without_repeats_may_be_bad_luck() {
        // 20 million rows with 2 million values: 3000 rows hold two pairs on average, but
        // sometimes none.
        let sample = SampledValues {
            rows: 3000.0,
            distinct: 3000.0,
            once: 3000.0,
        };
        assert!(sampled_keys(&sample, 20_000_000.0).low < 2_000_000.0);
    }

    #[test]
    fn a_mix_of_repeated_and_unique_values_stays_in_range() {
        // Measured on 20 million rows with 18.7 million different values.
        let stats = ColumnStats {
            avg_width: 25,
            null_frac: 0.0,
            n_distinct: -0.6,
            common: Vec::new(),
            sampled_rows: 30_000.0,
        };
        let distinct = distinct_values(&stats, 20_000_000.0);
        assert!(distinct.low < 18_678_813.0 && 18_678_813.0 < distinct.high);
    }

    #[test]
    fn avg_length_makes_varchar_exact() {
        let mut basis = Basis::new();
        let varchar = ty("character varying", -1, 4);
        let w = new_value_width(&varchar, "varchar(255)", Some(40), 4, &mut basis).unwrap();
        assert_eq!(w, Width::exact(41));
        assert!(basis.assumptions.is_empty());
        assert!(new_value_width(&varchar, "varchar(10)", Some(41), 4, &mut basis).is_err());
    }

    #[test]
    fn unknown_length_gives_a_range_and_low_confidence() {
        let mut basis = Basis::new();
        let varchar = ty("character varying", -1, 4);
        let w = new_value_width(&varchar, "varchar(100)", None, 4, &mut basis).unwrap();
        assert_eq!((w.low, w.typical, w.high), (2, 51, 101));
        assert_eq!(basis.confidence, Confidence::Low);
        assert_eq!(basis.assumptions.len(), 1);
    }

    #[test]
    fn numeric_width_follows_precision() {
        let mut basis = Basis::new();
        let w = new_value_width(&ty("numeric", -1, 4), "numeric(12,2)", None, 4, &mut basis);
        assert_eq!(w.unwrap().high, 11);
    }

    #[test]
    fn char_without_length_is_one_character() {
        let mut basis = Basis::new();
        let w = new_value_width(&ty("character", -1, 4), "char", None, 4, &mut basis);
        assert_eq!(w.unwrap(), Width::exact(2));
    }

    #[test]
    fn bits_and_ranges_have_a_known_size() {
        let mut basis = Basis::new();
        let mut width = |name: &str, declared: &str| {
            new_value_width(&ty(name, -1, 4), declared, None, 4, &mut basis).unwrap()
        };
        assert_eq!(width("bit", "bit(16)"), Width::exact(7));
        assert_eq!(width("bit", "bit"), Width::exact(6));
        assert_eq!(width("bit varying", "bit varying(40)").high, 10);
        assert_eq!(width("int4range", "int4range").typical, 14);
        assert_eq!(width("tstzrange", "tstzrange").typical, 22);
    }

    #[test]
    fn varchar_limits_count_characters_not_bytes() {
        let mut basis = Basis::new();
        let varchar = ty("character varying", -1, 4);
        let mut width = |length, char_bytes| {
            new_value_width(
                &varchar,
                "varchar(20)",
                Some(length),
                char_bytes,
                &mut basis,
            )
        };
        assert_eq!(width(45, 4).unwrap(), Width::exact(46));
        assert!(width(81, 4).is_err());
        assert!(width(45, 1).is_err());
    }

    #[test]
    fn numeric_size_follows_precision_and_scale() {
        let packed = |p: i64, s: i64| ((p << 16) | (s & 0x7ff)) as u64;
        assert_eq!(numeric_size(packed(12, 2)), 11);
        assert_eq!(numeric_size(packed(5, 0)), 7);
        assert_eq!(numeric_size(packed(5, -2)), 7);
        assert_eq!(numeric_size(packed(2, 6)), 5);
        assert_eq!(numeric_size(packed(38, 10)), 23);
    }

    fn stats(n_distinct: f64, common: Vec<f64>) -> ColumnStats {
        ColumnStats {
            avg_width: 4,
            null_frac: 0.0,
            n_distinct,
            common,
            sampled_rows: 30_000.0,
        }
    }

    #[test]
    fn distinct_values_are_certain_only_when_all_were_seen() {
        let few = distinct_values(&stats(2.0, vec![0.6, 0.4]), 1e8);
        assert_eq!(few, Distinct::exactly(2.0));
        let small_table = distinct_values(&stats(-1.0, vec![]), 30_000.0);
        assert_eq!(small_table, Distinct::exactly(30_000.0));
    }

    #[test]
    fn skew_and_sparse_samples_widen_the_range() {
        // Some values stand out, so any number of rare ones may be missing.
        let skewed = distinct_values(&stats(45_000.0, vec![0.04]), 2e6);
        assert_eq!(skewed.high, 2e6);
        // Each of these was seen about 30 times; few can be missing.
        let known = distinct_values(&stats(1000.0, vec![0.002]), 1e6);
        assert!(known.high < 40_000.0);
        // Hardly any pairs in the sample: unique, or not quite.
        let sparse = distinct_values(&stats(-1.0, vec![]), 2e8);
        assert!(sparse.low < 1e8 && sparse.high == 2e8);
    }

    #[test]
    fn values_spread_at_random_are_corrected_for_sampling_bias() {
        // 2 million rows over 400,000 random values: 397,227 occur. PostgreSQL 18
        // reported n_distinct = -0.168901.
        let d = distinct_values(&stats(-0.168901, vec![]), 2e6);
        assert!((d.typical / 397_227.0 - 1.0).abs() < 0.03, "{}", d.typical);
        assert!(d.low <= d.typical && d.typical <= d.high);
    }

    #[test]
    fn columns_combine_between_the_most_varied_and_the_product() {
        let (a, b) = (stats(2.0, vec![0.5, 0.5]), stats(3.0, vec![0.4, 0.3, 0.3]));
        let keys = distinct_keys(&[Some(&a), Some(&b)], 1000.0, 1000.0);
        assert_eq!((keys.low, keys.typical, keys.high), (3.0, 6.0, 6.0));
    }

    #[test]
    fn columns_that_depend_on_each_other_have_fewer_combinations() {
        let sampled = |distinct, once| SampledValues {
            rows: 3000.0,
            distinct,
            once,
        };
        let independent = Distinct {
            low: 500.0,
            typical: 25_000.0,
            high: 25_000.0,
        };
        // 500 cities in 50 countries: every city belongs to one country.
        let sample = [sampled(500.0, 5.0), sampled(50.0, 0.0), sampled(500.0, 5.0)];
        let keys = dependent_keys(independent, &sample, 200_000.0);
        assert!(keys.typical < 520.0, "{}", keys.typical);
        // Two columns without any relation keep the product.
        let sample = [sampled(20.0, 0.0), sampled(10.0, 0.0), sampled(200.0, 0.0)];
        assert_eq!(
            dependent_keys(independent, &sample, 200_000.0).typical,
            25_000.0
        );
    }

    #[test]
    fn confidence_follows_the_range() {
        assert_eq!(range_confidence(97, 100, 103), None);
        assert_eq!(range_confidence(100, 100, 140), Some(Confidence::Medium));
        assert_eq!(range_confidence(100, 100, 280), Some(Confidence::Low));
        assert_eq!(range_confidence(60, 100, 100), Some(Confidence::Low));
    }
}
