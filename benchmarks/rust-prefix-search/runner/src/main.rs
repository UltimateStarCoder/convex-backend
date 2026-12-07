#![feature(coroutines, iter_from_coroutine)]
#![allow(dead_code)]
mod art;

use art::ART;
use std::collections::{BTreeMap, BTreeSet};
use std::hint::black_box;
use std::time::Instant;

type Tree = ART<Vec<u8>, u64>;
type Oracle = BTreeMap<Vec<u8>, u64>;
const ALL: usize = usize::MAX;
const HEADER: [u8; 5] = [0, 0, 0, 1, b's'];

#[cfg(feature = "alloc-count")]
mod counts {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    pub static ALLOCS: AtomicU64 = AtomicU64::new(0);
    pub struct Counted;
    unsafe impl GlobalAlloc for Counted {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            ALLOCS.fetch_add(1, Relaxed);
            unsafe { System.alloc(layout) }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            ALLOCS.fetch_add(1, Relaxed);
            unsafe { System.alloc_zeroed(layout) }
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
            ALLOCS.fetch_add(1, Relaxed);
            unsafe { System.realloc(p, l, new_size) }
        }
    }
    #[global_allocator]
    static GLOBAL: Counted = Counted;
}
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
    fn shuffle<T>(&mut self, a: &mut [T]) {
        for i in (1..a.len()).rev() {
            let j = self.below(i + 1);
            a.swap(i, j);
        }
    }
}
fn docs(holdout: bool) -> Vec<Vec<u8>> {
    let s = if holdout {
        include_str!("fixtures/holdout.txt")
    } else {
        include_str!("fixtures/train.txt")
    };
    s.lines()
        .map(|w| [&HEADER[..], w.as_bytes()].concat())
        .collect()
}
struct Data {
    tree: Tree,
    oracle: Oracle,
}
fn make_data(mut keys: Vec<Vec<u8>>, rng: &mut Rng) -> Data {
    rng.shuffle(&mut keys);
    let mut tree = Tree::new();
    let mut oracle = Oracle::new();
    for (v, k) in keys.into_iter().enumerate() {
        assert_eq!(tree.insert(k.clone(), v as u64), oracle.insert(k, v as u64));
    }
    Data { tree, oracle }
}
struct Case {
    name: &'static str,
    ds: usize,
    prefixes: Vec<Vec<u8>>,
    cap: usize,
}
fn sample_keys(
    rng: &mut Rng,
    keys: &[Vec<u8>],
    count: usize,
    lo: usize,
    hi: usize,
) -> Vec<Vec<u8>> {
    (0..count)
        .map(|_| {
            let key = &keys[rng.below(keys.len())];
            let length = (HEADER.len() + lo + rng.below(hi - lo + 1)).min(key.len());
            key[..length].to_vec()
        })
        .collect()
}
fn workloads(holdout: bool) -> (Vec<Data>, Vec<Case>) {
    let mut rng = Rng(if holdout {
        0x53ddfa184785
    } else {
        0xfa78288441be
    });
    let words = docs(holdout);
    let typeahead = sample_keys(&mut rng, &words, 48, 1, 3);
    let broad = sample_keys(&mut rng, &words, 24, 1, 2);
    let narrow = sample_keys(&mut rng, &words, 48, 3, 5);
    let exact = (0..32)
        .map(|_| words[rng.below(words.len())].clone())
        .collect();
    let miss = (0..32)
        .map(|i| {
            let mut k = words[rng.below(words.len())].clone();
            if i % 2 == 0 {
                k.truncate(HEADER.len());
            }
            k.push(255);
            k
        })
        .collect();
    let mut data = vec![make_data(words, &mut rng)];
    let mut cases = vec![
        Case {
            name: "docs_typeahead_8",
            ds: 0,
            prefixes: typeahead,
            cap: 8,
        },
        Case {
            name: "docs_broad_65",
            ds: 0,
            prefixes: broad.clone(),
            cap: 65,
        },
        Case {
            name: "docs_broad_full",
            ds: 0,
            prefixes: broad,
            cap: ALL,
        },
        Case {
            name: "docs_narrow_full",
            ds: 0,
            prefixes: narrow,
            cap: ALL,
        },
        Case {
            name: "docs_hit_1",
            ds: 0,
            prefixes: exact,
            cap: 1,
        },
        Case {
            name: "docs_miss",
            ds: 0,
            prefixes: miss,
            cap: 65,
        },
    ];
    for layout in 1..=3 {
        let mut keys = BTreeSet::new();
        let mut prefixes = Vec::new();
        let groups = 24 + rng.below(8);
        for group in 0..groups {
            let mut p = HEADER.to_vec();
            p.extend([layout as u8, group as u8]);
            prefixes.push(p.clone());
            match layout {
                1 => {
                    let alphabet = [0u8, 7, 128, 255];
                    for _ in 0..310 {
                        let mut k = p.clone();
                        for _ in 0..7 {
                            k.push(alphabet[rng.below(4)]);
                        }
                        keys.insert(k);
                    }
                }
                2 => {
                    let counts = [3usize, 11, 36, 89];
                    for i in 0..4u8 {
                        for j in 0..counts[i as usize] {
                            for k in 0..(3 + rng.below(7)) {
                                let mut key = p.clone();
                                key.extend([i, (j * 73) as u8, (k * 79) as u8]);
                                keys.insert(key);
                            }
                        }
                    }
                }
                3 => {
                    let fanout = 175 + rng.below(82);
                    for j in 0..fanout {
                        let mut key = p.clone();
                        key.extend([(j * 73) as u8, 99]);
                        keys.insert(key);
                    }
                }
                _ => unreachable!(),
            }
        }
        rng.shuffle(&mut prefixes);
        let (limited, full, cap) = match layout {
            1 => ("sparse_8", "sparse_full", 8),
            2 => ("mixed_65", "mixed_full", 65),
            _ => ("dense_8", "dense_full", 8),
        };
        data.push(make_data(keys.into_iter().collect(), &mut rng));
        cases.push(Case {
            name: limited,
            ds: layout,
            prefixes: prefixes.clone(),
            cap,
        });
        cases.push(Case {
            name: full,
            ds: layout,
            prefixes,
            cap: ALL,
        });
    }
    (data, cases)
}

