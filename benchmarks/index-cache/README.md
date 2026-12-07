# Transaction index cache page benchmark

This replay compares the Rust transaction index cache before and after the change in commit `3cea768f3a72a9e731d83ab1de00e6eb54350b3f`. It exercises the work of planning cached and missing index ranges, cloning cached entries, fetching missing entries and constructing the response page.

## Running the replay

Use Python 3.8+ and rustup. The commands below fetch the benchmark and both implementation revisions. Run them from a directory where `convex-backend` can be created.

```sh
git clone --single-branch --branch UltimateStarCoder/core-query-benchmarks https://github.com/UltimateStarCoder/convex-backend.git
cd convex-backend
git fetch origin refs/heads/UltimateStarCoder/bound-index-cache-page-reads
rustup toolchain install nightly-2026-06-28 --profile minimal
python3 benchmarks/index-cache/run.py --repo . --output cache-page-results.json
```

Pass `--check-only` to run just the differential checks. Pass `--build-dir /path/to/empty/directory` to keep the extracted Rust files and binaries. The source extractor reads both pinned commits from the local Git object database. Baseline is `c55b6c25c8e4b671b0d6e4feb7523603347df554`.

## Workload and checks

Each timing fixture contains 3,072 sorted, unique byte keys. Coverage ranges independently identify which keys are available in the transaction cache. The scenarios vary query direction, page size, cached range fragmentation, key width (24–83 bytes), and packed payload size (64–448 bytes). The singleton control uses the by-ID read's exact singleton interval and two-row uniqueness check. The partial-prefix case caches the first 137 of 3,072 keys. The fragmented miss-first case includes more cached intervals than the planner accepts. Fixture construction takes place before timing.

The replay compiles each revision's cache lookup and index-range iterator. Both use the original interval component planner, ordering helper and async `fetch_cache_misses` consumer. The reader at the storage boundary serves ordered, page-limited entries in memory. The reader records its requests so both revisions can be compared for identical persistence work. The fixture models an index key as a `Vec<u8>` and a packed document as a shallow-cloned `bytes::Bytes` buffer with an inline 40-byte identifier and size. Timings include constructing the request, scanning for any miss, consuming the page and recording the outputs. They exclude transaction setup, tracing, real persistence, and network time.

Two deterministic test seeds exercise 43,050 page requests (223,790 returned rows), including both orders, unbounded/equal/inverted endpoints, cold and fragmented caches, seven limits from zero to unbounded, and read continuation after the returned cursor. They compare ordered keys, timestamps and document bytes, the continuation cursor, the read interval implied by the cursor, the presence of any miss, every persistence request, and the fetched documents available for cache population. They check the full sequence of planned hits and misses for unbounded requests. For a zero-row request on an empty persistence page, the upstream consumer's existing panic is also compared.

## Recorded results

`heldout.json` contains all 13 timing pairs and the separate allocator results from arm64 macOS using Rust 1.98.0-nightly (13f1859f2). The replay uses 20 locked registry packages whose versions, sources and checksums match the upstream lockfile. Timing pairs alternate which implementation runs first. Speedup is the median of the 13 baseline-to-candidate ratios. Per-implementation elapsed times are in nanoseconds per query. The tables also report cached rows cloned before page consumption and the total requested bytes in a separate allocator-instrumented run. Those bytes include result vectors, benchmark records and the new requested sizes on reallocation.

| In-memory workload | Speedup | Median ns, before → after | Cache rows cloned, before → after | Requested bytes, before → after |
| --- | ---: | ---: | ---: | ---: |
| First row after full scan | 312.94× | 77,269 → 255 | 3,072 → 1 | 1,052,852 → 1,076 |
| Descending bounded page | 62.51× | 72,377 → 1,133 | 2,304 → 17 | 1,373,436 → 15,148 |
| First row with partially cached prefix | 12.94× | 4,171 → 324 | 137 → 1 | 61,026 → 1,176 |
| Descending fragmented page | 16.73× | 81,632 → 4,883 | 2,663 → 100 | 1,396,265 → 62,851 |
| Warm default page | 18.08× | 77,449 → 4,248 | 3,072 → 100 | 1,068,328 → 60,576 |
| Full drain | 0.95× | 115,547 → 122,241 | 3,072 → 3,072 | 2,325,776 → 1,981,664 |
| Singleton hit | 1.06× | 204 → 192 | 1 → 1 | 1,041 → 1,017 |
| Cold miss | 0.99× | 1,350 → 1,361 | 0 → 0 | 9,040 → 9,040 |
| Narrow complete page | 0.98× | 2,153 → 2,208 | 44 → 44 | 30,456 → 30,400 |
| Fragmented, first item missing | 11.20× | 46,816 → 4,269 | 1,619 → 32 | 561,676 → 35,060 |

The median paired geometric mean with equal weight across the ten workloads was **7.70×**. The third and eleventh ordered paired values were 7.55× and 7.96×. The following intervals use the same order statistics for the controls, covering the median with probability 97.75% under independent sampling. Workload frequencies and storage latency determine how these results translate to a deployment.

| Control | Speedup interval | Allocator calls, before → after |
| --- | ---: | ---: |
| Singleton hit | 0.980×–1.098× | 7 → 6 |
| Cold miss | 0.975×–1.020× | 45 → 45 |
| Full drain | 0.919×–0.973× | 3,098 → 3,096 |
| Narrow complete page | 0.950×–1.003× | 58 → 57 |

## Files

`run.py` orchestrates the builds and measurements. `prepare.py` extracts the source from both revisions. `main.rs` defines the fixtures, correctness checks and timed loop. `mock.rs` implements the in-memory storage boundary. `Cargo.toml` and `Cargo.lock` pin the isolated build. `heldout.json` records the measured samples and `README.md` describes their scope.
