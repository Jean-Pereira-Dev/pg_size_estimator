//! Table model, partition-aware.

use super::column::Column;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Table {
    pub name: String, // Possibly schema-qualified
    pub columns: Vec<Column>,
    pub row_count: i64, // Sum across partitions if partitioned
    pub is_partitioned: bool,
    pub partition_count: usize,
}

impl Table {
    pub fn new(
        name: String,
        columns: Vec<Column>,
        row_count: i64,
        is_partitioned: bool,
        partition_count: usize,
    ) -> Self {
        Self {
            name,
            columns,
            row_count,
            is_partitioned,
            partition_count,
        }
    }

    pub fn get_column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }
}