// Collect both the complete key bytes and associated value in iterator order.
fn reference(oracle: &Oracle, prefix: &[u8], cap: usize) -> Vec<(Vec<u8>, u64)> {
    oracle
        .range(prefix.to_vec()..)
        .take_while(|(k, _)| k.starts_with(prefix))
        .take(cap)
        .map(|(k, v)| (k.clone(), *v))
        .collect()
}
struct Checks {
    scans: u64,
    pairs: u64,
    mutations: u64,
}
impl Checks {
    fn new() -> Self {
        Self {
            scans: 0,
            pairs: 0,
            mutations: 0,
        }
    }
    fn verify(&mut self, tree: &Tree, oracle: &Oracle, p: &[u8], caps: &[usize]) {
        let expected = reference(oracle, p, *caps.iter().max().unwrap());
        for &cap in caps {
            let actual: Vec<_> = tree
                .iter_prefix(p)
                .take(cap)
                .map(|(v, k)| (k, *v))
                .collect();
            assert_eq!(
                actual.as_slice(),
                &expected[..expected.len().min(cap)],
                "prefix {p:?}, cap {cap}"
            );
            self.scans += 1;
            self.pairs += actual.len() as u64;
        }
    }
    fn insert(&mut self, t: &mut Tree, m: &mut Oracle, k: Vec<u8>, v: u64) {
        assert_eq!(t.insert(k.clone(), v), m.insert(k, v));
        self.mutations += 1;
    }
    fn remove(&mut self, t: &mut Tree, m: &mut Oracle, k: &[u8]) {
        assert_eq!(t.remove(k), m.remove(k));
        self.mutations += 1;
    }
}
fn correctness(holdout: bool, dataset: &[Data], cases: &[Case]) {
    let mut checks = Checks::new();
    let caps = [0, 1, 8, 16, 64, 65, ALL];
    let mut rng = Rng(if holdout { 0xfcef45892457 } else { 0x28ef41849 });
    let (mut t, mut m) = (Tree::new(), Oracle::new());
    checks.verify(&t, &m, &[], &caps);
    let stem = vec![0, 255, 0, 35];
    for key in [
        Vec::new(),
        stem[..1].to_vec(),
        stem.clone(),
        vec![0, 255, 0, 34, 0],
    ] {
        checks.insert(&mut t, &mut m, key, rng.next());
    }
    let mut transitions: Vec<_> = (0..=255u8).collect();
    rng.shuffle(&mut transitions);
    for adding in [true, false] {
        if !adding {
            rng.shuffle(&mut transitions);
        }
        for (i, &b) in transitions.iter().enumerate() {
            let key = [stem.as_slice(), &[b, 0, 255]].concat();
            if adding {
                checks.insert(&mut t, &mut m, key, rng.next());
            } else {
                checks.remove(&mut t, &mut m, &key);
            }
            let size = if adding { i + 1 } else { 255 - i };
            if [0, 1, 2, 3, 4, 5, 15, 16, 17, 47, 48, 49, 255, 256].contains(&size) {
                for len in 0..=stem.len() {
                    checks.verify(&t, &m, &stem[..len], &caps);
                }
                for target in [0, 127, 255] {
                    let mut p = stem.clone();
                    p.push(target);
                    checks.verify(&t, &m, &p, &caps);
                }
            }
        }
    }
    let mut pool = vec![
        vec![],
        vec![0],
        vec![255],
        vec![1, 2, 3],
        vec![1, 2],
        vec![1, 2, 3, 4],
    ];
    for i in 0..700u16 {
        let mut k = if i % 2 == 0 {
            vec![42; 30]
        } else {
            vec![0, 255]
        };
        if i % 3 == 0 {
            k.extend([0, 0, 0]);
        }
        for _ in 0..(1 + rng.below(10)) {
            k.push(rng.next() as u8);
        }
        pool.push(k);
    }
    let mut saved = None;
    for i in 0..2500 {
        let k = &pool[rng.below(pool.len())];
        if i % 10 < 6 {
            checks.insert(&mut t, &mut m, k.clone(), rng.next());
        } else {
            checks.remove(&mut t, &mut m, k);
        }
        if i % 109 == 0 {
            checks.verify(&t, &m, &[], &caps);
            for _ in 0..20 {
                let sample = &pool[rng.below(pool.len())];
                let len = rng.below(sample.len() + 1);
                checks.verify(&t, &m, &sample[..len], &caps);
            }
            if let Some((st, sm)) = &saved {
                checks.verify(st, sm, &[], &caps);
            }
            saved = Some((t.clone(), m.clone()));
        }
    }
    for (i, d) in dataset.iter().enumerate() {
        checks.verify(&d.tree, &d.oracle, &[], &caps);
        for c in cases.iter().filter(|c| c.ds == i) {
            for p in &c.prefixes {
                checks.verify(&d.tree, &d.oracle, p, &caps);
            }
        }
    }
    println!(
        "{{\"status\":\"ok\",\"scans\":{},\"pairs\":{},\"mutations\":{}}}",
        checks.scans, checks.pairs, checks.mutations
    );
}
#[inline(never)]
fn scan_batch(t: &Tree, c: &Case) -> (u64, u64) {
    let mut checksum = 0u64;
    let mut matches = 0u64;
    for prefix in &c.prefixes {
        for (value, key) in t.iter_prefix(black_box(prefix)).take(c.cap) {
            let key = black_box(key.as_slice());
            let mixed =
                *value ^ (key.len() as u64).rotate_left(31) ^ (*key.last().unwrap_or(&0) as u64);
            checksum = checksum.rotate_left(7).wrapping_add(mixed);
            matches += 1;
        }
    }
    black_box((matches, checksum))
}
fn time_loop(t: &Tree, c: &Case, count: usize) -> f64 {
    let start = Instant::now();
    for _ in 0..count {
        black_box(scan_batch(t, c));
    }
    start.elapsed().as_secs_f64() * 1e9
}
fn measure(t: &Tree, c: &Case, samples: usize, alloc: bool) {
    let (matched, checksum) = scan_batch(t, c);
    let mut times = vec![];
    let mut rounds = 1usize;
    let allocations;
    if alloc {
        #[cfg(feature = "alloc-count")]
        {
            let start = counts::ALLOCS.load(std::sync::atomic::Ordering::Relaxed);
            assert_eq!(scan_batch(t, c), (matched, checksum));
            let calls = counts::ALLOCS.load(std::sync::atomic::Ordering::Relaxed) - start;
            allocations = format!("{:.6}", calls as f64 / c.prefixes.len() as f64);
        }
        #[cfg(not(feature = "alloc-count"))]
        panic!("build with --features alloc-count for alloc mode");
    } else {
        allocations = String::from("null");
        assert!(
            !cfg!(feature = "alloc-count"),
            "timing requires a counter-free build"
        );
        loop {
            let elapsed = time_loop(t, c, rounds);
            if elapsed >= 8_000_000.0 {
                break;
            }
            rounds *= ((10_000_000.0 / elapsed).ceil() as usize).clamp(2, 8);
        }
        for _ in 0..samples {
            times.push(time_loop(t, c, rounds) / (rounds * c.prefixes.len()) as f64);
        }
    }
    println!(
        "{{\"case\":\"{}\",\"cap\":{},\"queries\":{},\"rounds\":{},\"ns_per_query\":{:?},\"matches\":{},\"checksum\":\"{:016x}\",\"allocations_per_query\":{}}}",
        c.name,
        if c.cap == ALL {
            "null".to_owned()
        } else {
            c.cap.to_string()
        },
        c.prefixes.len(),
        rounds,
        times,
        matched,
        checksum,
        allocations
    );
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert!(
        args.len() >= 3,
        "usage: prefix-runner <check|bench|alloc> <train|holdout> [samples]"
    );
    let holdout = match args[2].as_str() {
        "train" => false,
        "holdout" => true,
        _ => panic!("unknown suite"),
    };
    let (data, cases) = workloads(holdout);
    match args[1].as_str() {
        "check" => correctness(holdout, &data, &cases),
        mode @ ("bench" | "alloc") => {
            let samples = args
                .get(3)
                .map(|n| n.parse::<usize>().unwrap())
                .unwrap_or(5);
            for c in &cases {
                measure(&data[c.ds].tree, c, samples, mode == "alloc");
            }
        }
        _ => panic!("unknown mode"),
    }
}
