//! Sizes of GIN and BRIN indexes as written by CREATE INDEX, as pure functions.
//!
//! The rules follow `ginentrypage.c`, `ginpostinglist.c`, `gindatapage.c` and
//! `brin_tuple.c`.

use crate::services::layout::PAGE;

const LINE_POINTER: f64 = 4.0;
const TUPLE_HEADER: f64 = 8.0;
const USABLE: f64 = 8160.0;
/// Larger entries move their row pointers to a separate posting tree.
const GIN_MAX_ITEM: f64 = 2712.0;
/// Row pointers are compressed in segments of about 256 bytes with 8 bytes of header.
const SEGMENT_OVERHEAD: f64 = 1.0 + 8.0 / 250.0;
const POSTING_PAGE: f64 = 8100.0;
/// Keys arrive in order, and every full page splits in the middle.
pub const GIN_FILL_SORTED: f64 = 0.5;
/// Fill once keys arrive in several rounds, because they do not fit in memory.
pub const GIN_FILL_ROUNDS: f64 = 0.65;
/// The most that repeated rounds fill pages on average.
pub const GIN_FILL_BEST: f64 = 0.7;

fn align(n: f64, to: f64) -> f64 {
    (n / to).ceil() * to
}

/// Keys of a GIN index that occur in the same number of rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GinKeys {
    /// Rows that contain the key.
    pub rows: f64,
    pub keys: f64,
    /// Average stored size of a key.
    pub size: f64,
    /// Table pages from the first row with the key to the last.
    pub span: f64,
}

/// Bytes of one compressed row pointer: seven bits per byte of the distance to the
/// previous one. `per_page` is the number of pointers to one table page.
fn pointer_bytes(per_page: f64) -> f64 {
    if per_page <= 0.0 {
        return 0.0;
    }
    let empty = (-per_page).exp(); // share of table pages without the key
    let same_page = 1.0 - (1.0 - empty) / per_page;
    // A page is 2048 steps: 2 bytes reach 7 pages, 3 bytes 1023, 4 bytes 131071.
    let beyond = |pages: i32| empty.powi(pages);
    let next_page = 2.0 + beyond(7) + beyond(1023) + beyond(131_071);
    same_page + (1.0 - same_page) * next_page
}

/// Size of a GIN index.
pub fn gin_bytes(groups: &[GinKeys], fill: f64) -> u64 {
    let mut entry_bytes = 0.0;
    let mut posting_pages = 0.0;
    let mut separators = 0.0;
    let mut keys = 0.0;
    for g in groups {
        let gaps = (g.rows - 1.0).max(0.0);
        let pointers = if g.span <= 1.0 {
            1.0
        } else {
            pointer_bytes(gaps / g.span)
        };
        let key = align(TUPLE_HEADER + g.size, 2.0);
        let list = align(8.0 + gaps * pointers, 2.0);
        let mut entry = align(key + list, 8.0);
        if entry > GIN_MAX_ITEM {
            entry = align(key, 8.0);
            let leaves = (g.rows * pointers * SEGMENT_OVERHEAD / POSTING_PAGE).ceil();
            let root = if leaves > 1.0 { 1.0 } else { 0.0 };
            posting_pages += g.keys * (leaves + root);
        }
        entry_bytes += g.keys * (entry + LINE_POINTER);
        separators += g.keys * (align(key, 8.0) + LINE_POINTER);
        keys += g.keys;
    }
    let mut level = (entry_bytes / (USABLE * fill)).ceil().max(1.0);
    let mut pages = 1.0 + level + posting_pages; // the metapage comes first
    let fanout = (USABLE * fill / (separators / keys.max(1.0)).max(1.0)).max(2.0);
    while level > 1.0 {
        level = (level / fanout).ceil();
        pages += level;
    }
    pages as u64 * PAGE
}

/// Memory CREATE INDEX needs to collect all keys before it writes them.
pub fn gin_build_memory(groups: &[GinKeys]) -> f64 {
    groups
        .iter()
        .map(|g| g.keys * (100.0 + g.size + 8.0 * g.rows))
        .sum()
}

/// Size of a BRIN index with minimum and maximum values, one entry for 128 pages.
/// `value_sizes` holds the average size of each column.
pub fn brin_bytes(table_pages: f64, value_sizes: &[f64]) -> u64 {
    let ranges = (table_pages / 128.0).ceil().max(1.0);
    let values: f64 = value_sizes.iter().map(|s| align(*s, 4.0) * 2.0).sum();
    let entry = align(TUPLE_HEADER + values, 8.0) + LINE_POINTER;
    let map = (ranges / 1360.0).ceil();
    let entries = (ranges / (USABLE / entry).floor().max(1.0)).ceil();
    (1.0 + map + entries) as u64 * PAGE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gin_matches_a_known_index() {
        // An int array of 200,000 rows on 7744 pages: one of 50 values, one of 5000
        // and one unique value. PostgreSQL 18 wrote 1594 pages.
        let group = |rows, keys| GinKeys {
            rows,
            keys,
            size: 4.0,
            span: 7744.0,
        };
        let groups = [
            group(4000.0, 50.0),
            group(40.0, 5000.0),
            group(1.0, 200_000.0),
        ];
        let pages = gin_bytes(&groups, GIN_FILL_SORTED) / PAGE;
        assert!((1560..1640).contains(&pages), "{pages}");
    }

    #[test]
    fn neighbouring_rows_take_less_space() {
        let size = |span| {
            let keys = GinKeys {
                rows: 40.0,
                keys: 100_000.0,
                size: 8.0,
                span,
            };
            gin_bytes(&[keys], GIN_FILL_SORTED)
        };
        assert!(size(1.0) < size(100_000.0) * 2 / 3);
    }

    #[test]
    fn row_pointers_shrink_when_they_are_close_together() {
        assert!(pointer_bytes(50.0) < 1.1);
        assert!(pointer_bytes(0.01) > 2.5);
        assert_eq!(pointer_bytes(0.0), 0.0);
    }

    #[test]
    fn a_brin_index_stays_tiny() {
        assert_eq!(brin_bytes(0.0, &[8.0]), 3 * PAGE);
        assert_eq!(brin_bytes(7744.0, &[8.0]), 3 * PAGE);
        // 25 GB of table
        assert!(brin_bytes(3_200_000.0, &[8.0]) < 1_500_000);
    }
}
