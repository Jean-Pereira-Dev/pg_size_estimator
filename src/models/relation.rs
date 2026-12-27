//! Facts about a relation, read from the PostgreSQL catalog.

use crate::services::layout::Attr;

/// A data type, with domains resolved to the type that is stored.
#[derive(Debug, Clone)]
pub struct TypeInfo {
    pub name: String,
    pub attr: Attr,
    /// Type modifier of a domain, or -1.
    pub typmod: i32,
    /// Storage as a B-tree key; differs from `attr` only for `name`.
    pub key_attr: Attr,
    /// `None` when the type has no default B-tree operator class.
    pub btree_dedup: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    /// The quoted name, or the expression an index is built on.
    pub sql: String,
    /// The column whose statistics describe the values.
    pub stats_from: String,
    pub ty: TypeInfo,
    pub typmod: i32,
    /// A virtual generated column: computed when read, stored as NULL.
    pub is_virtual: bool,
}

/// Per-column planner statistics (`pg_stats`).
#[derive(Debug, Clone)]
pub struct ColumnStats {
    pub avg_width: i32,
    pub null_frac: f64,
    /// As stored by PostgreSQL: negative values are a fraction of the rows.
    pub n_distinct: f64,
    /// Share of all rows held by each of the most common values.
    pub common: Vec<f64>,
    /// Rows ANALYZE reads to compute these statistics.
    pub sampled_rows: f64,
}

/// A table or partition that holds rows itself.
#[derive(Debug, Clone)]
pub struct Storage {
    pub oid: u32,
    /// Quoted by the server, safe to use in SQL.
    pub sql_name: String,
    pub pages: u64,
    /// `None` when the relation has pages but was never analyzed.
    pub rows: Option<f64>,
    pub fillfactor: u64,
    pub index_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct Relation {
    pub oid: u32,
    pub name: String,
    pub sql_name: String,
    pub kind: char,
    pub columns: Vec<Column>,
    /// The relation itself, or every leaf below a partitioned table.
    pub storage: Vec<Storage>,
    pub total_bytes: u64,
}

impl Relation {
    pub fn is_partitioned(&self) -> bool {
        self.kind == 'p'
    }

    pub fn partition_count(&self) -> usize {
        if self.is_partitioned() {
            self.storage.len()
        } else {
            0
        }
    }

    /// Find a column as SQL would: exact when quoted, otherwise folded to lower
    /// case. An unquoted exact match is accepted as well.
    pub fn column(&self, name: &str) -> Option<&Column> {
        if let Some(quoted) = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) {
            let wanted = quoted.replace("\"\"", "\"");
            return self.columns.iter().find(|c| c.name == wanted);
        }
        let folded = name.to_lowercase();
        self.columns
            .iter()
            .find(|c| c.name == name)
            .or_else(|| self.columns.iter().find(|c| c.name == folded))
    }
}
