# Replay the Convex Rust prefix-search benchmark

The native executable calls the selected revision's `ART::iter_prefix` directly, using Convex's real copy-on-write `imbl_slab` and its pinned dependencies. The timed region covers prefix traversal and consuming the returned keys and values. Tree construction, network traffic, disk indexes, and end-to-end search ranking are outside the timing.

## Results on the proposed revision

On an arm64 Mac, commit `8b811bb3796578644de314f0b4a3adc1439ce37d` achieved a 1.34× aggregate traversal speedup (95% paired-bootstrap interval 1.29–1.37×). There were 16 alternating-order pairs and ten equally weighted productive workloads. The four documentation-prefix workloads together achieved 1.35× (1.32–1.44×). Exact first hits and misses had similar timings on both revisions. The measurements apply to this in-memory iterator and these inputs.

| Held-out workload | Paired speedup | Allocations + reallocations per query, upstream → candidate |
| --- | ---: | ---: |
| Documentation typeahead, first 8 | 1.35× | 19.73 → 14.15 |
| Broad documentation prefix, first 65 | 1.46× | 87.38 → 58.17 |
| Broad documentation prefix, full scan | 1.33× | 287.54 → 187.54 |
| Exact first hit | 1.01× | 3 → 3 |
| Missing prefix | 0.99× | 1 → 1 |

Both revisions matched a sorted reference on 15,232 ordered scans across two suites (591,074 returned key-value pairs per revision). The repository regression test exercised growth and shrinkage of all four internal node sizes. [Paired measurements](results/integrated-holdout.json) · [Upstream allocations](results/allocations-base.jsonl) · [Candidate allocations](results/allocations-candidate.jsonl)

## Build two revisions

Use a local convex-backend checkout containing the baseline commit and the revision under review. You need Git, Python 3.9+, rustup and a native linker. Cargo resolves the locked crates on first build. Source files and build outputs go into new temporary directories.

From this kit's directory, set `repo` to your checkout and `candidate` to the commit you want to test. If you checked out the PR branch in that repository, use `HEAD`.

```sh
repo=/path/to/convex-backend
candidate=8b811bb3796578644de314f0b4a3adc1439ce37d
lab=$(mktemp -d)

rustup toolchain install nightly-2026-06-28 --profile minimal
python3 replay.py "$repo" c55b6c25c8e4b671b0d6e4feb7523603347df554 "$lab/base"
python3 replay.py "$repo" "$candidate" "$lab/candidate"
```

Each command creates a release executable for timing and a second executable with a counting allocator. Release builds use optimization level 3, overflow checks, and panic abort. The isolated runner manifest uses the same copy-on-write slab implementation and locked registry versions as the original experiment. Check `inputs.json` in each generated directory for the resolved commit and corpus revision.

## Run independent correctness checks

```sh
"$lab/base/timing" check train
"$lab/candidate/timing" check train
"$lab/base/timing" check holdout
"$lab/candidate/timing" check holdout
```

The oracle is a `BTreeMap<Vec<u8>, u64>`. For every tested prefix, it selects all keys starting with those bytes in sorted order. The runner compares exact key bytes and associated values in sequence, including empty results and scans truncated to 0, 1, 8, 16, 64, or 65 entries. It checks empty and interior keys, prefixes ending inside compressed paths, fanout growth and shrinkage boundaries, overwrites, removals, and copy-on-write snapshots. A mismatch exits with a failing assertion. On the reference revision, each split performs 7,616 sequence checks and 3,016 mutations.

## Check value iteration order

The separate `value_order` binary writes the full sequence from `ART::iter_values` after each insertion and deletion, then repeats the scan on a saved snapshot. The inputs exercise all four internal node sizes. Both revisions produced identical files containing 1,543 sequences and 595,212 values.

```sh
(cd "$lab/base" && cargo +nightly-2026-06-28 run --quiet --locked --release --bin value_order) > "$lab/base-values.txt"
(cd "$lab/candidate" && cargo +nightly-2026-06-28 run --quiet --locked --release --bin value_order) > "$lab/candidate-values.txt"
cmp "$lab/base-values.txt" "$lab/candidate-values.txt"
wc -lw "$lab/candidate-values.txt"
```

## Measure time and allocations

For an individual binary, run the timing command and the allocation command serially. The last argument to `bench` is the number of samples per scenario.

```sh
"$lab/candidate/timing" bench holdout 5
"$lab/base/allocations" alloc holdout
"$lab/candidate/allocations" alloc holdout
```

Timing samples report nanoseconds per query. The release executable counts nothing in its allocator. The separate allocation build counts heap allocations and reallocations while consuming the same iterator. Output from all three commands is JSON Lines. Each record contains the workload, probe count, result count, and an order-dependent checksum. Timed loops consume the value and pass the full key slice through a compiler barrier. The independent correctness pass compares every byte.

For a paired measurement, run the following command when the machine is idle.

```sh
python3 pair.py "$lab/base/timing" "$lab/candidate/timing" --suite holdout --pairs 16 > "$lab/holdout.json"
```

The script runs both correctness checks first, alternates which executable runs first in each pair, and checks matching results, checksums, and case counts across the binaries. Each native process warms its scenarios before collecting a timing sample. A group speedup is the median over pairs of the geometric mean of the per-scenario baseline/candidate time ratios. The reported 95% interval resamples whole process pairs 10,000 times with a fixed seed. A speedup above 1 favors the candidate.

## Input workloads

`replay.py` extracts English-alphabet byte tokens from the upstream documentation at `c55b6c25c` and regenerates the same fixed fixture for both revisions. It splits 304 Markdown/MDX files by the parity of the first SHA-256 byte of their path within `npm-packages/docs/docs`. Lowercasing and deduplication produce 6,327 unique tokens in training and 5,293 in holdout. The script checks the resulting fixture hashes. The splits contain different documents and can share vocabulary. Queries use deterministic seeds and term keys with a common five-byte field/type prefix.

The benchmark reports five capped and five full traversal workloads using documentation terms plus synthetic sparse, mixed-fanout, and dense trees. A 65-term cap models a 64-term aggregation budget with a first rejected term. The exact-first-result and missing-prefix workloads are separately reported controls. Each timing dataset is in memory. Its latency distribution represents the supplied fixtures.
