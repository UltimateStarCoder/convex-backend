#![feature(iter_from_coroutine, coroutines, stmt_expr_attributes)]
#![allow(dead_code, private_interfaces)]
use std::ops::{Bound, RangeBounds};
#[cfg(not(feature = "count_allocations"))]
use std::{hint::black_box, time::Instant};
#[cfg(feature = "count_allocations")]
mod allocations {
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    };
    pub struct Counting;
    static ENABLED: AtomicBool = AtomicBool::new(false);
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static BYTES: AtomicUsize = AtomicUsize::new(0);
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            if ENABLED.load(Relaxed) {
                CALLS.fetch_add(1, Relaxed);
                BYTES.fetch_add(l.size(), Relaxed);
            }
            unsafe { System.alloc(l) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            if ENABLED.load(Relaxed) {
                CALLS.fetch_add(1, Relaxed);
                BYTES.fetch_add(n, Relaxed);
            }
            unsafe { System.realloc(p, l, n) }
        }
    }
    pub fn count<T>(f: impl FnOnce() -> T) -> (T, usize, usize) {
        BYTES.store(0, Relaxed);
        CALLS.store(0, Relaxed);
        ENABLED.store(true, Relaxed);
        let v = f();
        ENABLED.store(false, Relaxed);
        (v, CALLS.load(Relaxed), BYTES.load(Relaxed))
    }
}
#[cfg(feature = "count_allocations")]
#[global_allocator]
static ALLOC: allocations::Counting = allocations::Counting;
use bytes::Bytes;
use imbl::OrdMap;
use itertools::Itertools;
pub mod index {
    use std::{borrow::Borrow, ops::Deref};
    #[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
    pub struct IndexKeyBytes(pub Vec<u8>);
    impl Deref for IndexKeyBytes {
        type Target = Vec<u8>;
        fn deref(&self) -> &Vec<u8> {
            &self.0
        }
    }
    impl Borrow<[u8]> for IndexKeyBytes {
        fn borrow(&self) -> &[u8] {
            self
        }
    }
}
pub mod query {
    use super::index::IndexKeyBytes;
    use itertools::Either;
    #[derive(Copy, Clone, Debug, Eq, PartialEq)]
    pub enum Order {
        Asc,
        Desc,
    }
    #[derive(Clone, Debug, Eq, PartialEq)]
    pub enum CursorPosition {
        After(IndexKeyBytes),
        End,
    }
    include!("order.rs");
}
mod interval;
use index::IndexKeyBytes;
use interval::{End, EndRef, Interval, IntervalRef, IntervalSet, StartIncluded};
use query::{CursorPosition, Order};
type IndexId = usize;
type Timestamp = u64;
#[derive(Clone, Debug, Eq, PartialEq)]
struct PackedDocument {
    buf: Bytes,
    id: [u8; 40],
    size: usize,
}
#[derive(Clone, Debug)]
struct IndexDocuments {
    docs: OrdMap<IndexKeyBytes, (u64, PackedDocument)>,
    interval_set: IntervalSet,
}
#[derive(Debug, Clone, Eq, PartialEq)]
enum DatabaseIndexSnapshotCacheResult {
    Document(IndexKeyBytes, Timestamp, PackedDocument),
    CacheMiss(Interval),
}

