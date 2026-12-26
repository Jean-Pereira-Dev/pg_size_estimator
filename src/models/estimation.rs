//! Estimation results and inputs.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum NewColumnAssumption {
    /// Existing rows stay NULL: PostgreSQL only changes the catalog.
    Nulls,
    /// Existing rows get a value straight away.
    Filled,
}

/// How far the inputs of an estimate can be trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Low,
    Medium,
    High,
    /// Not an estimate: the size was read from PostgreSQL.
    Measured,
}

impl std::fmt::Display for Confidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Confidence::Low => "low",
            Confidence::Medium => "medium",
            Confidence::High => "high",
            Confidence::Measured => "measured",
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EstimationOutput {
    pub object: String,
    pub estimated_size_bytes: u64,
    pub confidence: Confidence,
    pub notes: String,
    /// Everything the number depends on that was not measured.
    pub assumptions: Vec<String>,
    pub details: serde_json::Value,
}
