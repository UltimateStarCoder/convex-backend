"""Compile two git revisions' cache lookup code alongside their shared page fetcher."""
import re
import shutil
import subprocess
from pathlib import Path

KIT = Path(__file__).resolve().parent


def rust_item(source, marker):
    start = source.index(marker)
    end = source.index("{", start) + 1
    depth = 1
    while depth:
        if source[end] == "{":
            depth += 1
        elif source[end] == "}":
            depth -= 1
        end += 1
    return source[start:end]


def without_heap_accounting(source):
    # The extracted operations never call heap accounting.
    marker = "impl HeapSize for "
    while marker in source:
        source = source.replace(rust_item(source, marker), "")
    return source.replace("use value::heap_size::HeapSize;", "")


def prepare(repo, base, candidate, dest):
    def git(revision, path):
        return subprocess.check_output(["git", "show", f"{revision}:{path}"], cwd=repo, text=True)

    def shared(path):
        baseline = git(base, path)
        assert baseline == git(candidate, path), f"shared dependency differs across revisions: {path}"
        return baseline

    src = dest / "src"
    interval_dir = src / "interval"
    interval_dir.mkdir(parents=True, exist_ok=True)
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copyfile(KIT / name, dest / name)
    for name in ("main.rs", "mock.rs"):
        shutil.copyfile(KIT / name, src / name)

    for name in ("bounds", "key", "mod"):
        source = without_heap_accounting(shared(f"crates/common/src/interval/{name}.rs"))
        if name == "mod":
            source = source.replace("        MembershipCursor,", "")
        (interval_dir / f"{name}.rs").write_text(source)

    source = shared("crates/common/src/interval/interval_set.rs")
    interval_header = """use std::{collections::BTreeMap, iter, ops::Bound};
use itertools::Either;
use super::{IntervalRef, End, StartIncluded, EndRef};
#[derive(Clone, Debug)]
pub enum IntervalSet { Intervals(BTreeMap<StartIncluded, End>), All }
impl IntervalSet {"""
    (interval_dir / "interval_set.rs").write_text("\n".join([
        interval_header, rust_item(source, "fn interval_preceding"),
        rust_item(source, "pub fn split_interval_components"), "}",
    ]))
    order_apply = rust_item(shared("crates/common/src/query.rs"), "    pub fn apply<T>")
    (src / "order.rs").write_text("impl Order {\n" + order_apply + "\n}")

    path = "crates/indexing/src/database_index_snapshot.rs"
    before = git(base, path)
    after = git(candidate, path)
    # Rename methods only to compile both implementations on the same fixture types.
    old_lookup = rust_item(before, "    pub fn get(\n").replace("pub fn get(", "fn baseline(")
    old_range = rust_item(before, "    fn range(\n        &self,\n        range: impl RangeBounds<IndexKeyBytes>")
    new_lookup = rust_item(after, "    fn get_page(").replace("fn get_page(", "fn proposed(")
    new_range = rust_item(after, "    fn range<'a>(").replace("fn range<'a>(", "fn ordered_range<'a>(")
    new_lookup, replacements = re.subn(r"index_docs\s*\.range\(", "index_docs.ordered_range(", new_lookup)
    assert replacements == 1
    consumer = rust_item(before, "    async fn fetch_cache_misses(")
    assert consumer == rust_item(after, "    async fn fetch_cache_misses(")
    cutoff = re.search(r"const MAX_CACHED_RANGES_PER_INTERVAL: usize = \d+;", before).group()
    assert cutoff in after
    (src / "methods.rs").write_text("\n".join([
        cutoff, "impl IndexDocuments {", old_range, new_range, "}",
        "impl Cache {", old_lookup, new_lookup, "}", consumer,
    ]))