struct Cache {
    documents: OrdMap<IndexId, IndexDocuments>,
}
include!("methods.rs");
include!("mock.rs");
struct Fixture {
    cache: Cache,
    disk: Arc<[(IndexKeyBytes, u64, PackedDocument)]>,
    reader: Arc<Reader>,
    interval: Interval,
}
#[derive(Debug, Eq, PartialEq)]
struct Page {
    rows: Vec<(IndexKeyBytes, u64, PackedDocument)>,
    population: Vec<(u64, PackedDocument)>,
    misses: Vec<Interval>,
    cursor: Option<CursorPosition>,
    has_misses: bool,
}
fn consume(
    f: &Fixture,
    items: Vec<DatabaseIndexSnapshotCacheResult>,
    max: usize,
    order: Order,
) -> Page {
    let has_misses = items
        .iter()
        .any(|r| matches!(r, DatabaseIndexSnapshotCacheResult::CacheMiss(_)));
    let mut p = Page {
        rows: vec![],
        population: vec![],
        misses: vec![],
        cursor: Some(CursorPosition::End),
        has_misses,
    };
    for it in items {
        match it {
            DatabaseIndexSnapshotCacheResult::Document(k, t, d) => p.rows.push((k, t, d)),
            DatabaseIndexSnapshotCacheResult::CacheMiss(i) => {
                let range = f
                    .disk
                    .partition_point(|v| v.0.as_slice() < i.start.as_ref())
                    ..f.disk.partition_point(|v| i.end.greater_than(&v.0));
                for (k, t, d) in order
                    .apply(f.disk[range.start.min(range.end)..range.end].iter())
                    .take(max)
                {
                    p.population.push((*t, d.clone()));
                    p.rows.push((k.clone(), *t, d.clone()));
                }
                p.misses.push(i);
            }
        }
        if p.rows.len() >= max {
            p.cursor = p.rows.last().map(|r| CursorPosition::After(r.0.clone()));
            break;
        }
    }
    p
}
fn set(ranges: &[(usize, usize)], width: usize, unbounded: bool) -> IntervalSet {
    if unbounded && ranges == [(0, usize::MAX)] {
        return IntervalSet::All;
    }
    IntervalSet::Intervals(
        ranges
            .iter()
            .map(|&(a, b)| {
                (
                    StartIncluded(key(a, width).0.into()),
                    if b == usize::MAX {
                        End::Unbounded
                    } else {
                        End::Excluded(key(b, width).0.into())
                    },
                )
            })
            .collect(),
    )
}
fn key(n: usize, width: usize) -> IndexKeyBytes {
    let mut k = vec![0x33; width];
    let pos = width - 8;
    k[pos..].copy_from_slice(&(n as u64).to_be_bytes());
    IndexKeyBytes(k)
}
fn span(low: usize, end: usize, w: usize) -> Interval {
    Interval {
        start: StartIncluded(key(low, w).0.into()),
        end: if end == usize::MAX {
            End::Unbounded
        } else {
            End::Excluded(key(end, w).0.into())
        },
    }
}
fn fixture(
    n: usize,
    w: usize,
    payload: usize,
    ranges: &[(usize, usize)],
    req: (usize, usize),
    track: bool,
    all: bool,
) -> Fixture {
    let disk: Vec<_> = (0..n)
        .map(|i| {
            let mut buf = vec![0; payload];
            buf[0] = (i % 239) as u8;
            (
                key(i, w),
                i as u64 + 10,
                PackedDocument {
                    buf: Bytes::from(buf),
                    id: [i as u8; 40],
                    size: payload,
                },
            )
        })
        .collect();
    let docs = disk
        .iter()
        .filter(|(k, ..)| {
            let i = u64::from_be_bytes(k[k.len() - 8..].try_into().unwrap()) as usize;
            ranges.iter().any(|&(a, b)| a <= i && i < b)
        })
        .map(|(k, t, d)| (k.clone(), (*t, d.clone())))
        .collect();
    let documents = if track {
        [(
            0usize,
            IndexDocuments {
                docs,
                interval_set: set(ranges, w, all),
            },
        )]
        .into_iter()
        .collect()
    } else {
        OrdMap::new()
    };
    let disk: Arc<[_]> = disk.into();
    let reader = Arc::new(Reader {
        disk: disk.clone(),
        requests: RefCell::default(),
    });
    Fixture {
        cache: Cache { documents },
        disk,
        reader,
        interval: span(req.0, req.1, w),
    }
}
fn items(
    f: &Fixture,
    plan: &str,
    max: usize,
    order: Order,
) -> Vec<DatabaseIndexSnapshotCacheResult> {
    let c = &f.cache;
    let i = &f.interval;
    match plan {
        "baseline" => c.baseline(0, i, order),
        "proposed" => c.proposed(0, i, order, max),
        _ => panic!("unknown implementation"),
    }
}
fn check(plan: &str, hold: bool) {
    let mut seed = if hold { 0x3dd492cab2u64 } else { 0x18fc664929 };
    let mut rng = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize
    };
    let mut cases = 0;
    let mut rows = 0;
    for j in 0..if hold { 134 } else { 71 } {
        let n = rng() % 115 + 2;
        let w = 8 + (rng() % 90);
        let mut a = 0;
        let mut rs = vec![];
        while a < n {
            a += rng() % 10;
            let b = (a + 1 + rng() % 11).min(n);
            if a < b {
                rs.push((a, b));
            }
            a = b + 1 + rng() % 4;
        }
        if j % 10 == 0 {
            rs = vec![(0, usize::MAX)];
        } else if j % 10 == 1 {
            rs = vec![];
        } else if j % 10 == 2 {
            rs = vec![(n + 1, usize::MAX)];
        }
        let mut f = fixture(
            n,
            w,
            1 + rng() % 150,
            &rs,
            (0, usize::MAX),
            j % 13 != 0,
            j % 2 == 0,
        );
        for _ in 0..15 {
            let a = rng() % (n + 5);
            let b = match rng() % 5 {
                0 => usize::MAX,
                1 => a,
                2 => a.saturating_sub(1 + rng() % 9),
                _ => a + rng() % (n + 1),
            };
            f.interval = span(a, b, w);
            for ord in [Order::Asc, Order::Desc] {
                for cap in [0, 1, 2, 5, 17, 100, usize::MAX] {
                    if cap == usize::MAX {
                        assert_eq!(
                            items(&f, "baseline", cap, ord),
                            items(&f, plan, cap, ord),
                            "unbounded plan {cases}"
                        );
                    }
                    let b = consume(&f, items(&f, "baseline", cap, ord), cap, ord);
                    let c = consume(&f, items(&f, plan, cap, ord), cap, ord);
                    let bp = consume_actual(&f, items(&f, "baseline", cap, ord), cap, ord);
                    let cp = consume_actual(&f, items(&f, plan, cap, ord), cap, ord);
                    assert_eq!(b, bp, "reference consumer case {cases} cap {cap}");
                    assert_eq!(bp, cp, "production consumer case {cases} cap {cap}");
                    assert_eq!(b, c, "case {cases}, max {cap} ord {ord:?}");
                    cases += 1;
                    rows += b.rows.len();
                    if let Some(cur) = b.cursor {
                        let read = f.interval.split(cur.clone(), ord);
                        assert_eq!(read, f.interval.split(c.cursor.unwrap(), ord));
                    }
                }
            }
        }
    }
    println!("check {cases} {rows}");
}
fn bench(plan: &str, hold: bool, reps: usize) {
    #[cfg(feature = "count_allocations")]
    let _ = reps;
    let n = if hold { 3072 } else { 2048 };
    // Uses encoded-key sizes typical of compound indexes; full fixture payload is below the production 16 MiB maximum.
    struct S(
        &'static str,
        usize,
        Order,
        usize,
        usize,
        Vec<(usize, usize)>,
        (usize, usize),
        bool,
    );
    let all = vec![(0, usize::MAX)];
    let scenarios = [
        S(
            "first_after_full_scan",
            1,
            Order::Asc,
            44,
            192,
            all.clone(),
            (0, usize::MAX),
            true,
        ),
        S(
            "descending_bounded_page",
            17,
            Order::Desc,
            83,
            256,
            all.clone(),
            (n / 8, 7 * n / 8),
            true,
        ),
        S(
            "limited_prefix_partial",
            1,
            Order::Asc,
            26,
            448,
            vec![(0, if hold { 137 } else { 100 })],
            (0, usize::MAX),
            true,
        ),
        S(
            "fragmented_page",
            100,
            Order::Desc,
            57,
            128,
            vec![(n / 8, n / 3), (n / 3 + 2, n / 2), (n / 2 + 2, n - 20)],
            (n / 8, n - 21),
            true,
        ),
        S(
            "warm_default_page",
            100,
            Order::Asc,
            40,
            64,
            all.clone(),
            (0, usize::MAX),
            true,
        ),
        S(
            "full_drain",
            usize::MAX,
            Order::Desc,
            48,
            384,
            all.clone(),
            (0, usize::MAX),
            true,
        ),
        S(
            "single_hit",
            2,
            Order::Asc,
            24,
            96,
            all.clone(),
            (n / 2, n / 2 + 1),
            true,
        ),
        S(
            "cold_miss",
            16,
            Order::Asc,
            48,
            128,
            vec![],
            (0, usize::MAX),
            false,
        ),
        S(
            "narrow_default_page",
            100,
            Order::Asc,
            56,
            88,
            all.clone(),
            (n / 3, n / 3 + 44),
            true,
        ),
        S(
            "fragmented_miss_first",
            32,
            Order::Asc,
            52,
            144,
            vec![
                (n / 4, n / 3),
                (n / 2, 3 * n / 4),
                (4 * n / 5, n - 20),
                (n - 14, n - 4),
            ],
            (0, n - 10),
            true,
        ),
    ];
    for S(name, cap, ord, w, size, rs, req, track) in scenarios {
        let mut f = fixture(n, w, size, &rs, req, track, true);
        if name == "single_hit" {
            f.interval = Interval::singleton(key(n / 2, w).0.into());
        }
        let planned = items(&f, plan, cap, ord);
        let materialized = planned
            .iter()
            .filter(|i| matches!(i, DatabaseIndexSnapshotCacheResult::Document(..)))
            .count();
        let p = consume_actual(&f, planned, cap, ord);
        let r = p.rows.len();
        #[cfg(not(feature = "count_allocations"))]
        let loops = if cap == usize::MAX {
            reps / 5 + 1
        } else if matches!(name, "cold_miss" | "single_hit" | "narrow_default_page") {
            reps * 10
        } else {
            reps
        };
        #[cfg(feature = "count_allocations")]
        {
            let (p, allocations, bytes) =
                allocations::count(|| consume_actual(&f, items(&f, plan, cap, ord), cap, ord));
            std::hint::black_box(p);
            println!("{name} {allocations} {bytes} {materialized} {r}");
            continue;
        }
        #[cfg(not(feature = "count_allocations"))]
        {
            let t = Instant::now();
            let mut count = 0;
            for _ in 0..loops {
                let p = consume_actual(
                    black_box(&f),
                    items(black_box(&f), plan, cap, ord),
                    cap,
                    ord,
                );
                count += black_box(&p).rows.len();
            }
            println!(
                "{name} {} {materialized} {r} {count}",
                t.elapsed().as_nanos() / loops as u128
            );
        }
    }
}
fn main() {
    std::panic::set_hook(Box::new(|info| {
        if !info.to_string().contains("should be at least one result") {
            eprintln!("{info}");
        }
    }));
    let args: Vec<_> = std::env::args().collect();
    if args[1] == "check" {
        check(&args[2], args.get(3).map_or(false, |s| s == "hold"));
    } else {
        bench(
            &args[2],
            args[3] == "hold",
            args.get(4).map_or(30, |s| s.parse().unwrap()),
        );
    }
}
