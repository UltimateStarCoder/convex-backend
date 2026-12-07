"""Materialize and build a self-contained prefix-search benchmark for a Git revision."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile


KIT = Path(__file__).resolve().parent
BASELINE = "c55b6c25c8e4b671b0d6e4feb7523603347df554"
DOCS_ROOT = "npm-packages/docs/docs"
TOOLCHAIN = "nightly-2026-06-28"
EXPECTED = {
    "train": "654577a6faa5e2f5bbd201b32652e0bb093ead6624d446506c9a105484068a49",
    "holdout": "38f690bf70be007e23581a9be12774f27358dd10653a139e8cdd119859a0ab1f",
}


def read_git(repo, *args):
    return subprocess.check_output(["git", "-C", str(repo), *args])


def fixtures(repo, out):
    sets = {"train": set(), "holdout": set()}
    cmd = ["git", "-C", str(repo), "archive", BASELINE, DOCS_ROOT]
    with subprocess.Popen(cmd, stdout=subprocess.PIPE) as git:
        with tarfile.open(fileobj=git.stdout, mode="r|") as archive:
            for entry in archive:
                if not entry.isfile() or Path(entry.name).suffix not in (".md", ".mdx"):
                    continue
                rel = Path(entry.name).relative_to(DOCS_ROOT).as_posix().encode()
                suite = "holdout" if hashlib.sha256(rel).digest()[0] % 2 else "train"
                with archive.extractfile(entry) as src:
                    sets[suite].update(token.lower() for token in re.findall(rb"[a-zA-Z]{2,31}", src.read()))
        git.stdout.close()
        if git.wait():
            raise SystemExit("Unable to read reference documentation from the checkout")
    out.mkdir()
    for suite, words in sets.items():
        contents = b"\n".join(sorted(words)) + b"\n"
        if hashlib.sha256(contents).hexdigest() != EXPECTED[suite]:
            raise SystemExit(f"Unexpected {suite} vocabulary hash")
        (out / (suite + ".txt")).write_bytes(contents)


def build_project(work):
    base = ["cargo", "+" + TOOLCHAIN, "build", "--locked", "--release", "--bin", "prefix-runner"]
    target = work / "target"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    suffix = ".exe" if os.name == "nt" else ""
    for kind, extra in (("timing", []), ("allocations", ["--features", "alloc-count"])):
        subprocess.run(base + extra, cwd=work, env=env, check=True)
        shutil.copy2(target / "release" / ("prefix-runner" + suffix), work / (kind + suffix))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repo", type=Path, help="Existing upstream or fork checkout with the requested revisions")
    parser.add_argument("revision", help="Commit or local branch supplying the production ART and slab")
    parser.add_argument("out", type=Path, help="A new benchmark directory, outside the repository")
    parser.add_argument("--prepare-only", action="store_true", help="Generate the project and skip compilation")
    args = parser.parse_args()
    repo = Path(read_git(args.repo, "rev-parse", "--show-toplevel").decode().strip()).resolve()
    destination = args.out.resolve()
    if destination == repo or repo in destination.parents or destination.exists():
        parser.error("Choose a new output directory outside the source checkout")
    rev = read_git(repo, "rev-parse", "--verify", "--end-of-options", args.revision + "^{commit}").decode().strip()
    shutil.copytree(KIT / "runner", destination)
    for source, relative in [
        ("crates/search/src/memory_index/art.rs", "src/art.rs"),
        ("crates/imbl_slab/src/lib.rs", "imbl_slab/src/lib.rs"),
        ("LICENSE.md", "LICENSE.md"),
    ]:
        output = destination / relative
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_bytes(read_git(repo, "show", rev + ":" + source))
    fixtures(repo, destination / "src/fixtures")
    metadata = {"source_revision": rev, "documentation_revision": BASELINE, "toolchain": TOOLCHAIN}
    (destination / "inputs.json").write_text(json.dumps(metadata, indent=2) + "\n")
    if not args.prepare_only:
        build_project(destination)
    print(json.dumps(metadata))


if __name__ == "__main__":
    main()
