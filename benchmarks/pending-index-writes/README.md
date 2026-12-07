# Reusing the packed document across pending index writes

This replay measures the transaction stage that updates pending database indexes. On a write that affects several indexes, the original implementation encoded the same document into a separate packed buffer for each live index entry. The change packs on the first live entry and shares those immutable bytes with later entries for that document.

## Reproduce

Use a Unix machine with Python 3.11 or newer, Git, tar, rustup and the upstream native dependencies for the Rust indexing crate, including a C/C++ toolchain, CMake and `protoc`. Cargo needs access to its registry and Git dependencies on the first build. In a new directory, run the following commands.

```sh
git clone --branch UltimateStarCoder/core-query-benchmarks --single-branch https://github.com/UltimateStarCoder/convex-backend.git
cd convex-backend
git fetch origin refs/heads/UltimateStarCoder/share-pending-index-documents
rustup toolchain install nightly-2026-06-28 --profile minimal
python3 benchmarks/pending-index-writes/run.py --repo . --output overlay-results.json
```

The driver extracts production sources from upstream `c55b6c25c8e4b671b0d6e4feb7523603347df554` and candidate `c8773666e88a1d8d13ea1601ae273d5d95efb001`. It creates a temporary release-only Cargo workspace, compiles both implementations, runs the equivalence checks, and then measures allocation counts, heap usage, wall time and process CPU time. All 759 external packages in the isolated lockfile have the same versions, sources and checksums as their entries in the upstream lockfile. `--check-only` runs the equivalence checks. `--build-dir /path/to/empty/directory` retains the extracted source and binaries.

## What the benchmark covers

Each implementation runs the exact body of `TransactionIndex::finish_update` and the original `TransactionIndexMap` methods from its own revision. A small `TransactionIndex` struct supplies the four production fields used by that method. Each fixture bootstraps a real `IndexRegistry` from index metadata documents. During timing the method applies registry updates, computes index updates from real `ResolvedDocument` values, serializes keys, updates the per-index maps with real `PackedDocument` values, and checks for text indexes. The benchmark tables have database indexes only. Schema validation, mutation execution, transaction conflict checks, persistence and networking are outside the measured stage. The `sqlite/` directory contains a transaction-level replay.

The equivalence suite scans combinations of zero, one, two, three, five, eight and sixteen database indexes, four document shapes, two identifier ranges and six write sequences. Across 336 sequences and 5,712 measured writes it checks every ordered `DatabaseIndexUpdate` returned by each call, including the key, previous revision, mode and document identity. It also checks the final ordered index entries, tombstones, document IDs, sizes and packed bytes. The scenarios cover inserts, replacements over live entries, deletes against empty and populated overlays, unchanged indexed values and mixed operations. Prepopulating an overlay for a replacement or delete occurs before the measured loop.

## Measurements

The recorded run used arm64 macOS and `rustc 1.98.0-nightly (13f1859f2)`. Each workload times 96 writes with fixtures built before timing. Thirteen process pairs alternate which implementation runs first. The speedup for each clock is the median of the 13 baseline-to-candidate ratios. The wall-time interval spans the third and eleventh ordered ratios, which gives a 97.75% distribution-free median interval under independent sampling. CPU time is measured around the same loop with the POSIX process clock. `results.json` contains all timing pairs and the separate allocation measurements.

| Workload | Wall speedup (interval) | CPU speedup | Bytes requested per write, before → after | Retained heap bytes per write, before → after |
| --- | ---: | ---: | ---: | ---: |
| Insert, one index | 1.02× (0.92–1.08) | 1.00× | 4,084 → 4,084 | 481 → 481 |
| Insert, two default indexes | 1.41× (1.40–1.51) | 1.42× | 5,747 → 4,776 | 965 → 733 |
| Insert, four indexes | 1.76× (1.74–1.84) | 1.75× | 8,993 → 6,080 | 1,817 → 1,121 |
| Replace live documents, six indexes | 1.64× (1.53–1.68) | 1.63× | 14,176 → 9,321 | 3,438 → 2,278 |
| Wide document insert, six indexes | 3.58× (3.48–3.86) | 3.58× | 76,479 → 18,024 | 21,377 → 4,617 |
| Nested document insert, eight indexes | 3.50× (3.36–3.67) | 3.50× | 30,509 → 10,496 | 8,501 → 2,509 |
| 8 KiB binary insert, four indexes | 2.79× (2.59–2.92) | 2.78× | 109,745 → 31,268 | 67,001 → 17,417 |
| Unchanged values, four indexes | 1.65× (1.60–1.73) | 1.65× | 10,025 → 7,112 | 1,805 → 1,109 |
| Delete live documents, six indexes | 1.05× (1.01–1.08) | 1.05× | 5,301 → 5,301 | 1,241 → 1,241 |
| Insert, zero indexes | 0.99× (0.94–1.01) | 1.00× | 0 → 0 | 0 → 0 |

A separately compiled global allocator records all successful allocation and reallocation requests. Requested bytes count each request at its new size. Retained heap counts the live requested bytes released when the completed transaction’s pending database-index maps are dropped. Fixtures, the index registry and benchmark records remain alive across that measurement. The separate buffer-count check reads packed byte slices by reference. Only the equivalence build path requests cloned map entries. Retained figures are rounded per-write averages over the 96-write batch and exclude allocator metadata, fragmentation and process RSS.

With six indexes and 96 wide-document inserts, the original maps hold 576 distinct packed buffers. The candidate holds 96 buffers for the same 576 live entries. With one index they both hold 96 buffers. Deletions leave tombstones and retain zero packed buffers in either version.
