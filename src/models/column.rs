//! Column model with minimal metadata used for estimation.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub data_type: String, // information_schema.data_type
    pub is_nullable: bool,
    pub char_max_len: Option<i32>,
}

impl Column {
    pub fn new(
        name: String,
        data_type: String,
        is_nullable: bool,
        char_max_len: Option<i32>,
    ) -> Self {
        Self {
            name,
            data_type,
            is_nullable,
            char_max_len,
        }
    }
}
