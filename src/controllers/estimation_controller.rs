//! Controller: validates inputs, coordinates DB and estimation services.

use crate::models::estimation::{EstimationOutput, NewColumnAssumption};
use crate::services::{database_service::DatabaseService, estimation_service::EstimationService};
use crate::utils::error::AppError;
use serde_json::json;

pub struct EstimationController {
    db: DatabaseService,
    est: EstimationService,
}

impl EstimationController {
    pub fn new(db: DatabaseService, est: EstimationService) -> Self {
        Self { db, est }
    }

    /// Get reference to the database service for validation purposes
    pub fn db_service(&self) -> &DatabaseService {
        &self.db
    }

    /// Get reference to the estimation service for validation purposes
    pub fn estimation_service(&self) -> &EstimationService {
        &self.est
    }

    pub async fn estimate_table_size(
        &mut self,
        table_name: &str,
    ) -> Result<EstimationOutput, AppError> {
        self.validate_identifier(table_name)?;
        let cols = self.db.get_columns(table_name).await?;
        let is_part = self.db.is_partitioned(table_name).await?;
        let pc = self.db.partition_count(table_name).await?;
        let rows = self.db.get_row_count_estimate(table_name).await?;
        let size = self.db.total_relation_size(table_name).await?;
        let table =
            crate::models::table::Table::new(table_name.to_string(), cols, rows, is_part, pc);

        Ok(EstimationOutput {
            object: format!("table {}", table.name),
            estimated_size_bytes: size as u64,
            notes: if table.is_partitioned {
                format!(
                    "Partitioned table with {} partitions (row_count estimate from reltuples)",
                    table.partition_count
                )
            } else {
                "Non-partitioned table".to_string()
            },
            details: json!({ "row_count_estimate": table.row_count, "partitioned": table.is_partitioned, "partitions": table.partition_count }),
        })
    }

    pub async fn estimate_add_column(
        &mut self,
        table_name: &str,
        column_type: &str,
        nullable: bool,
        assumption: NewColumnAssumption,
        avg_len: Option<u32>,
    ) -> Result<EstimationOutput, AppError> {
        self.validate_identifier(table_name)?;
        self.validate_type(column_type)?;

        let cols = self.db.get_columns(table_name).await?;
        let is_part = self.db.is_partitioned(table_name).await?;
        let pc = self.db.partition_count(table_name).await?;
        let rows = self.db.get_row_count_estimate(table_name).await?;
        let table =
            crate::models::table::Table::new(table_name.to_string(), cols, rows, is_part, pc);

        let (immediate, eventual) =
            self.est
                .estimate_add_column_total(&table, column_type, nullable, assumption, avg_len);
        let note = match assumption {
            NewColumnAssumption::Nulls => "Metadata-only DDL on supported versions; no immediate disk growth. Eventual growth when rows updated/inserted.".to_string(),
            NewColumnAssumption::Filled => "Assuming existing rows receive non-NULL values, full disk growth accounted immediately.".to_string(),
        };

        Ok(EstimationOutput {
            object: format!("table {} add column {}", table.name, column_type),
            estimated_size_bytes: eventual,
            notes: note,
            details: json!({
                "rows": table.row_count, "partitioned": table.is_partitioned, "partitions": table.partition_count,
                "per_row_bytes": self.est.estimate_add_column_per_row(&table, column_type, nullable, avg_len),
                "immediate_increase_bytes": immediate, "eventual_increase_bytes": eventual,
                "nullable": nullable, "assumption": format!("{assumption:?}"), "avg_length_hint": avg_len
            }),
        })
    }

    pub async fn estimate_create_index(
        &mut self,
        table_name: &str,
        columns: &[String],
    ) -> Result<EstimationOutput, AppError> {
        self.validate_identifier(table_name)?;
        if columns.is_empty() {
            return Err(AppError::Validation(
                "At least one column required for index".into(),
            ));
        }
        let cols = self.db.get_columns(table_name).await?;
        let is_part = self.db.is_partitioned(table_name).await?;
        let pc = self.db.partition_count(table_name).await?;
        let rows = self.db.get_row_count_estimate(table_name).await?;
        let table =
            crate::models::table::Table::new(table_name.to_string(), cols, rows, is_part, pc);

        let mut per_key = 0u64;
        for c in columns {
            let col = table
                .get_column(c)
                .ok_or_else(|| AppError::Validation(format!("Column '{}' not found", c)))?;
            per_key += self.est.estimate_type_width(
                &table,
                &col.data_type,
                col.char_max_len.map(|v| v as u32),
            );
        }

        let total_rows = table.row_count.max(0) as u64;
        let (idx_size, note) = if table.is_partitioned && table.partition_count > 0 {
            // Using manual ceiling division for compatibility and explicitness
            #[allow(clippy::manual_div_ceil)]
            let per_part_rows =
                (total_rows + table.partition_count as u64 - 1) / table.partition_count as u64;
            let per_part_size = self.est.estimate_btree_index(per_key, per_part_rows);
            let total = per_part_size.saturating_mul(table.partition_count as u64);
            (
                total,
                format!(
                    "Partitioned: {} partitions, per-part rows ~{}",
                    table.partition_count, per_part_rows
                ),
            )
        } else {
            (
                self.est.estimate_btree_index(per_key, total_rows),
                "Non-partitioned".to_string(),
            )
        };

        Ok(EstimationOutput {
            object: format!("index on {} ({})", table.name, columns.join(", ")),
            estimated_size_bytes: idx_size,
            notes: note,
            details: serde_json::json!({ "rows": total_rows, "partitioned": table.is_partitioned, "partitions": table.partition_count, "per_key_bytes": per_key, "btree_page_size": 8192 }),
        })
    }

