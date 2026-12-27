//! PostgreSQL page layout, as pure functions.
//!
//! The constants and rules mirror the server sources: `heaptuple.c`,
//! `indextuple.c`, `hio.c`, `nbtsort.c` and `nbtdedup.c`. All sizes assume the
//! default 8 kB page and 64-bit alignment.

pub const PAGE: u64 = 8192;
const PAGE_HEADER: u64 = 24;
const LINE_POINTER: u64 = 4;
const HEAP_TUPLE_HEADER: u64 = 23;
const MAX_HEAP_TUPLES_PER_PAGE: u64 = 291;
/// Rows wider than this are compressed or moved out of line (TOAST).
const TOAST_THRESHOLD: u64 = 2032;
const TOAST_POINTER: u64 = 18;
const TOAST_CHUNK: u64 = 1996;
const TOAST_CHUNKS_PER_PAGE: u64 = 4;

const INDEX_TUPLE_HEADER: u64 = 8;
const BTREE_USABLE: u64 = PAGE - PAGE_HEADER - 16;
const BTREE_LEAF_FREE: u64 = PAGE / 10; // fillfactor 90
const BTREE_INNER_FREE: u64 = PAGE * 30 / 100; // fillfactor 70
/// Largest key a B-tree accepts.
pub const BTREE_MAX_ITEM: u64 = 2704;
/// Largest posting list written by CREATE INDEX.
const POSTING_LIMIT: u64 = 812;
const TID: u64 = 6;

/// Storage properties of a type: `pg_type.typlen` and `typalign`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attr {
    pub len: i16,
    pub align: u64,
}

fn align_to(n: u64, a: u64) -> u64 {
    n.div_ceil(a) * a
}

fn maxalign(n: u64) -> u64 {
    align_to(n, 8)
}

/// Offset after storing a value. `size` includes the variable-length header.
fn place(offset: u64, attr: Attr, size: u64) -> u64 {
    if attr.len > 0 {
        align_to(offset, attr.align) + attr.len as u64
    } else if size <= 127 {
        offset + size // one-byte header, stored unaligned
    } else {
        align_to(offset, attr.align) + size
    }
}

/// Stored size of a variable-length value holding `payload` bytes.
pub fn varlena_size(payload: u64) -> u64 {
    if payload <= 126 {
        payload + 1
    } else {
        payload + 4
    }
}

/// Aligned size of a heap row. `None` marks a NULL.
pub fn heap_tuple(attrs: &[Attr], sizes: &[Option<u64>]) -> u64 {
    let has_null = sizes.iter().any(Option::is_none);
    let bitmap = if has_null {
        (attrs.len() as u64).div_ceil(8)
    } else {
        0
    };
    let start = maxalign(HEAP_TUPLE_HEADER + bitmap);
    maxalign(fill(start, attrs, sizes))
}

/// A row as stored: its part in the heap, and the bytes moved to TOAST.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StoredRow {
    pub heap: u64,
    pub toast: f64,
}

/// Move the widest values out of line until the row is under the threshold.
pub fn stored_row(attrs: &[Attr], sizes: &[Option<u64>]) -> StoredRow {
    let mut sizes = sizes.to_vec();
    let mut heap = heap_tuple(attrs, &sizes);
    let mut toast = 0.0;
    while heap > TOAST_THRESHOLD {
        let widest = attrs
            .iter()
            .zip(&sizes)
            .enumerate()
            .filter(|(_, (attr, _))| attr.len < 0)
            .filter_map(|(i, (_, size))| Some(((*size)?, i)))
            .filter(|(size, _)| *size > 24)
            .max();
        let Some((size, i)) = widest else { break };
        toast += toast_bytes_per_value(size);
        sizes[i] = Some(TOAST_POINTER);
        heap = heap_tuple(attrs, &sizes);
    }
    StoredRow { heap, toast }
}

/// Aligned size of a B-tree entry. `None` marks a NULL.
pub fn index_tuple(attrs: &[Attr], sizes: &[Option<u64>]) -> u64 {
    let start = if sizes.iter().any(Option::is_none) {
        maxalign(INDEX_TUPLE_HEADER + 4)
    } else {
        INDEX_TUPLE_HEADER
    };
    maxalign(fill(start, attrs, sizes))
}

fn fill(start: u64, attrs: &[Attr], sizes: &[Option<u64>]) -> u64 {
    attrs
        .iter()
        .zip(sizes)
        .fold(start, |off, (attr, size)| match size {
            Some(size) => place(off, *attr, *size),
            None => off,
        })
}

