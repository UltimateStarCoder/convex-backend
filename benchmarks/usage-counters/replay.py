"""Build and compare the actual usage counter module from two Git revisions."""
import argparse
import json
import os
import shutil
import statistics
import subprocess
import tempfile
from pathlib import Path


HERE = Path(__file__).resolve().parent
MODULE = "crates/udf_metrics/src/seedable.rs"
BASE = "c55b6c25c8e4b671b0d6e4feb7523603347df554"
CANDIDATE = "ae71654879b0b85935211cabbfe2e228b3d13c97"
CASES = ("burst_live", "sparse_live", "mixed_rollup", "jump_expiry",
         "seed_replay", "one_per_bucket")
CONTROL_COUNTS = {"single_hot": 100_000, "dense_cold_expiry": 128 * 11}
EXPECTED = {"ops": 25_500, "range_queries": 127_500, "state_checks": 25_500}

SNAPSHOT = """
impl SeedableCounterStore {
    pub fn bits(&self) -> BTreeMap<String, Vec<(u64, u64)>> {
        self.counters.iter().map(|(name, buckets)| {
            (name.clone(), buckets.iter().map(|(&i, v)| (i, v.to_bits())).collect())
        }).collect()
    }
}
"""


def git(*args):
    return subprocess.check_output(["git", *args], cwd=HERE, text=True).strip()


def compile_store(directory, rev, rustc):
    source = git("show", f"{rev}:{MODULE}")
    marker = "pub struct SeedableCounterStore {"
    if source.count(marker) != 1:
        raise ValueError(f"Expected one SeedableCounterStore definition in {rev}")
    for executable, runner in [("workloads", "runner.rs"),
                               ("controls", "control_precise.rs")]:
        build = directory / executable
        build.mkdir(parents=True)
        # The workload observer reads floating-point bits after timing. Control
        # fixtures clone prefilled maps before timing the first write.
        if executable == "workloads":
            instrumented = source + "\n" + SNAPSHOT
        else:
            instrumented = source.replace(marker, "#[derive(Clone)]\n" + marker)
        (build / "store.rs").write_text(instrumented)
        shutil.copyfile(HERE / runner, build / "main.rs")
        subprocess.run([rustc, "--edition=2024", "-O", "main.rs", "-o", "run"],
                       cwd=build, check=True)


def run(directory, executable, *args):
    output = subprocess.check_output([str(directory / executable / "run"), *args], text=True)
    return [json.loads(line) for line in output.splitlines()]


def pair(workdirs, reverse, executable, *args):
    order = tuple(reversed(workdirs)) if reverse else workdirs
    samples = {d: run(d, executable, *args) for d in order}
    return (samples[d] for d in workdirs)


def workload_pair(directories, reverse):
    baseline, candidate = pair(directories, reverse, "workloads", "bench", "holdout")
    if [s["case"] for s in baseline] != list(CASES) or len(candidate) != len(CASES):
        raise ValueError("Missing or reordered workloads")
    result = {}
    for a, b in zip(baseline, candidate):
        if any(a[k] != b[k] for k in ("case", "ops", "digest")) or a["ops"] != 22_000:
            raise ValueError(f"Workload count or final state differs: {a}, {b}")
        result[a["case"]] = {"base_ns": a["ns"], "candidate_ns": b["ns"],
                             "operations": a["ops"], "digest": a["digest"],
                             "speedup": a["ns"] / b["ns"]}
    return result


def control_pair(directories, reverse):
    baseline, candidate = pair(directories, reverse, "controls")
    if [s["case"] for s in baseline] != list(CONTROL_COUNTS) or len(candidate) != len(baseline):
        raise ValueError("Missing or reordered controls")
    result = {}
    for a, b in zip(baseline, candidate):
        count = CONTROL_COUNTS[a["case"]]
        if a["case"] != b["case"] or not (a["operations"] == b["operations"] == count):
            raise ValueError("Control names or operation counts differ")
        result[a["case"]] = {"base_ns_op": a["ns"] / count,
                             "candidate_ns_op": b["ns"] / count,
                             "speedup": a["ns"] / b["ns"]}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", default=BASE, help="baseline local Git revision")
    parser.add_argument("--candidate", default=CANDIDATE, help="candidate local Git revision")
    parser.add_argument("--time", action="store_true", help="also run paired timings")
    parser.add_argument("--output", type=Path, help="destination for the JSON report")
    args = parser.parse_args()
    revisions = [git("rev-parse", "--verify", f"{r}^{{commit}}") for r in (args.base, args.candidate)]
    rustc = os.environ.get("RUSTC", "rustc")
    compiler = subprocess.check_output([rustc, "-vV"], text=True)
    report = {"baseline": revisions[0], "candidate": revisions[1], "compiler": compiler}
    with tempfile.TemporaryDirectory(prefix="usage-counter-benchmark-") as temp:
        directories = (Path(temp) / "baseline", Path(temp) / "candidate")
        for label, directory, rev in zip(("baseline", "candidate"), directories, revisions):
            compile_store(directory, rev, rustc)
            checks = run(directory, "workloads", "check", "holdout")
            if checks != [EXPECTED]:
                raise ValueError(f"{label} returned unexpected check counts: {checks}")
            report[f"{label}_checks"] = checks[0]
        if args.time:
            workloads = [workload_pair(directories, i % 2) for i in range(13)]
            controls = [control_pair(directories, i % 2) for i in range(13)]
            report["workloads"] = workloads
            report["controls"] = controls
            paired_geomeans = [statistics.geometric_mean(s["speedup"] for s in row.values())
                               for row in workloads]
            report["workload_geomean_median"] = statistics.median(paired_geomeans)
            report["case_medians"] = {
                k: statistics.median(row[k]["speedup"] for row in samples)
                for samples in (workloads, controls) for k in samples[0]
            }
    payload = json.dumps(report, indent=2) + "\n"
    if args.output:
        args.output.write_text(payload)
    else:
        print(payload, end="")


if __name__ == "__main__":
    main()
