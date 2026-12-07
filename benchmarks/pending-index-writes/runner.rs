#![allow(unexpected_cfgs)]
use common::{
    bootstrap_model::index::{
        INDEX_TABLE, IndexMetadata, TabletIndexMetadata, database_index::IndexedFields,
    },
    document::{CreationTime, DocumentUpdate, PackedDocument, ResolvedDocument},
    index::IndexKeyBytes,
    interval::Interval,
    types::{
        DatabaseIndexUpdate, DatabaseIndexValue, GenericIndexName, IndexId, Timestamp,
        WriteTimestamp,
    },
};
use imbl::OrdMap;
use indexing::index_registry::IndexRegistry;
use std::{
    collections::{BTreeMap, BTreeSet},
    hint::black_box,
    time::Instant,
};
use value::{
    ConvexObject, ConvexValue, DeveloperDocumentId, FieldName, FieldPath, InternalId,
    ResolvedDocumentId, TableMapping, TableNamespace, TableNumber, TabletId,
};

macro_rules! stage {
    () => {
        struct TransactionIndex {
            index_registry: IndexRegistry,
            index_registry_updated: bool,
            database_index_updates: OrdMap<IndexId, TransactionIndexMap>,
            text_index_updates: OrdMap<IndexId, Vec<DocumentUpdate>>,
        }
        impl TransactionIndex {
            fn new(registry: IndexRegistry) -> Self {
                Self {
                    index_registry: registry,
                    index_registry_updated: false,
                    database_index_updates: OrdMap::new(),
                    text_index_updates: OrdMap::new(),
                }
            }
        }
        pub(super) fn run(
            registry: &IndexRegistry,
            inputs: Vec<Input>,
            detail: bool,
            skip: usize,
            check: bool,
        ) -> Measurement {
            let mut tx = TransactionIndex::new(registry.clone());
            let mut operations = inputs.into_iter();
            for (old, new) in operations.by_ref().take(skip) {
                black_box(tx.finish_update(old, new));
            }
            let count = operations.len();
            // Inputs are prebuilt and dropped by finish_update. Use the always-live
            // counters below to measure the isolated overlay after all inputs drop.
            let at_start = alloc::snapshot();
            let mut returned_updates = check.then(Vec::new);
            let cpu_start = process_cpu_ns();
            let time = Instant::now();
            for (old, new) in operations.by_ref() {
                let updates = tx.finish_update(old, new);
                if let Some(trace) = &mut returned_updates {
                    trace.push(updates);
                } else {
                    black_box(updates);
                }
            }
            let elapsed = time.elapsed().as_nanos();
            let cpu_ns = process_cpu_ns() - cpu_start;
            let after = alloc::snapshot();
            let mut m = Measurement {
                trace: check.then(Vec::new),
                returned_updates,
                count,
                elapsed,
                cpu_ns,
                calls: after.0 - at_start.0,
                allocated: after.1 - at_start.1,
                ..Default::default()
            };
            if detail {
                let mut backing = BTreeSet::new();
                for (id, map) in &tx.database_index_updates {
                    if check {
                        assert_eq!(map.range(&Interval::all()).count(), map.inner.len());
                    }
                    for (key, entry) in &map.inner {
                        m.keys += 1;
                        if let Some(d) = entry {
                            m.docs += 1;
                            let bytes = d.value().as_bytes();
                            if backing.insert((bytes.as_ptr(), bytes.len())) {
                                m.unique += 1;
                                m.buffer_bytes += bytes.len();
                            }
                            // Compare the exact bytes and key order of every overlay entry.
                            if let Some(trace) = &mut m.trace {
                                trace.push((
                                    format!("{id:?}"),
                                    key.clone(),
                                    Some((d.id(), d.size(), bytes.to_vec())),
                                ));
                            }
                        } else if let Some(trace) = &mut m.trace {
                            trace.push((format!("{id:?}"), key.clone(), None));
                        }
                    }
                }
            }
            let live_before_drop = alloc::snapshot().2;
            drop(tx.database_index_updates);
            let live_after_drop = alloc::snapshot().2;
            // Dropping just the overlay maps leaves input fixtures, index registry,
            // tracing output and every other benchmark allocation in place.
            m.retained = live_before_drop - live_after_drop;
            m
        }
    };
}
mod baseline {
    use super::*;
    stage!(); /* UPSTREAM_MODULE */
}
mod candidate {
    use super::*;
    stage!(); /* CANDIDATE_MODULE */
}

