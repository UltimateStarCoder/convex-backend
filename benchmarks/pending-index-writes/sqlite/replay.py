"""Replay transaction writes against a specific Convex commit using SQLite."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from prepare import source
from workspace import external_packages, workspace


def replay(repo, revision, stage):
    members = workspace(repo, revision, stage, roots=("database", "sqlite"))
    manifest = stage / "Cargo.toml"
    text = manifest.read_text()
    previous = "members = " + json.dumps(members)
    assert text.count(previous) == 1, "Unexpected workspace member declaration"
    manifest.write_text(text.replace(previous, "members = " + json.dumps([*members, "txn_check"])))
    crate = stage / "txn_check"
    (crate / "src").mkdir(parents=True, exist_ok=True)
    shutil.copyfile(Path(__file__).with_name("main.rs"), crate / "src" / "main.rs")
    dependencies = ["anyhow", "common", "database", "runtime", "search", "sqlite", "indexing", "tokio", "value", "tempfile"]
    (crate / "Cargo.toml").write_text(
        '[package]\nname = "txn_check"\nversion = "0.0.0"\nedition = "2024"\n[dependencies]\n'
        + "".join(f'{name} = {{ workspace = true }}\n' for name in dependencies)
    )
    source_lock = external_packages(source(repo, revision, "Cargo.lock"))
    env = os.environ.copy()
    env.setdefault("CARGO_INCREMENTAL", "0")
    env.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    subprocess.run(["cargo", "metadata", "--format-version", "1"], cwd=stage, env=env, stdout=subprocess.DEVNULL, check=True)
    selected = external_packages((stage / "Cargo.lock").read_text())
    mismatches = selected - source_lock
    if mismatches:
        raise RuntimeError(f"Packages differ from source lockfile: {mismatches}")
    print(f"Checked {len(selected)} dependency identities against {revision}", flush=True)
    subprocess.run(["cargo", "run", "--locked", "-p", "txn_check"], cwd=stage, env=env, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repository", type=Path)
    parser.add_argument("revision")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="convex-sqlite-replay-") as directory:
        replay(args.repository.resolve(), args.revision, Path(directory))


if __name__ == "__main__":
    main()
