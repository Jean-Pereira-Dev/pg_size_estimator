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
/// Row pointers are compressed in segments of about 256 bytes. The header of a segment
/// takes 8 bytes, but holds its first pointer; PostgreSQL 19 wrote 1.65% extra.
const SEGMENT_OVERHEAD: f64 = 1.0165;
const POSTING_PAGE: f64 = 8152.0;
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
    /// Table pages that hold the key.
    pub pages: f64,
    /// Table pages from the first row with the key to the last.
    pub span: f64,
}

impl GinKeys {
    /// Keys whose rows lie at random between the first and the last one.
    pub fn scattered(rows: f64, keys: f64, size: f64, span: f64) -> Self {
        let span = span.max(1.0);
        Self {
            rows,
            keys,
            size,
            pages: span * -(-rows / span).exp_m1(),
            span,
        }
    }

    /// Bytes of the compressed row pointers after the first: seven bits per byte of the
    /// distance to the previous one.
    fn pointer_bytes(&self) -> f64 {
        let pages = self.pages.clamp(1.0, self.rows.max(1.0));
        let same_page = self.rows - pages;
        let span = self.span.max(pages);
        let next_page_empty = (1.0 - (pages - 1.0) / span).clamp(0.0, 1.0);
        // Rows at random share some pages. If they share fewer, their distances are even.
        let random_pages = span * -(-self.rows / span).exp_m1();
        let most_pages = self.rows.min(span);
        let evenness =
            ((pages - random_pages) / (most_pages - random_pages).max(1e-9)).clamp(0.0, 1.0);
        let beyond = |distance: i32| {
            let even = f64::from(u8::from(span / pages > f64::from(distance)));
            evenness * even + (1.0 - evenness) * next_page_empty.powi(distance)
        };
        // A page is 2048 steps: 2 bytes reach 8 pages, 3 bytes 1024, 4 bytes 131072.
        let other_page = 2.0 + beyond(8) + beyond(1024) + beyond(131_072);
        same_page + (pages - 1.0) * other_page
    }
}

/// Size of a GIN index.
pub fn gin_bytes(groups: &[GinKeys], fill: f64) -> u64 {
    let mut entry_bytes = 0.0;
    let mut posting_pages = 0.0;
    let mut separators = 0.0;
    let mut keys = 0.0;
    for g in groups {
        let pointers = g.pointer_bytes();
        let key = align(TUPLE_HEADER + g.size, 2.0);
        let list = align(8.0 + pointers, 2.0);
        let mut entry = align(key + list, 8.0);
        if entry > GIN_MAX_ITEM {
            entry = align(key, 8.0);
            let leaves = (pointers * SEGMENT_OVERHEAD / POSTING_PAGE).ceil();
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
        let group = |rows, keys| GinKeys::scattered(rows, keys, 4.0, 7744.0);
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
            let keys = GinKeys::scattered(40.0, 100_000.0, 8.0, span);
            gin_bytes(&[keys], GIN_FILL_SORTED)
        };
        assert!(size(1.0) < size(100_000.0) * 2 / 3);
    }

    #[test]
    fn evenly_spaced_rows_need_two_bytes() {
        // Taken from a real index: 50 lists of 1400 rows, just too long to stay inline.
        let keys = GinKeys {
            rows: 1400.0,
            keys: 50.0,
            size: 4.0,
            pages: 1400.0,
            span: 3887.0,
        };
        assert!((2798.0..2900.0).contains(&keys.pointer_bytes()));
        assert_eq!(gin_bytes(&[keys], GIN_FILL_SORTED) / PAGE, 52);
    }

    #[test]
    fn posting_pages_match_real_indexes() {
        // 50 keys, evenly spaced or at random; pages written by PostgreSQL 19.
        for (rows, pages, span, written) in [
            (2000.0, 2000.0, 4194.0, 52),
            (3900.0, 3900.0, 8130.0, 52),
            (4000.0, 4000.0, 8354.0, 52),
            (4200.0, 4200.0, 8770.0, 152),
            (6000.0, 6000.0, 12514.0, 152),
            (3000.0, 2361.0, 6274.0, 52),
            (4000.0, 3149.0, 8354.0, 52),
            (5000.0, 3936.0, 10434.0, 152),
        ] {
            let keys = GinKeys {
                rows,
                keys: 50.0,
                size: 4.0,
                pages,
                span,
            };
            let size = gin_bytes(&[keys], GIN_FILL_SORTED) / PAGE;
            assert_eq!(size, written, "{rows} rows on {pages} pages");
        }
    }

    #[test]
    fn a_single_row_needs_no_further_pointer() {
        let keys = GinKeys::scattered(1.0, 1.0, 4.0, 1000.0);
        assert!(keys.pointer_bytes() < 0.01);
    }

    #[test]
    fn a_brin_index_stays_tiny() {
        assert_eq!(brin_bytes(0.0, &[8.0]), 3 * PAGE);
        assert_eq!(brin_bytes(7744.0, &[8.0]), 3 * PAGE);
        // 25 GB of table
        assert!(brin_bytes(3_200_000.0, &[8.0]) < 1_500_000);
    }
}
