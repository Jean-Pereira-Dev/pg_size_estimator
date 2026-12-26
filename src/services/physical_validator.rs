//! Compares estimates with real objects.
//!
//! Everything happens in temporary tables inside one transaction that is always
//! rolled back, so nothing is left in the database.

use crate::controllers::estimation_controller::EstimationController;
use crate::models::estimation::NewColumnAssumption;
use crate::services::layout::PAGE;
use crate::utils::error::AppError;
use serde::{Deserialize, Serialize};

const REQUIRED_ACCURACY: f64 = 90.0;
const ROWS: u32 = 20_000;

#[derive(Debug, Clone, Copy)]
pub struct ValidationScope {
    pub table_sizes: bool,
    pub column_types: bool,
    pub indexes: bool,
}

impl ValidationScope {
    pub const ALL: Self = Self {
        table_sizes: true,
        column_types: true,
        indexes: true,
    };
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationResult {
    pub test_name: String,
    pub estimated_size: u64,
    pub actual_size: u64,
    pub accuracy_percentage: f64,
    pub error_percentage: f64,
    pub passed: bool,
    pub notes: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ValidationSummary {
    pub total_tests: usize,
    pub passed_tests: usize,
    pub average_accuracy: f64,
    pub results: Vec<ValidationResult>,
}

impl ValidationSummary {
    pub fn all_passed(&self) -> bool {
        self.passed_tests == self.total_tests
    }
}

pub struct PhysicalValidator {
    controller: EstimationController,
}

impl PhysicalValidator {
    pub fn new(controller: EstimationController) -> Self {
        Self { controller }
    }

    pub async fn run(&self, scope: ValidationScope) -> Result<ValidationSummary, AppError> {
        self.sql("begin read write").await?;
        let outcome = self.measure(scope).await;
        let rollback = self.sql("rollback").await;
        let results = outcome?;
        rollback?;

        let passed_tests = results.iter().filter(|r| r.passed).count();
        let total: f64 = results.iter().map(|r| r.accuracy_percentage).sum();
        Ok(ValidationSummary {
            total_tests: results.len(),
            passed_tests,
            average_accuracy: total / results.len().max(1) as f64,
            results,
        })
    }

    async fn measure(&self, scope: ValidationScope) -> Result<Vec<ValidationResult>, AppError> {
        self.sql(&format!(
            "create temp table pgse_base as
             select i::bigint as id, (i % 100)::int as small_id,
                    (i % 5)::int as status, 'customer' || i || '@example.com' as email,
                    left(md5(i::text) || md5(i::text), 10 + i % 50) as note,
                    now() - make_interval(secs => i) as created_at,
                    (i / 100.0)::numeric(12,2) as amount,
                    case when i % 20 = 0 then i end as mostly_null
             from generate_series(1, {ROWS}) i;
             analyze pg_temp.pgse_base;"
        ))
        .await?;

        let mut results = Vec::new();
        if scope.table_sizes {
            let estimated = self.controller.model_heap_size("pg_temp.pgse_base").await?;
            let actual = self.used("pg_temp.pgse_base").await?;
            results.push(compare("table: mixed columns".into(), estimated, actual));

            self.sql(&format!(
                "create temp table pgse_fixed as
                 select i::bigint as a, i::int as b, true as c, now() as d
                 from generate_series(1, {ROWS}) i;
                 analyze pg_temp.pgse_fixed;"
            ))
            .await?;
            let estimated = self
                .controller
                .model_heap_size("pg_temp.pgse_fixed")
                .await?;
            let actual = self.used("pg_temp.pgse_fixed").await?;
            results.push(compare(
                "table: fixed-width columns".into(),
                estimated,
                actual,
            ));
        }

        if scope.column_types {
            for (column_type, value, length) in [
                ("bigint", "id", None),
                ("timestamptz", "created_at", None),
                ("uuid", "md5(id::text)::uuid", None),
                ("char(20)", "'x'", None),
                ("varchar(255)", "repeat('x', 40)", Some(40)),
                ("text", "repeat('x', 200)", Some(200)),
            ] {
                let estimate = self
                    .controller
                    .estimate_add_column(
                        "pg_temp.pgse_base",
                        column_type,
                        true,
                        NewColumnAssumption::Filled,
                        length,
                    )
                    .await?;
                self.sql(&format!(
                    "create temp table pgse_wide as
                     select *, ({value})::{column_type} as added from pg_temp.pgse_base"
                ))
                .await?;
                let grown = self.used("pg_temp.pgse_wide").await?;
                let before = self.used("pg_temp.pgse_base").await?;
                self.sql("drop table pg_temp.pgse_wide").await?;
                results.push(compare(
                    format!("column: {column_type}"),
                    estimate.estimated_size_bytes,
                    grown.saturating_sub(before),
                ));
            }
        }

        if scope.indexes {
            for columns in [
                "id",
                "small_id",
                "created_at",
                "email",
                "note",
                "amount",
                "mostly_null",
                "status, created_at",
            ] {
                let names: Vec<String> = columns.split(", ").map(String::from).collect();
                let estimate = self
                    .controller
                    .estimate_create_index("pg_temp.pgse_base", &names)
                    .await?;
                self.sql(&format!(
                    "create index pgse_index on pg_temp.pgse_base ({columns})"
                ))
                .await?;
                let actual = self.size("pg_temp.pgse_index").await?;
                self.sql("drop index pg_temp.pgse_index").await?;
                results.push(compare(
                    format!("index: {columns}"),
                    estimate.estimated_size_bytes,
                    actual,
                ));
            }
        }
        Ok(results)
    }

    async fn sql(&self, sql: &str) -> Result<(), AppError> {
        self.controller
            .db_service()
            .client()
            .batch_execute(sql)
            .await?;
        Ok(())
    }

    /// Heap bytes up to the last page holding rows. PostgreSQL 16 and later may
    /// add up to 512 kB of empty pages after a bulk load, which would swamp the
    /// comparison on tables this small.
    async fn used(&self, table: &str) -> Result<u64, AppError> {
        let sql = format!(
            "select (ctid::text::point)[0]::int8 + 1 from {table} order by ctid desc limit 1"
        );
        let row = self
            .controller
            .db_service()
            .client()
            .query_one(&sql, &[])
            .await?;
        Ok(row.get::<_, i64>(0) as u64 * PAGE)
    }

    async fn size(&self, name: &str) -> Result<u64, AppError> {
        let row = self
            .controller
            .db_service()
            .client()
            .query_one("select pg_relation_size($1::text::regclass)", &[&name])
            .await?;
        Ok(row.get::<_, i64>(0) as u64)
    }
}

fn compare(test_name: String, estimated: u64, actual: u64) -> ValidationResult {
    let accuracy = accuracy(estimated, actual);
    ValidationResult {
        test_name,
        estimated_size: estimated,
        actual_size: actual,
        accuracy_percentage: accuracy,
        error_percentage: 100.0 - accuracy,
        passed: accuracy >= REQUIRED_ACCURACY,
        notes: format!("measured on a temporary table with {ROWS} rows"),
    }
}

/// 100 is an exact match; an estimate off by the actual size or more scores 0.
fn accuracy(estimated: u64, actual: u64) -> f64 {
    if estimated == actual {
        return 100.0;
    }
    if actual == 0 {
        return 0.0;
    }
    (100.0 - estimated.abs_diff(actual) as f64 * 100.0 / actual as f64).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::accuracy;

    #[test]
    fn accuracy_scores() {
        assert_eq!(accuracy(0, 0), 100.0);
        assert_eq!(accuracy(5, 0), 0.0);
        assert_eq!(accuracy(90, 100), 90.0);
        assert_eq!(accuracy(110, 100), 90.0);
        assert_eq!(accuracy(500, 100), 0.0);
    }
}