    pub async fn estimate_view(
        &mut self,
        view_name: &str,
        materialized: bool,
    ) -> Result<EstimationOutput, AppError> {
        self.validate_identifier(view_name)?;
        if materialized {
            let size = self.db.total_relation_size(view_name).await.unwrap_or(0) as u64;
            return Ok(EstimationOutput {
                object: format!("materialized view {}", view_name),
                estimated_size_bytes: size,
                notes: "Reported size if exists; otherwise 0".to_string(),
                details: serde_json::json!({}),
            });
        }
        Ok(EstimationOutput {
            object: format!("view {}", view_name),
            estimated_size_bytes: 0,
            notes: "Regular views store metadata only; data is not stored.".to_string(),
            details: serde_json::json!({}),
        })
    }

    pub async fn estimate_growth(
        &mut self,
        table_name: &str,
        timestamp_column: &str,
        lookback_days: u32,
        years: u32,
    ) -> Result<EstimationOutput, AppError> {
        self.validate_identifier(table_name)?;
        self.validate_identifier(timestamp_column)?;
        if lookback_days == 0 {
            return Err(AppError::Validation(
                "lookback days must be greater than 0".to_string(),
            ));
        }
        if years == 0 {
            return Err(AppError::Validation(
                "years must be greater than 0".to_string(),
            ));
        }

        let current_size = self.db.total_relation_size(table_name).await? as u64;
        let (window_rows, window_bytes) = self
            .db
            .growth_window_stats(table_name, timestamp_column, lookback_days)
            .await?;

        let days = years as u64 * 365;
        let daily_rows = if lookback_days > 0 {
            (window_rows.max(0) as f64) / lookback_days as f64
        } else {
            0.0
        };
        let daily_bytes = if lookback_days > 0 {
            (window_bytes.max(0) as f64) / lookback_days as f64
        } else {
            0.0
        };

        let projected_rows = (daily_rows * days as f64).round() as u64;
        let projected_growth = (daily_bytes * days as f64).round() as u64;
        let projected_total = current_size.saturating_add(projected_growth);

        let notes = if window_rows <= 0 {
            "No rows found in lookback window; projection is zero growth.".to_string()
        } else {
            "Projection based on recent growth window using timestamp filter.".to_string()
        };

        Ok(EstimationOutput {
            object: format!(
                "growth forecast for {} using {}",
                table_name, timestamp_column
            ),
            estimated_size_bytes: projected_total,
            notes,
            details: serde_json::json!({
                "current_size_bytes": current_size,
                "lookback_days": lookback_days,
                "window_rows": window_rows.max(0),
                "window_bytes": window_bytes.max(0),
                "daily_rows_avg": daily_rows,
                "daily_bytes_avg": daily_bytes,
                "projection_years": years,
                "projected_rows_next_period": projected_rows,
                "projected_growth_bytes": projected_growth,
                "projected_total_bytes": projected_total
            }),
        })
    }

    pub async fn estimate_environment(
        &mut self,
        table_name: Option<&str>,
    ) -> Result<EstimationOutput, AppError> {
        if let Some(table) = table_name {
            self.validate_identifier(table)?;
        }

        let details = self.db.environment_factors(table_name).await?;
        Ok(EstimationOutput {
            object: match table_name {
                Some(table) => format!("environment factors for {}", table),
                None => "environment factors".to_string(),
            },
            estimated_size_bytes: 0,
            notes: "Inspection output: filesystem and PostgreSQL settings that may affect observed sizes and prediction behavior.".to_string(),
            details,
        })
    }

    fn validate_identifier(&self, ident: &str) -> Result<(), AppError> {
        if ident.trim().is_empty() {
            return Err(AppError::Validation("Name cannot be empty".into()));
        }
        if ident.contains(';') || ident.contains("--") || ident.contains("/*") {
            return Err(AppError::Validation("Invalid characters".into()));
        }
        Ok(())
    }
    fn validate_type(&self, t: &str) -> Result<(), AppError> {
        if t.trim().is_empty() {
            return Err(AppError::Validation("Type cannot be empty".into()));
        }
        Ok(())
    }
}
