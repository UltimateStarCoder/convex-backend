"""Compare two Convex revisions' pending database-index writes."""
import argparse
import json
import os
import platform
import shutil
import statistics
import subprocess
import tempfile
from pathlib import Path

from prepare import prepare, source
from workspace import external_packages, workspace

BASE = 'c55b6c25c8e4b671b0d6e4feb7523603347df554'
CANDIDATE = 'c8773666e88a1d8d13ea1601ae273d5d95efb001'
COLUMNS = ['writes', 'elapsed_ns', 'cpu_ns', 'allocation_calls', 'requested_bytes',
           'retained_heap_bytes', 'overlay_keys', 'overlay_documents',
           'distinct_packed_buffers', 'distinct_packed_bytes']


def execute(binary, *args):
    return subprocess.check_output([str(binary), *args], text=True).strip()


def sample(binary, implementation):
    observations = {}
    for row in execute(binary, 'bench', implementation).splitlines():
        workload, *values = row.split()
        if len(values) != len(COLUMNS):
            raise ValueError(f'Unexpected measurements for {workload}: {values}')
        observations[workload] = dict(zip(COLUMNS, map(int, values)))
    return observations


def paired_times(pair, metric):
    return {name: {workload: counts[metric] / counts['writes']
                   for workload, counts in measurements.items()}
            for name, measurements in pair.items()}


def summary(pairs):
    stats = {}
    for workload in pairs[0]['baseline']:
        ratios = sorted(p['baseline'][workload] / p['candidate'][workload] for p in pairs)
        stats[workload] = {
            'speedup': statistics.median(ratios), 'interval': [ratios[2], ratios[-3]],
            'baseline': statistics.median(p['baseline'][workload] for p in pairs),
            'candidate': statistics.median(p['candidate'][workload] for p in pairs),
        }
    return stats


def run(args, dest):
    repo = args.repo.resolve()

    def commit(revision):
        return execute('git', '-C', str(repo), 'rev-parse', revision + '^{commit}')

    base, candidate = commit(args.base), commit(args.candidate)
    if dest == repo or repo in dest.parents:
        raise ValueError('Use a scratch directory outside the checkout')
    if not args.prepared:
        if dest.exists() and any(dest.iterdir()):
            raise ValueError('New build directory must be empty')
        workspace(repo, base, dest)
    prepare(repo, base, candidate, dest / 'crates/indexing/examples/registry_overlay.rs')
    env = dict(os.environ)
    env.setdefault('CARGO_PROFILE_RELEASE_DEBUG', '0')
    env.setdefault('CARGO_INCREMENTAL', '0')
    target = Path(env.get('CARGO_TARGET_DIR', dest / 'target')).resolve()
    build_args = ['--release', '-p', 'indexing', '--example', 'registry_overlay']

    def cargo(command, *args):
        subprocess.run([env.get('CARGO', 'cargo'), command, *args], cwd=dest, env=env, check=True)

    cargo('build', *build_args)
    locked = external_packages((dest / 'Cargo.lock').read_text())
    upstream = external_packages(source(repo, base, 'Cargo.lock'))
    if locked - upstream:
        raise ValueError(f'External packages outside the upstream lockfile: {locked-upstream}')
    exe = target / 'release/examples/registry_overlay'
    timing = dest / 'overlay-timing'
    shutil.copy2(exe, timing)
    label, scans, writes = execute(timing, 'check').split()
    assert label == 'checks'
    report = {
        'base': base, 'candidate': candidate, 'pinned_packages': len(locked),
        'platform': platform.platform(),
        'rustc': subprocess.check_output([env.get('RUSTC', 'rustc'), '--version'], cwd=dest, text=True).strip(),
        'checks': {'scans': int(scans), 'writes': int(writes)},
    }
    print(report['checks'], flush=True)
    if args.check_only:
        args.output.write_text(json.dumps(report, indent=2) + '\n')
        return
    cargo('rustc', '--locked', *build_args, '--', '--cfg', 'overlay_alloc')
    names = ['baseline', 'candidate']
    allocations = {name: sample(exe, name) for name in names}
    for workload, before in allocations['baseline'].items():
        after = allocations['candidate'][workload]
        for field in ('writes', 'overlay_keys', 'overlay_documents'):
            assert before[field] == after[field], (field, workload)
    report['allocations'] = allocations
    for name in names:
        sample(timing, name)
    wall, cpu = [], []
    for i in range(13):
        order = names if i % 2 == 0 else reversed(names)
        pair = {name: sample(timing, name) for name in order}
        wall.append(paired_times(pair, 'elapsed_ns'))
        cpu.append(paired_times(pair, 'cpu_ns'))
    report['paired_ns_per_write'] = wall
    report['paired_cpu_ns_per_write'] = cpu
    report['timing'] = summary(wall)
    report['cpu'] = summary(cpu)
    args.output.write_text(json.dumps(report, indent=2) + '\n')
    for workload, measurements in report['timing'].items():
        print(f'{workload:18s} {measurements["speedup"]:.2f}x')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--repo', type=Path, required=True)
    parser.add_argument('--base', default=BASE)
    parser.add_argument('--candidate', default=CANDIDATE)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--build-dir', type=Path, help='Keep the release-only workspace at this path')
    parser.add_argument('--prepared', action='store_true', help='Reuse the specified release-only build directory')
    parser.add_argument('--check-only', action='store_true')
    args = parser.parse_args()
    if args.prepared and not args.build_dir:
        parser.error('--prepared requires --build-dir')
    if args.build_dir:
        run(args, args.build_dir.resolve())
    else:
        with tempfile.TemporaryDirectory() as directory:
            run(args, Path(directory).resolve())


if __name__ == '__main__':
    main()