#[cfg(overlay_alloc)]
mod alloc {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static BYTES: AtomicUsize = AtomicUsize::new(0);
    static LIVE: AtomicUsize = AtomicUsize::new(0);
    struct Counter;
    unsafe impl GlobalAlloc for Counter {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let p = unsafe { System.alloc(l) };
            if !p.is_null() {
                CALLS.fetch_add(1, Relaxed);
                BYTES.fetch_add(l.size(), Relaxed);
                LIVE.fetch_add(l.size(), Relaxed);
            }
            p
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            LIVE.fetch_sub(l.size(), Relaxed);
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            let q = unsafe { System.realloc(p, l, n) };
            if !q.is_null() {
                CALLS.fetch_add(1, Relaxed);
                BYTES.fetch_add(n, Relaxed);
                LIVE.fetch_sub(l.size(), Relaxed);
                LIVE.fetch_add(n, Relaxed);
            }
            q
        }
    }
    #[global_allocator]
    static A: Counter = Counter;
    pub(super) fn snapshot() -> (usize, usize, usize) {
        (CALLS.load(Relaxed), BYTES.load(Relaxed), LIVE.load(Relaxed))
    }
}
#[cfg(not(overlay_alloc))]
mod alloc {
    pub(super) fn snapshot() -> (usize, usize, usize) {
        (0, 0, 0)
    }
}

