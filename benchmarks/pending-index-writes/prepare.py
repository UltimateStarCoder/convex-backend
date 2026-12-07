"""Extract the registry-overlay stage from two Convex backend revisions."""
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
PATH = 'crates/database/src/transaction_index.rs'

def source(repo, revision, path):
    return subprocess.check_output(['git', '-C', str(repo), 'show', revision + ':' + path], text=True)

def item(source_text, marker):
    start = source_text.index(marker)
    bracket = source_text.index('{', start)
    depth = 1
    end = bracket + 1
    while depth:
        char = source_text[end]
        depth += (char == '{') - (char == '}')
        end += 1
    return source_text[start:end]

def prepare(repo, base, candidate, destination):
    for path in ['crates/common', 'crates/indexing', 'crates/value', 'crates/packed_value', 'Cargo.lock']:
        ids = [subprocess.check_output(['git','-C',str(repo),'rev-parse',rev+':'+path]) for rev in (base,candidate)]
        if ids[0] != ids[1]:
            raise ValueError('Common source differs: ' + path)
    base_source = source(repo, base, PATH)
    new_source = source(repo, candidate, PATH)
    def extract(text):
        return '\n\n'.join([item(text,'#[derive(Debug, Clone)]\npub struct TransactionIndexMap'),
                item(text,'impl TransactionIndexMap {'), 'impl TransactionIndex {\n' + item(text,'    fn finish_update(') + '\n}'])
    template=(HERE/'runner.rs').read_text()
    destination.parent.mkdir(parents=True,exist_ok=True)
    destination.write_text(template.replace('/* UPSTREAM_MODULE */', extract(base_source)).replace('/* CANDIDATE_MODULE */', extract(new_source)))
