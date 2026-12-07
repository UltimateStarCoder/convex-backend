"""Compare two native timing binaries using alternating process pairs."""
import argparse
import json
import math
from pathlib import Path
import random
from statistics import median
import subprocess

PRODUCTIVE = ("docs_typeahead_8", "docs_broad_65", "sparse_8", "mixed_65", "dense_8",
              "docs_broad_full", "docs_narrow_full", "sparse_full", "mixed_full", "dense_full")
CAPS = PRODUCTIVE[:5]
DOCS = tuple(k for k in PRODUCTIVE if k.startswith("docs_"))


def records(binary, *args):
    proc = subprocess.run([str(binary), *args], capture_output=True, text=True, timeout=180)
    if proc.returncode:
        raise RuntimeError(f"{binary.name}: {proc.stderr[-1500:]}")
    return [json.loads(line) for line in proc.stdout.splitlines() if line.strip()]


def observe(binary, suite):
    rows = records(binary, "bench", suite, "1")
    result = {r["case"]: r for r in rows}
    if not set(PRODUCTIVE).issubset(result):
        raise RuntimeError(f"Missing cases in {list(result)}")
    return result


def gm(nums):
    return math.exp(sum(map(math.log, nums)) / len(nums))


def pairwise(base, candidate, suite, pairs):
    data = []
    for i in range(pairs):
        if i % 2:
            b = observe(candidate, suite)
            a = observe(base, suite)
        else:
            a = observe(base, suite)
            b = observe(candidate, suite)
        if set(a) != set(b):
            raise ValueError("Benchmark case sets differ")
        rows = {}
        for key, x in a.items():
            y = b[key]
            if any(x[field] != y[field] for field in ("matches", "checksum", "queries", "cap")):
                raise ValueError(f"Different result for {key}")
            rows[key] = {"baseline_ns": median(x["ns_per_query"]), "candidate_ns": median(y["ns_per_query"]),
                         "matches": x["matches"], "queries": x["queries"], "checksum": x["checksum"]}
        data.append(rows)
    return data


def assess(data):
    def estimate(values):
        rng = random.Random(642791)
        # Resample whole paired process blocks to retain cross-workload correlations.
        reps = sorted(median(rng.choices(values, k=len(values))) for _ in range(10000))
        return {"speedup": median(values), "ci95": [reps[249], reps[9749]]}
    groups = {"all": PRODUCTIVE, "capped": CAPS, "full": PRODUCTIVE[5:], "docs": DOCS}
    groups.update({k: (k,) for k in data[0]})
    return {name: estimate([gm([row[k]["baseline_ns"] / row[k]["candidate_ns"] for k in keys]) for row in data])
            for name, keys in groups.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--suite", choices=("train", "holdout"), default="holdout")
    parser.add_argument("--pairs", type=int, default=16)
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("At least one process pair is required")
    baseline, candidate = args.baseline.resolve(), args.candidate.resolve()
    checks = [records(binary, "check", args.suite) for binary in (baseline, candidate)]
    observations = pairwise(baseline, candidate, args.suite, args.pairs)
    print(json.dumps({"suite": args.suite, "correctness": checks, "measurements": observations,
                      "estimates": assess(observations)}, indent=2))


if __name__ == "__main__":
    main()