type Input = (
    Option<(ResolvedDocument, WriteTimestamp)>,
    Option<ResolvedDocument>,
);
type Entry = (
    String,
    Vec<u8>,
    Option<(ResolvedDocumentId, usize, Vec<u8>)>,
);
#[derive(Default)]
struct Measurement {
    count: usize,
    elapsed: u128,
    cpu_ns: u128,
    calls: usize,
    allocated: usize,
    retained: usize,
    keys: usize,
    docs: usize,
    unique: usize,
    buffer_bytes: usize,
    trace: Option<Vec<Entry>>,
    returned_updates: Option<Vec<Vec<DatabaseIndexUpdate>>>,
}
fn process_cpu_ns() -> u128 {
    // POSIX defines CLOCKS_PER_SEC for clock() as one million.
    unsafe extern "C" { fn clock() -> std::ffi::c_long; }
    let ticks = unsafe { clock() };
    assert!(ticks >= 0);
    (ticks as u128) * 1_000
}
fn internal(n: u128) -> InternalId {
    n.to_be_bytes().into()
}
fn doc_id(table: TabletId, n: u32, i: usize) -> ResolvedDocumentId {
    ResolvedDocumentId::new(
        table,
        DeveloperDocumentId::new(TableNumber::try_from(n).unwrap(), internal(i as u128 + 10)),
    )
}
fn registry(n: usize) -> anyhow::Result<(IndexRegistry, TabletId)> {
    let meta = TabletId(internal(1));
    let table = TabletId(internal(2));
    let mut mapping = TableMapping::new();
    mapping.insert(
        meta,
        TableNamespace::Global,
        1000u32.try_into()?,
        INDEX_TABLE.clone(),
    );
    mapping.insert(
        table,
        TableNamespace::Global,
        1001u32.try_into()?,
        "messages".parse()?,
    );
    let mut defs: Vec<TabletIndexMetadata> = vec![IndexMetadata::new_enabled(
        GenericIndexName::by_id(meta),
        IndexedFields::by_id(),
    )];
    for i in 0..n {
        let (name, fields) = match i {
            0 => (GenericIndexName::by_id(table), IndexedFields::by_id()),
            1 => (
                GenericIndexName::by_creation_time(table),
                IndexedFields::creation_time(),
            ),
            _ => {
                let path: FieldPath = format!("f{}", (i - 2) % 4).parse()?;
                let fields = if i % 3 == 0 {
                    vec![path, "category".parse()?]
                } else {
                    vec![path]
                };
                (
                    GenericIndexName::new(
                        table,
                        common::types::IndexDescriptor::new(format!("by_field_{i}"))?,
                    )?,
                    fields.try_into()?,
                )
            }
        };
        defs.push(IndexMetadata::new_enabled(name, fields));
    }
    let docs = defs
        .into_iter()
        .enumerate()
        .map(|(i, m)| {
            ResolvedDocument::new(
                doc_id(meta, 1000, i),
                CreationTime::try_from(1.0)?,
                m.try_into()?,
            )
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok((IndexRegistry::bootstrap(&mapping, docs.into_iter())?, table))
}
fn doc(table: TabletId, id: usize, version: usize, kind: &str) -> ResolvedDocument {
    let mut map = BTreeMap::<FieldName, ConvexValue>::new();
    let mut add = |k: &str, v| {
        map.insert(k.parse().unwrap(), v);
    };
    add(
        "category",
        format!("category-{}", id % 9).try_into().unwrap(),
    );
    for i in 0..4 {
        add(
            &format!("f{i}"),
            ConvexValue::Int64(((id + version * (i + 1)) % 19) as i64),
        );
    }
    add(
        "body",
        format!("Message {id} revision {version} with ordinary text content")
            .try_into()
            .unwrap(),
    );
    if kind == "wide" {
        for i in 0..31 {
            add(
                &format!("detail_{i}"),
                format!("property {i} of message {id} at revision {version}")
                    .try_into()
                    .unwrap(),
            );
        }
    }
    if kind == "binary" {
        add(
            "blob",
            ConvexValue::try_from(vec![id.wrapping_add(version) as u8; 8192]).unwrap(),
        );
    }
    if kind == "nested" {
        let mut v = Vec::<ConvexValue>::new();
        for j in 0..12 {
            let kv = [
                (
                    "tag".parse::<FieldName>().unwrap(),
                    format!("category {j}").try_into().unwrap(),
                ),
                ("active".parse().unwrap(), ConvexValue::Boolean(j % 2 == 0)),
            ];
            let o: ConvexObject = kv
                .into_iter()
                .collect::<BTreeMap<_, _>>()
                .try_into()
                .unwrap();
            v.push(o.into());
        }
        add("siblings", ConvexValue::try_from(v).unwrap());
    }
    ResolvedDocument::new(
        doc_id(table, 1001, id),
        CreationTime::try_from(1.0 + id as f64).unwrap(),
        map.try_into().unwrap(),
    )
    .unwrap()
}
fn inputs(table: TabletId, kind: &str, op: &str, n: usize, seed: usize) -> (Vec<Input>, usize) {
    let mut result = Vec::new();
    let ts = WriteTimestamp::Committed(Timestamp::MIN);
    let mut skip = 0;
    if op == "replace_live" || op == "delete_live" {
        for id in 0..n {
            result.push((None, Some(doc(table, id + seed, 0, kind))))
        }
        skip = n;
    }
    for i in 0..n {
        let id = i + seed;
        let old = || doc(table, id, 0, kind);
        let new = || doc(table, id, 1, kind);
        result.push(match op {
            "insert" => (None, Some(new())),
            "delete" | "delete_live" => (Some((old(), ts)), None),
            "unchanged" => {
                let d = old();
                (Some((d.clone(), ts)), Some(d))
            }
            "write_delete" if i % 3 == 0 => (Some((old(), WriteTimestamp::Pending)), None),
            _ => (Some((old(), ts)), Some(new())),
        });
    }
    (result, skip)
}
const CASES: &[(&str, usize, &str, &str)] = &[
    ("one_index", 1, "normal", "insert"),
    ("two_default", 2, "normal", "insert"),
    ("four_insert", 4, "normal", "insert"),
    ("six_replace", 6, "normal", "replace_live"),
    ("six_wide", 6, "wide", "insert"),
    ("eight_nested", 8, "nested", "insert"),
    ("four_blob", 4, "binary", "insert"),
    ("four_unchanged", 4, "normal", "unchanged"),
    ("six_delete", 6, "normal", "delete_live"),
    ("zero_index", 0, "normal", "insert"),
];
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let check = args[1] == "check";
    let pick = if args.get(2).is_some_and(|s| s == "baseline") {
        baseline::run
    } else {
        candidate::run
    };
    if check {
        let mut scans = 0;
        let mut ops = 0;
        for n_idx in [0, 1, 2, 3, 5, 8, 16] {
            let (r, t) = registry(n_idx).unwrap();
            for kind in ["normal", "wide", "nested", "binary"] {
                for op in [
                    "insert",
                    "replace_live",
                    "delete",
                    "delete_live",
                    "unchanged",
                    "write_delete",
                ] {
                    for seed in [0, 97] {
                        let (inputs, skip) = inputs(t, kind, op, 17, seed);
                        let a = baseline::run(&r, inputs.clone(), true, skip, true);
                        let b = candidate::run(&r, inputs, true, skip, true);
                        assert_eq!(
                            (a.keys, a.docs, a.trace, a.returned_updates),
                            (b.keys, b.docs, b.trace, b.returned_updates)
                        );
                        assert!(b.unique <= a.unique);
                        scans += 1;
                        ops += 17;
                    }
                }
            }
        }
        println!("checks {scans} {ops}");
        return;
    }
    for (name, fanout, kind, op) in CASES {
        let (registry, table) = registry(*fanout).unwrap();
        let (docs, skip) = inputs(table, kind, op, 96, 137);
        let v = pick(&registry, docs, cfg!(overlay_alloc), skip, false);
        println!(
            "{name} {} {} {} {} {} {} {} {} {} {}",
            v.count,
            v.elapsed,
            v.cpu_ns,
            v.calls,
            v.allocated,
            v.retained,
            v.keys,
            v.docs,
            v.unique,
            v.buffer_bytes
        );
    }
}
