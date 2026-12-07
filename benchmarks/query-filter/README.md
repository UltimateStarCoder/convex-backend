# Borrow query filter input documents

The filter previously cloned the input document before evaluating its predicate. This benchmark compares that implementation with evaluating the predicate on the document’s existing `ConvexObject` reference.

## Reproduce

Use a Unix checkout containing both Git commits, the repository’s Rust nightly, Cargo, Python 3, Git, tar, and the native build prerequisites for the Convex value crates. Cargo needs access to its registry and Git dependencies on the first build. In an existing upstream clone, fetch the contribution branch to make its commit and parent available. This command leaves the current branch and working files in place.

```sh
git -C /path/to/convex-backend fetch --no-tags \
  https://github.com/UltimateStarCoder/convex-backend.git \
  refs/heads/UltimateStarCoder/borrow-query-filter-documents
```

Keep `runner.rs`, `prepare.py` and `replay.py` in one directory. Run the following command from that directory with a path to the Convex checkout.

```sh
RUSTUP_TOOLCHAIN=nightly-2026-06-28 python3 replay.py \
  --repo /path/to/convex-backend \
  --base c55b6c25c8e4b671b0d6e4feb7523603347df554 \
  --candidate bf06285c1d3ecb09cf6e7c5b58dcd832fabc016d \
  --output results.json
```

The driver creates a temporary Cargo workspace. `--work /path/to/scratch` retains its sources and binaries. `--check-only` runs the semantic comparison alone. The JSON contains all timing pairs and allocation measurements. `heldout.json` records the original arm64 macOS run using `rustc 1.98.0-nightly (13f1859f2 2026-06-27)`.

## What ran

Both releases compile the complete `crates/database/src/query/filter.rs` from their respective revisions, the production `QueryStream` trait, expression evaluator, `MaybeValue` and `PII`, and the real Convex value and packed-value crates. The script checks that relevant dependency sources are identical across revisions and that all 375 resolved dependency package identities, sources and checksums match entries in the upstream lockfile.

A deterministic in-process source supplies rows, timestamps, wait states and errors. One path hands the filter owned documents that have already been decoded. The other decodes each actual `PackedValue` into a `ConvexObject` within the measured loop. Both release returned rows in the loop. Fixtures, input queues and predicate construction occur before timing. Index traversal, database reads, transaction bookkeeping, transport and scheduling lie outside this measurement.

The equivalence check covers 900 traces and 6,564 observed events. It compares ordered results, timestamps, waits, terminal events, errors, and cursor positions at errors. Every returned document is also compared with its original fixture. Predicates include missing fields versus explicit null, nested comparisons, short circuits, nonboolean results, invalid arithmetic, and injected source errors. Several simple predicates also have independent expected-result checks.

The timed workloads cover three-field documents, ordinary records, nested objects and arrays, wide records with 33 extra string fields, records with an 8 KiB binary field, and compound logical predicates on ordinary records. Each release scans 181 rows eight times per workload in each of 13 process pairs, alternating which release runs first. The controls iterate ordinary documents with no filter. The benchmark uses a single thread.

## Measurements

| Path | Wall speedup | Process CPU speedup |
| --- | ---: | ---: |
| Already decoded rows | 2.434× (2.358–2.558) | 2.405× (2.337–2.519) |
| Packed-value decode and filter | 1.212× (1.182–1.267) | 1.214× (1.181–1.259) |
| Unfiltered packed control | 0.996× (0.913–1.032) | 0.992× (0.935–1.026) |

Each filtered aggregate is the median across pairs of the equally weighted geometric mean of the six baseline-to-candidate workload ratios. The intervals use the third and eleventh ordered pair results, a 97.75% distribution-free median interval under independent sampling. The wall clock and process CPU clock enclose the same row loop. The controls are excluded from the aggregates.

| Packed workload | Allocator calls per row | Requested bytes per row | Peak additional live bytes per scan |
| --- | ---: | ---: | ---: |
| Three fields | 6.2 → 4.2 | 1,599 → 934 | 1,394 → 985 |
| Ordinary | 14.2 → 9.2 | 3,671 → 2,306 | 2,796 → 1,910 |
| Wide | 92.0 → 50.0 | 17,618 → 12,441 | 10,466 → 8,881 |
| 8 KiB binary | 16.5 → 10.5 | 20,492 → 10,936 | 19,180 → 10,550 |
| Unfiltered ordinary | 9.0 → 9.0 | 2,293 → 2,293 | 1,846 → 1,846 |

Separately compiled allocator-instrumented binaries count successful Rust global allocator calls and requested bytes, including the new requested size on reallocation. The third metric is the greatest excess of live requested heap bytes above the level immediately before the first pull in a 181-row scan. Releasing preexisting input rows can lower that level during the scan. This metric excludes allocator metadata, fragmentation and resident memory.
