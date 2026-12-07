#![allow(dead_code)]
extern crate self as common;

use async_trait::async_trait;
use packed_value::{ByteBuffer, PackedValue};
use serde_json::json;
use std::{
    collections::BTreeMap,
    future::Future,
    hint::black_box,
    marker::PhantomData,
    pin::pin,
    task::{Context, Poll, Waker},
    time::Instant,
};
use value::{ConvexObject, ConvexValue, FieldName, FieldPath};
pub mod types {
    include!("maybe.rs");
    pub type TabletIndexName = ();
    pub type IndexName = ();
}
pub mod query {
    use crate::types::MaybeValue;
    use errors::ErrorMetadata;
    use value::{ConvexObject, ConvexValue, FieldPath, val};
    include!("expression.rs");
    pub type CursorPosition = usize;
}
pub mod runtime {
    pub trait Runtime: Send {}
    impl Runtime for () {}
}
use query::{CursorPosition, Expression as E};
use runtime::Runtime;
use types::{IndexName, MaybeValue, TabletIndexName};
type IndexRangeResponse = usize;
struct Transaction<RT: Runtime>(PhantomData<RT>);
mod pii;
use pii::PII;
struct Document(usize, PII<ConvexObject>);
impl Document {
    fn value(&self) -> &PII<ConvexObject> {
        &self.1
    }
}
enum QueryStreamNext {
    Ready(Option<(Document, usize)>),
    WaitingOn(usize),
}
include!("trait.rs");
#[cfg(feature = "candidate")]
#[path = "filter_candidate.rs"]
mod filter;
#[cfg(not(feature = "candidate"))]
#[path = "filter_baseline.rs"]
mod filter;
enum Row {
    Ready(ConvexObject),
    Packed(PackedValue<ByteBuffer>),
}
struct QueryNode {
    rows: std::vec::IntoIter<(usize, Row)>,
    pos: Option<usize>,
    since_page: usize,
    page: usize,
    waiting: bool,
    fail: Option<usize>,
}
impl QueryNode {
    fn new(rows: Vec<(usize, Row)>, page: usize, fail: Option<usize>) -> Self {
        Self {
            rows: rows.into_iter(),
            pos: None,
            since_page: 0,
            page,
            waiting: false,
            fail,
        }
    }
}
#[async_trait]
impl QueryStream for QueryNode {
    fn cursor_position(&self) -> &Option<usize> {
        &self.pos
    }
    fn split_cursor_position(&self) -> Option<&usize> {
        self.pos.as_ref()
    }
    fn is_approaching_data_limit(&self) -> bool {
        false
    }
    async fn next<T: Runtime>(
        &mut self,
        _: &mut Transaction<T>,
        hint: Option<usize>,
    ) -> anyhow::Result<QueryStreamNext> {
        assert_eq!(hint, Some(100));
        if self.waiting || self.since_page == self.page {
            self.waiting = true;
            return Ok(QueryStreamNext::WaitingOn(self.pos.unwrap_or(0)));
        }
        let Some((id, row)) = self.rows.next() else {
            return Ok(QueryStreamNext::Ready(None));
        };
        self.pos = Some(id);
        self.since_page += 1;
        if self.fail == Some(id) {
            anyhow::bail!("upstream failed at {id}")
        }
        let value = match row {
            Row::Ready(obj) => obj,
            Row::Packed(p) => {
                let val = ConvexValue::try_from(p.as_ref())?;
                ConvexObject::try_from(val)?
            }
        };
        Ok(QueryStreamNext::Ready(Some((
            Document(id, PII(value)),
            stamp(id),
        ))))
    }
    fn feed(&mut self, r: usize) -> anyhow::Result<()> {
        assert!(self.waiting);
        assert_eq!(Some(r), self.pos);
        self.since_page = 0;
        self.waiting = false;
        Ok(())
    }
    fn tablet_index_name(&self) -> Option<&TabletIndexName> {
        None
    }
    fn printable_index_name(&self) -> &IndexName {
        &()
    }
}
fn stamp(id: usize) -> usize {
    (id * 17 + 41) % 1009
}
fn ready<F: Future>(f: F) -> F::Output {
    let mut f = pin!(f);
    match f.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("test upstream must be immediately ready"),
    }
}
#[cfg(feature = "allocs")]
mod alloc {
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        sync::atomic::{AtomicUsize as A, Ordering::Relaxed},
    };
    pub static LIVE: A = A::new(0);
    pub static PEAK: A = A::new(0);
    pub static BYTES: A = A::new(0);
    pub static CALLS: A = A::new(0);
    struct Counting;
    fn add(n: usize) {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(n, Relaxed);
        PEAK.fetch_max(LIVE.fetch_add(n, Relaxed) + n, Relaxed);
    }
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, l: Layout) -> *mut u8 {
            let p = unsafe { System.alloc(l) };
            if !p.is_null() {
                add(l.size())
            }
            p
        }
        unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
            LIVE.fetch_sub(l.size(), Relaxed);
            unsafe { System.dealloc(p, l) }
        }
        unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
            let p = unsafe { System.realloc(p, l, n) };
            if !p.is_null() {
                LIVE.fetch_sub(l.size(), Relaxed);
                add(n)
            }
            p
        }
    }
    #[global_allocator]
    static ALC: Counting = Counting;
    pub fn start() -> (usize, usize, usize) {
        let n = LIVE.load(Relaxed);
        PEAK.store(n, Relaxed);
        (n, CALLS.load(Relaxed), BYTES.load(Relaxed))
    }
    pub fn end(m: (usize, usize, usize)) -> (usize, usize, usize) {
        (
            PEAK.load(Relaxed) - m.0,
            CALLS.load(Relaxed) - m.1,
            BYTES.load(Relaxed) - m.2,
        )
    }
}
#[cfg(not(feature = "allocs"))]
mod alloc {
    pub fn start() {}
    pub fn end(_: ()) -> (usize, usize, usize) {
        (0, 0, 0)
    }
}
fn field(s: &str) -> Box<E> {
    Box::new(E::Field(s.parse::<FieldPath>().unwrap()))
}
fn lit(v: MaybeValue) -> Box<E> {
    Box::new(E::Literal(v))
}
fn val(v: ConvexValue) -> Box<E> {
    lit(v.into())
}
fn expr(k: usize) -> E {
    match k {
        0 => E::Eq(field("status"), val(ConvexValue::Int64(2))),
        1 => E::Field("active".parse().unwrap()),
        2 => E::And(vec![
            E::Gte(field("profile.counter"), val(ConvexValue::Int64(5))),
            E::Lt(field("rank"), val(ConvexValue::Int64(71))),
        ]),
        3 => E::Eq(field("missing"), lit(MaybeValue(None))),
        4 => E::Eq(field("missing"), val(ConvexValue::Null)),
        5 => E::Eq(val(ConvexValue::Int64(0)), field("rank")),
        6 => E::Literal(ConvexValue::Boolean(false).into()),
        7 => E::Or(vec![
            E::Field("active".parse().unwrap()),
            E::Not(Box::new(expr(0))),
        ]),
        8 => E::Not(field("missing")),
        9 => E::Div(field("rank"), val(ConvexValue::Int64(0))),
        10 => E::Eq(field("nullable"), lit(MaybeValue(None))),
        11 => E::Eq(field("payload"), field("payload")),
        12 => E::Eq(field("nested.missing"), val(ConvexValue::Int64(4))),
        13 => E::Literal(ConvexValue::Int64(1).into()),
        14 => E::And(vec![
            E::Literal(ConvexValue::Boolean(false).into()),
            expr(8),
        ]),
        15 => E::Or(vec![E::Literal(ConvexValue::Boolean(true).into()), expr(8)]),
        16 => E::Eq(
            field("data"),
            val(ConvexValue::try_from(vec![255; 8192]).unwrap()),
        ),
        _ => E::Lt(
            Box::new(E::Add(field("rank"), val(ConvexValue::Int64(1)))),
            val(ConvexValue::Int64(60)),
        ),
    }
}
fn obj<const N: usize>(pairs: [(&str, ConvexValue); N]) -> ConvexObject {
    pairs
        .into_iter()
        .map(|(k, v)| (k.parse::<FieldName>().unwrap(), v))
        .collect::<BTreeMap<_, _>>()
        .try_into()
        .unwrap()
}
fn text(s: String) -> ConvexValue {
    s.try_into().unwrap()
}
fn fixture(i: usize, size: &str, seed: usize) -> ConvexObject {
    let v = (i.wrapping_mul(47) + seed) % 97;
    let mut m = BTreeMap::new();
    let mut add = |key: &str, v| {
        m.insert(key.parse::<FieldName>().unwrap(), v);
    };
    add("_id", text(format!("jx75pf5qwfy54d0g5hvgq6gv578000{i:03}")));
    add(
        "_creationTime",
        ConvexValue::Float64((1720000000 + i) as f64),
    );
    add("status", ConvexValue::Int64((v % 5) as i64));
    if size != "tiny" {
        add("rank", ConvexValue::Int64(v as i64));
        add("active", ConvexValue::Boolean(v % 3 != 0));
        if v % 2 == 0 {
            add("nullable", ConvexValue::Null)
        }
        let s = format!("Client message {i} from account {v} about a recent activity.");
        add("body", text(s));
        add(
            "profile",
            obj([
                ("counter", ConvexValue::Int64((v % 11) as i64)),
                ("name", text(format!("member {i}"))),
            ])
            .into(),
        );
        if size == "wide" {
            for j in 0..(32 + seed % 17) {
                add(
                    &format!("field{j:02}"),
                    text(format!("metadata for {i}/{j} and identifier {v}")),
                );
            }
        }
        if size == "nested" {
            let n = 6 + seed % 7;
            let a: Vec<ConvexValue> = (0..n)
                .map(|j| {
                    obj([
                        ("label", text(format!("task {j}-{i}"))),
                        (
                            "tags",
                            ConvexValue::try_from(vec![
                                text(String::from("pending")),
                                text(format!("class {}", j % 4)),
                            ])
                            .unwrap(),
                        ),
                    ])
                    .into()
                })
                .collect();
            add("payload", a.try_into().unwrap());
        }
        if size == "binary" {
            add(
                "data",
                ConvexValue::try_from(vec![if v % 4 == 0 { 255 } else { 7 }; 8192]).unwrap(),
            );
        }
    }
    m.try_into().unwrap()
}
fn run_verify(held: bool) {
    let n = if held { 37 } else { 23 };
    let mut trace = Vec::new();
    let mut checks = 0;
    for size in ["tiny", "normal", "wide", "nested", "binary"] {
        let docs = (0..n)
            .map(|i| fixture(i, size, if held { 127 } else { 39 }))
            .collect::<Vec<_>>();
        for pred in 0..18 {
            for packed in [false, true] {
                for &(page, fail, limit) in &[
                    (11, None, n),
                    (3, Some(n / 2), n),
                    (7, None, 0),
                    (7, None, 1),
                    (4, None, 5),
                ] {
                    let rows = docs
                        .iter()
                        .enumerate()
                        .map(|(i, o)| {
                            (
                                i,
                                if packed {
                                    Row::Packed(PackedValue::pack_object(o))
                                } else {
                                    Row::Ready(o.clone())
                                },
                            )
                        })
                        .collect();
                    let mut f = filter::Filter::new(QueryNode::new(rows, page, fail), expr(pred));
                    let mut got = Vec::new();
                    let mut i = 0;
                    while i < limit {
                        match ready(f.next(&mut Transaction::<()>(PhantomData), None)) {
                            Ok(QueryStreamNext::Ready(Some((d, ts)))) => {
                                assert_eq!(d.value().0, docs[d.0]);
                                assert_eq!(ts, stamp(d.0));
                                assert_eq!(f.cursor_position(), &Some(d.0));
                                got.push(json!(["doc", d.0, ts]));
                                i += 1;
                            }
                            Ok(QueryStreamNext::Ready(None)) => {
                                got.push(json!(["end"]));
                                break;
                            }
                            Ok(QueryStreamNext::WaitingOn(r)) => {
                                got.push(json!(["wait", r]));
                                f.feed(r).unwrap();
                            }
                            Err(e) => {
                                got.push(json!(["error", e.to_string(), f.cursor_position()]));
                                break;
                            }
                        }
                    }

                    if fail.is_none()
                        && (pred == 0 || pred == 3 || pred == 4 || pred == 14 || pred == 15)
                    {
                        let expected: Vec<usize> = (0..n)
                            .filter(|i| match pred {
                                0 => (i * 47 + if held { 127 } else { 39 }) % 97 % 5 == 2,
                                3 | 15 => true,
                                4 | 14 => false,
                                _ => unreachable!(),
                            })
                            .take(limit)
                            .collect();
                        let found: Vec<usize> = got
                            .iter()
                            .filter(|x| x[0] == "doc")
                            .map(|x| x[1].as_u64().unwrap() as usize)
                            .collect();
                        assert_eq!(found, expected);
                    }
                    if limit > 0 && matches!(pred, 8 | 9 | 13) {
                        assert!(
                            got.iter().any(|v| v[0] == "error"),
                            "expected eval error {pred}"
                        );
                    }
                    checks += got.len();
                    trace.push(got);
                }
            }
        }
    }
    println!("{}", json!({"traces":trace,"checks":checks}));
}
fn process_cpu_ns() -> u128 {
    let mut t = std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: clock_gettime initializes the timespec on success.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, t.as_mut_ptr()) },
        0
    );
    let t = unsafe { t.assume_init() };
    (t.tv_sec as u128) * 1_000_000_000 + t.tv_nsec as u128
}
fn bench(held: bool) {
    let seed = if held { 137 } else { 42 };
    let n = if held { 181 } else { 127 };
    let scenarios = [
        ("tiny", "tiny", 0),
        ("normal", "normal", 0),
        ("nested", "nested", 2),
        ("wide", "wide", 3),
        ("binary", "binary", 6),
        ("logical", "normal", 7),
        ("unfiltered", "normal", 0),
    ];
    for (case, kind, p) in scenarios {
        let rows = (0..n).map(|i| fixture(i, kind, seed)).collect::<Vec<_>>();
        let packed_rows: Vec<_> = rows.iter().map(PackedValue::pack_object).collect();
        for packed in [false, true] {
            let reps = if cfg!(feature = "allocs") { 1 } else { 8 };
            let mut ns = 0;
            let mut cpu_ns = 0;
            let mut peak = 0;
            let mut calls = 0;
            let mut bytes = 0;
            let mut digest = 0u64;
            for _ in 0..reps {
                let input = if packed {
                    packed_rows
                        .iter()
                        .cloned()
                        .map(Row::Packed)
                        .collect::<Vec<_>>()
                } else {
                    rows.iter().cloned().map(Row::Ready).collect::<Vec<_>>()
                };
                let mut source = Some(QueryNode::new(
                    input.into_iter().enumerate().collect(),
                    usize::MAX,
                    None,
                ));
                let mut filter = (case != "unfiltered")
                    .then(|| filter::Filter::new(source.take().unwrap(), expr(p)));
                let mut tx = Transaction::<()>(PhantomData);
                let mark = alloc::start();
                let cpu_start = process_cpu_ns();
                let t = Instant::now();
                loop {
                    let row = match &mut filter {
                        Some(f) => ready(black_box(f).next(&mut tx, None)),
                        None => ready(black_box(source.as_mut().unwrap()).next(&mut tx, Some(100))),
                    };
                    match row.unwrap() {
                        QueryStreamNext::Ready(Some((d, ts))) => {
                            digest = digest
                                .wrapping_mul(127)
                                .wrapping_add(black_box(stamp(d.0) + ts) as u64);
                            black_box(&d);
                        }
                        QueryStreamNext::Ready(None) => break,
                        _ => unreachable!(),
                    }
                }
                ns += t.elapsed().as_nanos();
                cpu_ns += process_cpu_ns() - cpu_start;
                let (a, b, c) = alloc::end(mark);
                peak = peak.max(a);
                calls += b;
                bytes += c;
            }
            println!(
                "{}",
                json!({"case":format!("{case}_{}",if packed{"packed"}else{"ready"}),"rows":n*reps,"ns":ns,"cpu_ns":cpu_ns,"peak":peak,"calls":calls,"bytes":bytes,"digest":digest})
            );
        }
    }
}
fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    let held = args.iter().any(|s| s == "holdout");
    if args[1] == "check" {
        run_verify(held)
    } else {
        bench(held)
    }
}
