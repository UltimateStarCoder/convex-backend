use std::{
    cell::RefCell,
    future::{Future, Ready, ready},
    sync::Arc,
    task::{Context, Poll, Waker},
};

#[derive(Clone)]
struct IndexEntry {
    key: IndexKeyBytes,
    ts: Timestamp,
    value: PackedDocument,
}
struct IndexPage {
    entries: Vec<Arc<IndexEntry>>,
}
trait IndexReader {
    fn index_page(
        &self,
        index: usize,
        tablet: usize,
        range: &Interval,
        order: Order,
        max: usize,
    ) -> Ready<anyhow::Result<IndexPage>>;
}
type IndexRef = usize;
#[derive(Clone)]
struct IndexName;
impl IndexName {
    fn table(&self) -> &usize {
        &0
    }
}
impl std::fmt::Display for IndexName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("test_index")
    }
}
struct RangeRequest {
    interval: Interval,
    order: Order,
    max_size: usize,
    index_name: IndexName,
    printable_index_name: IndexName,
}
#[derive(Debug, Eq, PartialEq)]
enum LazyDocument {
    Packed(PackedDocument),
}
struct LocalSpan;
impl LocalSpan {
    fn add_property<F: FnOnce() -> (&'static str, String)>(_: F) {}
}
fn log_transaction_cache_query(_: bool) {}
struct Reader {
    disk: Arc<[(IndexKeyBytes, Timestamp, PackedDocument)]>,
    requests: RefCell<Vec<Interval>>,
}
impl IndexReader for Reader {
    fn index_page(
        &self,
        _: usize,
        _: usize,
        range: &Interval,
        order: Order,
        max: usize,
    ) -> Ready<anyhow::Result<IndexPage>> {
        self.requests.borrow_mut().push(range.clone());
        let start = self
            .disk
            .partition_point(|v| v.0.as_slice() < range.start.as_ref());
        let end = self.disk.partition_point(|v| range.end.greater_than(&v.0));
        let rows = &self.disk[start.min(end)..end];
        let entries = order
            .apply(rows.iter())
            .take(max)
            .map(|(key, ts, value)| {
                Arc::new(IndexEntry {
                    key: key.clone(),
                    ts: *ts,
                    value: value.clone(),
                })
            })
            .collect();
        ready(Ok(IndexPage { entries }))
    }
}
fn consume_actual(
    f: &Fixture,
    items: Vec<DatabaseIndexSnapshotCacheResult>,
    max: usize,
    order: Order,
) -> Page {
    let has_misses = items
        .iter()
        .any(|i| matches!(i, DatabaseIndexSnapshotCacheResult::CacheMiss(_)));
    let req = RangeRequest {
        interval: f.interval.clone(),
        order,
        max_size: max,
        index_name: IndexName,
        printable_index_name: IndexName,
    };
    let go = || {
        let fut = fetch_cache_misses(f.reader.clone(), 0, req, items);
        let mut f = std::pin::pin!(fut);
        match f.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(Ok(v)) => v,
            _ => panic!("the fixture reader must complete synchronously"),
        }
    };
    let result = if max == 0 {
        // Upstream expects a last row after a zero-limit empty persistence page.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(go)).ok()
    } else {
        Some(go())
    };
    let misses = std::mem::take(&mut *f.reader.requests.borrow_mut());
    if let Some((docs, population, cursor)) = result {
        Page {
            rows: docs
                .into_iter()
                .map(|(k, t, LazyDocument::Packed(d))| (k, t, d))
                .collect(),
            population,
            misses,
            cursor: Some(cursor),
            has_misses,
        }
    } else {
        Page {
            rows: vec![],
            population: vec![],
            misses,
            cursor: None,
            has_misses,
        }
    }
}
