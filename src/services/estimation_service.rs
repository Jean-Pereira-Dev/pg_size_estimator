//! EstimationService: algorithms to estimate disk usage.
//! - Column addition per-row size (alignment, varlena heuristic)
//! - Index size (B-tree) based on key width and rows
//! - Table size from DB-reported size for current

use crate::models::{estimation::NewColumnAssumption, table::Table};

#[derive(Default)]
pub struct EstimationService;

impl EstimationService {
    pub fn estimate_type_width(&self, table: &Table, data_type: &str, avg_len: Option<u32>) -> u64 {
        let dt = data_type.to_lowercase();
        let row_factor = if table.row_count > 100_000 {
            0.5
        } else if table.row_count > 10_000 {
            0.6
        } else {
            0.7
        };

        let sz = match dt.as_str() {
            "boolean" | "bool" => 1,
            "smallint" | "int2" => 2,
            "integer" | "int4" | "int" => 4,
            "bigint" | "int8" => 8,
            "real" | "float4" => 4,
            "double precision" | "float8" => 8,
            "date" => 4,
            "time" | "timetz" | "timestamp" | "timestamptz" => 8,
            "interval" => 16,
            "uuid" => 16,
            "numeric" | "decimal" => 16,
            "text" | "json" | "jsonb" | "bytea" => {
                avg_len.unwrap_or((256.0 * row_factor) as u32).max(1) as u64
            }
            t if t.starts_with("character varying") || t.starts_with("varchar") => {
                let n = Self::extract_len(&dt).unwrap_or(255);
                let guess = (n as f64 * row_factor) as u64;
                guess.max(1)
            }
            t if t.starts_with("character") || t.starts_with("char") => {
                let n = Self::extract_len(&dt).unwrap_or(1) as u64;
                n.max(1)
            }
            _ => 256,
        };

        Self::align(sz, &dt)
    }

    fn extract_len(s: &str) -> Option<u32> {
        let start = s.find('(')? + 1;
        let end = s[start..].find(')')? + start;
        s[start..end].split(',').next()?.trim().parse::<u32>().ok()
    }

    fn align(sz: u64, dt: &str) -> u64 {
        if ["bigint", "double precision", "timestamp", "timestamptz"].contains(&dt) {
            (sz + 7) & !7
        } else if ["integer", "int4", "real", "date"].contains(&dt) {
            (sz + 3) & !3
        } else if ["smallint"].contains(&dt) {
            (sz + 1) & !1
        } else {
            sz
        }
    }

    pub fn estimate_add_column_per_row(
        &self,
        table: &Table,
        data_type: &str,
        nullable: bool,
        avg_len: Option<u32>,
    ) -> u64 {
        let mut base = self.estimate_type_width(table, data_type, avg_len);
        if nullable {
            base += 1;
        }
        base
    }

    pub fn estimate_add_column_total(
        &self,
        table: &Table,
        data_type: &str,
        nullable: bool,
        assumption: NewColumnAssumption,
        avg_len: Option<u32>,
    ) -> (u64, u64) {
        let per_row = self.estimate_add_column_per_row(table, data_type, nullable, avg_len);
        let total_rows = table.row_count.max(0) as u64;
        let immediate = match assumption {
            NewColumnAssumption::Nulls => 0,
            NewColumnAssumption::Filled => per_row.saturating_mul(total_rows),
        };
        let eventual = per_row.saturating_mul(total_rows);
        (immediate, eventual)
    }

    pub fn estimate_btree_index(&self, per_key: u64, rows: u64) -> u64 {
        if rows == 0 {
            return 8192;
        }
        let page = 8192u64;
        let page_overhead = 24u64;
        let usable = page - page_overhead;
        let fill = 0.7;
        let per_entry = per_key + 8 + 16;
        let entries_per_leaf = ((usable as f64 * fill) / per_entry as f64).max(1.0) as u64;
        // Using manual ceiling division for B-tree page calculations
        #[allow(clippy::manual_div_ceil)]
        let leaf_pages = (rows + entries_per_leaf - 1) / entries_per_leaf;
        let mut total_pages = leaf_pages;
        let mut level = leaf_pages;
        let fanout = 300u64;
        while level > 1 {
            #[allow(clippy::manual_div_ceil)]
            let new_level = (level + fanout - 1) / fanout;
            level = new_level;
            total_pages += level;
        }
        total_pages * page
    }
}