/// Average of tuple sizes, and whether they are all the same.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TupleSize {
    pub avg: f64,
    pub uniform: bool,
}

impl TupleSize {
    pub fn of(sizes: &[u64]) -> Option<Self> {
        let first = *sizes.first()?;
        Some(Self {
            avg: sizes.iter().sum::<u64>() as f64 / sizes.len() as f64,
            uniform: sizes.iter().all(|s| *s == first),
        })
    }
}

/// Rows that fit on one heap page.
pub fn heap_rows_per_page(tuple: TupleSize, fillfactor: u64) -> f64 {
    let reserved = PAGE * (100 - fillfactor.clamp(10, 100)) / 100;
    let usable = (PAGE - PAGE_HEADER - reserved) as f64;
    let item = tuple.avg + LINE_POINTER as f64;
    let rows = if tuple.uniform {
        (usable / item).floor()
    } else {
        // On average half a row does not fit at the end of the page.
        (usable - tuple.avg / 2.0) / item
    };
    rows.clamp(1.0, MAX_HEAP_TUPLES_PER_PAGE as f64)
}

pub fn heap_pages(rows: f64, tuple: TupleSize, fillfactor: u64) -> u64 {
    (rows / heap_rows_per_page(tuple, fillfactor)).ceil() as u64
}

/// Bytes one value takes in the TOAST table and its index, uncompressed.
pub fn toast_bytes_per_value(size: u64) -> f64 {
    let chunks = size.div_ceil(TOAST_CHUNK) as f64;
    let page_share = size as f64 / (TOAST_CHUNK * TOAST_CHUNKS_PER_PAGE) as f64;
    // Each chunk also has a 20-byte entry in the TOAST index (90% full).
    page_share * PAGE as f64 + chunks * 22.4
}

/// Keys that each occur `count` times.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyGroup {
    /// Rows per key.
    pub count: f64,
    /// Number of keys in the group.
    pub keys: f64,
    /// Average size of an index entry with one row pointer.
    pub tuple: f64,
}

/// Spreads rows evenly over distinct keys.
pub fn even_groups(rows: f64, distinct: f64, tuple: f64) -> Vec<KeyGroup> {
    if rows < 1.0 {
        return Vec::new();
    }

    let distinct = distinct.clamp(1.0, rows);
    let average = rows / distinct;
    let low = average.floor();
    let share = average - low;

    let mut groups = vec![KeyGroup {
        count: low,
        keys: distinct * (1.0 - share),
        tuple,
    }];

    if share > 0.0 {
        groups.push(KeyGroup {
            count: low + 1.0,
            keys: distinct * share,
            tuple,
        });
    }

    groups
}

/// Spreads rows over keys at random, as in a zero-truncated Poisson distribution:
/// keys that got no row do not exist.
pub fn random_groups(rows: f64, distinct: f64, tuple: f64) -> Vec<KeyGroup> {
    if rows < 1.0 {
        return Vec::new();
    }

    let distinct = distinct.clamp(1.0, rows);
    let m = rows / distinct;
    if !(1.001..=100.0).contains(&m) {
        return even_groups(rows, distinct, tuple);
    }

    let mut lo = 1e-9;
    let mut hi = m;
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if mid / -(-mid).exp_m1() < m {
            lo = mid;
        } else {
            hi = mid;
        }
    }

    let lambda = (lo + hi) / 2.0;
    let max_k = (lambda + 10.0 * lambda.sqrt() + 10.0).ceil() as usize;
    let mut p = (-lambda).exp() / -(-lambda).exp_m1();
    let mut groups = Vec::new();

    for k in 1..=max_k {
        let count = k as f64;
        p *= lambda / count;
        let keys = distinct * p;
        if keys >= 1e-6 {
            groups.push(KeyGroup { count, keys, tuple });
        }
    }

    groups
}

/// How rows are spread over keys: `even_groups` or `random_groups`.
pub type Spread = fn(f64, f64, f64) -> Vec<KeyGroup>;

/// Groups common keys individually and spreads the remaining rows.
pub fn skewed_groups(
    rows: f64,
    distinct: f64,
    tuple: f64,
    common: &[f64],
    spread: Spread,
) -> Vec<KeyGroup> {
    let mut groups = Vec::new();
    let mut used_rows = 0.0;

    for &count in common {
        if count >= 1.0 {
            groups.push(KeyGroup {
                count,
                keys: 1.0,
                tuple,
            });
            used_rows += count;
        }
    }

    let remaining_rows = (rows - used_rows).max(0.0);
    let remaining_keys = (distinct - groups.len() as f64).max(1.0);
    groups.extend(spread(remaining_rows, remaining_keys, tuple));
    groups
}

