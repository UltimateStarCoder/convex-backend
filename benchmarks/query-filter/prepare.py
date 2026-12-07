"""Create a standalone Cargo workspace from the real repository source."""
import os
import re
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent
WORK = Path(os.environ["FILTER_WORKDIR"])
REPO = Path(os.environ["CONVEX_REPO"]).resolve()
REV = os.environ["FILTER_BASE"]
CANDIDATE = os.environ["FILTER_CANDIDATE"]

def src(path):
    return subprocess.check_output(["git", "-C", str(REPO), "show", f"{REV}:{path}"], text=True)


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(data)

members = ["crates/value", "crates/errors", "crates/metrics", "crates/convex/sync_types", "crates/packed_value"]
WORK.mkdir(exist_ok=True)
p = subprocess.Popen(["git", "-C", str(REPO), "archive", REV, *members], stdout=subprocess.PIPE)
subprocess.run(["tar", "-x", "-C", str(WORK)], stdin=p.stdout, check=True)
assert p.wait() == 0
for m in members:
    t=WORK/m/'Cargo.toml'
    s=t.read_text()
    # Keep the production dependencies. Developer-only dependencies and benchmark
    # targets would pull the entire backend into this isolated measurement.
    s=re.sub(r'^\[dev-dependencies\].*?(?=^\[|\Z)', '', s, flags=re.M|re.S)
    s=re.sub(r'^\[\[bench\]\].*?(?=^\[|\Z)', '', s, flags=re.M|re.S)
    t.write_text(s)
t=src("Cargo.toml")
deps=t.split("[workspace.dependencies]\n",1)[1].split("\n[",1)[0]
patch=t.split("[patch.crates-io]\n",1)[1].split("\n[",1)[0]
patch="\n".join(l for l in patch.splitlines() if l.partition(" =")[0] in {"prometheus","tungstenite","h2"})
lints=t[t.index("[workspace.lints.rust]"):].split("[profile.",1)[0]
write(WORK/"Cargo.toml", f'[workspace]\nresolver="2"\nmembers = {[*members, "runner"]!r}\n\n[workspace.dependencies]\n'+deps+"\n[patch.crates-io]\n"+patch+"\n"+lints+'\n[profile.release]\nopt-level=3\noverflow-checks=true\npanic="abort"\n')
write(WORK/'Cargo.lock',src("Cargo.lock"))
write(WORK/'upstream.lock',src("Cargo.lock"))
write(WORK/'.cargo/config.toml','[build]\nrustflags=["--cfg","tokio_unstable"]\n[net]\ngit-fetch-with-cli=true\n')
f=src('crates/database/src/query/filter.rs')
fb=subprocess.check_output(['git','-C',str(REPO),'show',f'{CANDIDATE}:crates/database/src/query/filter.rs'],text=True)
q=src('crates/common/src/query.rs')
expr=q[q.index('#[derive(Eq, PartialEq, Clone, Debug)]\npub enum Expression'):q.index('/// Queries are lazy iterations')]
m=src('crates/database/src/query/mod.rs')
t=m[m.index('#[async_trait]\ntrait QueryStream'):m.index('pub struct IndexRangeResponse')]
write(WORK/'runner/src/filter_baseline.rs',f)
write(WORK/'runner/src/filter_candidate.rs',fb)
write(WORK/'runner/src/expression.rs',expr)
write(WORK/'runner/src/trait.rs',t)
write(WORK/'runner/src/pii.rs',src('crates/common/src/pii.rs'))
write(WORK/'runner/src/maybe.rs',src('crates/common/src/types/maybe_value.rs'))
write(WORK/'runner/Cargo.toml','''[package]
name="filter_runner"
version="0.1.0"
edition="2024"
[features]
candidate=[]
allocs=[]
[dependencies]
value={workspace=true}
errors={workspace=true}
packed_value={workspace=true}
libc="0.2"
async-trait={workspace=true}
anyhow={workspace=true}
serde_json={workspace=true}
''')
shutil.copy2(ROOT/'runner.rs',WORK/'runner/src/main.rs')
