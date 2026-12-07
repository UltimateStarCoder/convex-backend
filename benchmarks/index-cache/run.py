"""Compare the two pinned cache implementations with a deterministic index reader."""
import argparse
import json
import math
import os
import platform
import statistics
import subprocess
import tempfile
from pathlib import Path

from prepare import prepare

BASE = "c55b6c25c8e4b671b0d6e4feb7523603347df554"
CANDIDATE = "3cea768f3a72a9e731d83ab1de00e6eb54350b3f"
BINARY = "convex-index-page-check"


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def compile_suite(directory, allocations):
    target = directory / ("alloc" if allocations else "target")
    cmd = ["cargo", "build", "--release", "--locked", "--manifest-path", str(directory / "Cargo.toml"),
           "--target-dir", str(target)]
    if allocations:
        cmd.extend(["--features", "count_allocations"])
    subprocess.run(cmd, check=True)
    return target / "release" / BINARY


def sample(binary, implementation):
    raw = output(binary, "bench", implementation, "hold", "65")
    return {name: [int(x) for x in values] for name, *values in (line.split() for line in raw.splitlines())}


def replay(directory, args):
    prepare(args.repo, args.base, args.candidate, directory)
    binary = compile_suite(directory, False)
    checks = [output(binary, "check", "proposed", phase) for phase in ("train", "hold")]
    print("Differential checks (pages, returned rows):", *checks, sep="\n", flush=True)
    if args.check_only:
        return
    allocation_binary = compile_suite(directory, True)
    names = ["baseline", "proposed"]
    allocations = {name: sample(allocation_binary, name) for name in names}
    # Warm both code paths before timing, then alternate the first implementation.
    for name in names:
        sample(binary, name)
    pairs = []
    for i in range(args.pairs):
        pair = {name: sample(binary, name) for name in (names if i % 2 == 0 else reversed(names))}
        for workload, baseline in pair["baseline"].items():
            assert baseline[2:] == pair["proposed"][workload][2:]
        pairs.append(pair)
    ratios = lambda p, k: p["baseline"][k][0] / p["proposed"][k][0]
    workloads = list(pairs[0]["baseline"])
    aggregate = statistics.median(math.exp(statistics.mean(math.log(ratios(p, k)) for k in workloads)) for p in pairs)
    cases = {}
    for k in workloads:
        cases[k] = {
            "speedup": statistics.median(ratios(p, k) for p in pairs),
            "baseline_ns": statistics.median(p["baseline"][k][0] for p in pairs),
            "proposed_ns": statistics.median(p["proposed"][k][0] for p in pairs),
            "baseline_bytes": allocations["baseline"][k][1],
            "proposed_bytes": allocations["proposed"][k][1],
            "baseline_allocations": allocations["baseline"][k][0],
            "proposed_allocations": allocations["proposed"][k][0],
            "baseline_cache_rows_cloned": allocations["baseline"][k][2],
            "proposed_cache_rows_cloned": allocations["proposed"][k][2],
            "returned_rows": allocations["proposed"][k][3],
        }
        assert allocations["baseline"][k][3] == allocations["proposed"][k][3]
        print(f"{k:26s} {cases[k]['speedup']:8.2f}x  {cases[k]['baseline_bytes']:9,} -> {cases[k]['proposed_bytes']:9,} bytes")
    print(f"Equal-weight geometric mean, median across pairs: {aggregate:.2f}x")
    if args.output:
        report = dict(base=args.base, candidate=args.candidate, platform=platform.platform(),
                      compiler=output("rustc", "--version", "--verbose"), checks=checks,
                      geomean=aggregate, cases=cases,
                      raw_sample_columns=["elapsed_ns_per_operation", "planned_cache_rows", "returned_rows", "sum_rows"],
                      pairs=pairs)
        args.output.write_text(json.dumps(report, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", required=True, type=Path, help="Convex repository containing both commits")
    parser.add_argument("--base", default=BASE)
    parser.add_argument("--candidate", default=CANDIDATE)
    parser.add_argument("--pairs", type=int, default=13, help="alternating measured runs")
    parser.add_argument("--output", type=Path, help="write the raw paired samples and allocation counts to JSON")
    parser.add_argument("--check-only", action="store_true", help="only run the differential checks")
    parser.add_argument("--build-dir", type=Path, help="retain generated Rust source and cargo artifacts")
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("--pairs must be positive")
    os.environ.setdefault("RUSTUP_TOOLCHAIN", "nightly-2026-06-28")
    if args.build_dir:
        replay(args.build_dir.resolve(), args)
    else:
        with tempfile.TemporaryDirectory() as temp:
            replay(Path(temp), args)


if __name__ == "__main__":
    main()