/// Sums leaf bytes across all key groups.
fn groups_bytes(groups: &[KeyGroup]) -> f64 {
    groups
        .iter()
        .map(|group| group.keys * posting_bytes(group.count, group.tuple))
        .sum()
}

/// Input for a B-tree estimate.
#[derive(Debug, Clone)]
pub struct BtreeKeys {
    /// Keys with at least one non-NULL column.
    pub groups: Vec<KeyGroup>,
    /// Rows where every key column is NULL.
    pub null_rows: f64,
    /// Whether all entries have the same size.
    pub uniform: bool,
    /// Average entry size of the key columns alone.
    pub separator: f64,
    /// Whether PostgreSQL can merge equal keys into posting lists.
    pub dedup: bool,
}

/// Size of a B-tree as written by CREATE INDEX with the default fillfactor.
pub fn btree_bytes(keys: &BtreeKeys) -> u64 {
    let rows: f64 = keys.groups.iter().map(|g| g.count * g.keys).sum();
    let distinct: f64 = keys.groups.iter().map(|g| g.keys).sum();
    let bytes: f64 = keys.groups.iter().map(|g| g.count * g.keys * g.tuple).sum();
    let tuple = bytes / rows.max(1.0);
    let total = rows + keys.null_rows;
    if total < 1.0 {
        return PAGE; // metapage only
    }
    let null_tuple = maxalign(INDEX_TUPLE_HEADER + 4) as f64;
    let leaf_space = (BTREE_USABLE - BTREE_LEAF_FREE) as f64;

    let repeated = rows > distinct * 1.01 || keys.null_rows > 1.0;
    let mut leaf = if keys.dedup && repeated {
        let bytes = groups_bytes(&keys.groups) + posting_bytes(keys.null_rows, null_tuple);
        (bytes / leaf_space).ceil()
    } else if keys.uniform && keys.null_rows < 1.0 {
        let per_page = (leaf_space / (tuple + LINE_POINTER as f64)).floor();
        (total / per_page.max(1.0)).ceil()
    } else {
        let avg = (rows * tuple + keys.null_rows * null_tuple) / total;
        let item = avg + LINE_POINTER as f64;
        let per_page = leaf_space / item - 0.5;
        (total / per_page.max(1.0)).ceil()
    };

    // Inner pages hold one separator per child; a repeated key carries a row
    // pointer as tie-breaker.
    let tie_breaker = if repeated { 8.0 } else { 0.0 };
    let separator = keys.separator + tie_breaker + LINE_POINTER as f64;
    let fanout = ((BTREE_USABLE - BTREE_INNER_FREE) as f64 / separator)
        .floor()
        .max(2.0);
    let mut pages = 1.0 + leaf;
    while leaf > 1.0 {
        leaf = (leaf / fanout).ceil();
        pages += leaf;
    }
    pages as u64 * PAGE
}

