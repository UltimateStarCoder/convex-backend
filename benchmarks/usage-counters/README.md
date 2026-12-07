# Usage counter retention benchmark

This benchmark compares two revisions of `crates/udf_metrics/src/seedable.rs` through the public `add`, `seed_counter` and `sum_counter` methods. Six synthetic write workloads model the nine usage counters at the production minute, hour and day resolutions. Each workload has equal weight. Production traffic can have a different mix.

## Replay

Use Python 3.8 or newer and the Rust toolchain pinned by the repository. From a fresh checkout of the benchmark branch, fetch the proposed change and run the correctness checks.

```sh
git clone --branch UltimateStarCoder/usage-counter-benchmarks https://github.com/UltimateStarCoder/convex-backend.git
cd convex-backend
git fetch origin UltimateStarCoder/optimize-usage-counter-retention
python3 benchmarks/usage-counters/replay.py
```

The script reads the baseline and proposed modules directly from local Git objects. The default revisions are `c55b6c25c8e4b671b0d6e4feb7523603347df554` and `ae71654879b0b85935211cabbfe2e228b3d13c97`. Set `--base` or `--candidate` to use another local revision. Set `RUSTC` to override the compiler executable.

Add `--time` to run the workloads and controls after the correctness checks. The optional `--output` argument saves the JSON results.

```sh
python3 benchmarks/usage-counters/replay.py --time --output usage-counter-results.json
```

Both builds use `rustc --edition=2024 -O`. A temporary copy exposes the existing metric maps to the workload checker. The control build derives `Clone` to prepare fixtures before timing. Compilation, fixture setup, cloning and verification take place outside the timed regions.

## Exact totals

An independent model retains buckets by scanning all keys. Across five capacity and resolution combinations, the runner checks every metric, every retained bucket index and every floating-point bit after each of 25,500 writes. It also compares 127,500 public range totals bit for bit. The traces include backward clocks, timestamps before the base, future and stale writes, repeated seed rows and fractional counts. Timing requires both revisions to pass. In each timing pair, the final sorted bucket-state checksum must also match for each workload.

## Recorded results

The recorded runs used Rust 1.98.0-nightly (`13f1859f2`) on macOS arm64. The 13 process pairs alternate baseline-first and candidate-first order. The table reports the median of the paired baseline time divided by candidate time. Each main workload executes 22,000 input events. A live event can update all three resolutions.

| Workload | Median speedup |
| --- | ---: |
| Bursty live writes | 14.98× |
| Sparse live writes | 5.76× |
| Mixed backfill and live writes | 10.31× |
| Clock jumps and expiry | 3.30× |
| Seed replay | 9.17× |
| One write per minute at the minute resolution | 2.60× |

The median paired geometric mean across those six workloads was **6.377×**. Two additional controls measure different retention extremes. The single hot metric measured **1.580×** over 100,000 live events per sample. The first write after a 45-day jump into fully populated counters measured **0.982×**, with a third-to-eleventh ordered-pair interval of 0.965–1.022×. Each sample of that control uses 1,408 independent sets of minute, hour and day counters. The harness verifies expired totals and new totals on all nine metrics and all three resolutions.

The [workload samples](results/workloads.json) contain both durations in nanoseconds and the final state checksum for every pair. The [control samples](results/controls.json) give nanoseconds per input event. The combined result covers counter accounting on these generated traces.
