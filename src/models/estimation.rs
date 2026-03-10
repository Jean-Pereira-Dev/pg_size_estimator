//! Estimation result and inputs.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum NewColumnAssumption {
    // Existing rows remain NULL immediately after DDL (no rewrite, Postgres >= 11)
    Nulls,
    // Existing rows have non-NULL value (rewrite or future growth)
    Filled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EstimationOutput {
    pub object: String,
    pub estimated_size_bytes: u64,
    pub notes: String,
    pub details: serde_json::Value,
}