/// Leaf bytes for one key that occurs `count` times.
fn posting_bytes(count: f64, tuple: f64) -> f64 {
    let single = tuple + LINE_POINTER as f64;
    let per_posting = ((POSTING_LIMIT as f64 - tuple) / TID as f64).floor();
    if count < 2.0 || per_posting < 2.0 {
        return count * single;
    }
    let posting = |tids: f64| {
        if tids < 1.0 {
            0.0
        } else if tids < 2.0 {
            single
        } else {
            maxalign((tuple + tids * TID as f64).ceil() as u64) as f64 + LINE_POINTER as f64
        }
    };
    let full = (count / per_posting).floor();
    full * posting(per_posting) + posting(count - full * per_posting)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INT8: Attr = Attr { len: 8, align: 8 };
    const INT4: Attr = Attr { len: 4, align: 4 };
    const BOOL: Attr = Attr { len: 1, align: 1 };
    const TEXT: Attr = Attr { len: -1, align: 4 };

    fn uniform(size: u64) -> TupleSize {
        TupleSize::of(&[size]).unwrap()
    }

    #[test]
    fn heap_rows_follow_alignment() {
        assert_eq!(heap_tuple(&[INT8], &[Some(8)]), 32);
        // A trailing int4 fits in existing padding only if there is some.
        assert_eq!(heap_tuple(&[INT8, INT4], &[Some(8), Some(4)]), 40);
        assert_eq!(
            heap_tuple(&[INT8, INT4, BOOL], &[Some(8), Some(4), Some(1)]),
            40
        );
        // Up to eight columns, the NULL bitmap fits in the header padding.
        assert_eq!(heap_tuple(&[INT8, INT4], &[Some(8), None]), 32);
        assert_eq!(heap_tuple(&[TEXT], &[Some(varlena_size(40))]), 72);
    }

    #[test]
    fn long_text_uses_a_four_byte_aligned_header() {
        assert_eq!(varlena_size(126), 127);
        assert_eq!(varlena_size(127), 131);
        assert_eq!(heap_tuple(&[BOOL, TEXT], &[Some(1), Some(131)]), 160);
    }

    #[test]
    fn heap_size_matches_a_known_table() {
        // create table t as select i::bigint from generate_series(1,100000) i
        assert_eq!(heap_pages(100_000.0, uniform(32), 100), 443);
    }

    #[test]
    fn unique_bigint_index_matches_a_known_index() {
        let keys = BtreeKeys {
            groups: even_groups(200_000.0, 200_000.0, 16.0),
            null_rows: 0.0,
            uniform: true,
            separator: 16.0,
            dedup: true,
        };
        assert_eq!(btree_bytes(&keys), 551 * PAGE);
    }

    #[test]
    fn repeated_keys_are_smaller_only_with_deduplication() {
        let keys = BtreeKeys {
            groups: even_groups(200_000.0, 5.0, 16.0),
            null_rows: 0.0,
            uniform: true,
            separator: 16.0,
            dedup: true,
        };
        let without = BtreeKeys {
            dedup: false,
            ..keys.clone()
        };
        assert!(btree_bytes(&keys) * 3 < btree_bytes(&without) + PAGE * 10);
    }

    #[test]
    fn empty_index_is_one_page() {
        let keys = BtreeKeys {
            groups: even_groups(0.0, 0.0, 16.0),
            null_rows: 0.0,
            uniform: true,
            separator: 16.0,
            dedup: true,
        };
        assert_eq!(btree_bytes(&keys), PAGE);
    }

    #[test]
    fn null_bitmap_outgrows_the_header_padding_after_eight_columns() {
        // N=1, 8, 9 columns with all nulls results in tuple sizes 24, 24, 32.
        assert_eq!(heap_tuple(&[INT8; 1], &[None]), 24);
        assert_eq!(heap_tuple(&[INT8; 8], &[None; 8]), 24);
        assert_eq!(heap_tuple(&[INT8; 9], &[None; 9]), 32);
    }

    #[test]
    fn a_null_key_widens_the_index_entry_header() {
        // The header is 8 bytes, or 16 when any key is NULL.
        assert_eq!(index_tuple(&[INT8], &[Some(8)]), 16);
        assert_eq!(index_tuple(&[INT8], &[None]), 16);
        assert_eq!(index_tuple(&[INT8, INT8], &[Some(8), None]), 24);
    }

    #[test]
    fn wide_rows_take_at_least_one_page_each() {
        // Two 4080-byte rows with line pointers fill the 8168 usable bytes exactly.
        assert_eq!(heap_rows_per_page(uniform(4080), 100), 2.0);
        assert_eq!(heap_rows_per_page(uniform(4088), 100), 1.0);
        assert_eq!(heap_rows_per_page(uniform(10_000), 100), 1.0);
        assert_eq!(heap_rows_per_page(uniform(1000), 10), 1.0);
        assert_eq!(heap_pages(3.0, uniform(10_000), 100), 3);
    }

    #[test]
    fn fillfactor_reserves_space_and_is_clamped() {
        // Values outside 10 to 100 are clamped.
        let test_cases = vec![
            (100, 81.0),
            (70, 57.0),
            (50, 40.0),
            (10, 7.0),
            (0, 7.0),
            (150, 81.0),
        ];

        for (fillfactor, rows) in test_cases {
            assert_eq!(
                heap_rows_per_page(uniform(96), fillfactor),
                rows,
                "fillfactor {fillfactor}"
            );
        }
    }

    #[test]
    fn a_heap_page_holds_at_most_291_rows() {
        // Without the limit, 8-byte rows would give 8168 / 12 = 680.
        assert_eq!(heap_rows_per_page(uniform(24), 100), 291.0);
        assert_eq!(heap_rows_per_page(uniform(8), 100), 291.0);
    }

    #[test]
    fn tuple_size_detects_mixed_widths() {
        // Mixed widths lose half a row per page: (8168 - 48) / 100.
        assert!(TupleSize::of(&[]).is_none());
        assert_eq!(
            TupleSize::of(&[96, 96]),
            Some(TupleSize {
                avg: 96.0,
                uniform: true
            })
        );

        let mixed = TupleSize::of(&[48, 144]).unwrap();
        assert!(!mixed.uniform);
        assert_eq!(mixed.avg, 96.0);
        assert!((heap_rows_per_page(mixed, 100) - 81.2).abs() < 1e-9);
    }

    #[test]
    fn partly_filled_heap_pages_count_in_full() {
        // heap_pages rounds up fractional pages; 0 rows is 0 pages.
        assert_eq!(heap_pages(0.0, uniform(96), 100), 0);
        assert_eq!(heap_pages(81.0, uniform(96), 100), 1);
        assert_eq!(heap_pages(82.0, uniform(96), 100), 2);
    }

    #[test]
    fn a_small_row_stays_in_the_heap() {
        let row = stored_row(&[INT8], &[Some(8)]);
        assert_eq!((row.heap, row.toast), (32, 0.0));
    }

    #[test]
    fn a_wide_value_leaves_a_pointer() {
        // 24 + 8 + 18, aligned
        let row = stored_row(&[INT8, TEXT], &[Some(8), Some(20_000)]);
        assert_eq!((row.heap, row.toast), (56, toast_bytes_per_value(20_000)));
    }

    #[test]
    fn only_the_widest_value_moves_if_that_is_enough() {
        let row = stored_row(&[TEXT, TEXT], &[Some(1500), Some(1800)]);
        let heap = heap_tuple(&[TEXT, TEXT], &[Some(1500), Some(18)]);
        assert_eq!((row.heap, row.toast), (heap, toast_bytes_per_value(1800)));
    }

    #[test]
    fn fixed_width_values_never_move() {
        let row = stored_row(&[INT8; 300], &[Some(8); 300]);
        assert_eq!((row.heap, row.toast), (2424, 0.0));
    }

    #[test]
    fn even_groups_split() {
        let groups = even_groups(10.0, 4.0, 16.0);
        assert_eq!(groups.len(), 2);
        assert!((groups[0].count - 2.0).abs() < 1e-6);
        assert!((groups[0].keys - 2.0).abs() < 1e-6);
        assert!((groups[1].count - 3.0).abs() < 1e-6);
        assert!((groups[1].keys - 2.0).abs() < 1e-6);
    }

    #[test]
    fn even_groups_bounds() {
        assert!(even_groups(0.0, 5.0, 16.0).is_empty());

        let groups = even_groups(5.0, 100.0, 16.0);
        assert_eq!(groups.len(), 1);
        assert!((groups[0].count - 1.0).abs() < 1e-6);
        assert!((groups[0].keys - 5.0).abs() < 1e-6);
    }

    #[test]
    fn skewed_groups_totals() {
        let groups = skewed_groups(1000.0, 101.0, 16.0, &[600.0, 200.0], random_groups);
        let rows: f64 = groups.iter().map(|g| g.count * g.keys).sum();
        let keys: f64 = groups.iter().map(|g| g.keys).sum();

        assert!((rows - 1000.0).abs() < 1e-3);
        assert!((keys - 101.0).abs() < 1e-3);
    }

    #[test]
    fn skewed_groups_single_key() {
        let groups = skewed_groups(100.0, 1.0, 16.0, &[100.0], even_groups);
        let rows: f64 = groups.iter().map(|g| g.count * g.keys).sum();

        assert!((rows - 100.0).abs() < 1e-6);
    }

    #[test]
    fn random_groups_preserves_totals() {
        for (rows, distinct) in [(3e6, 2e6), (1e6, 1e5), (5e6, 1e5)] {
            let groups = random_groups(rows, distinct, 16.0);
            let total_keys: f64 = groups.iter().map(|g| g.keys).sum();
            let total_rows: f64 = groups.iter().map(|g| g.count * g.keys).sum();

            assert!((total_keys - distinct).abs() <= distinct * 1e-6);
            assert!((total_rows - rows).abs() <= rows * 1e-6);
        }
    }

    #[test]
    fn random_groups_mean_one() {
        let rows = 1e6;
        assert_eq!(
            random_groups(rows, rows, 16.0),
            vec![KeyGroup {
                count: 1.0,
                keys: rows,
                tuple: 16.0,
            }]
        );
    }

    #[test]
    fn random_groups_empty() {
        assert!(random_groups(0.0, 0.0, 16.0).is_empty());
    }
}
