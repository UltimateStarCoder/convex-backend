"""Check and measure two revisions of the Convex query filter."""
import argparse
import json
import math
import os
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent

def package_ids(path):
    result = set()
    for block in path.read_text().split('[[package]]')[1:]:
        def field(key):
            match = re.search(r'^' + key + r' = "([^"]+)"', block, re.M)
            return match.group(1) if match else ''
        result.add(tuple(field(x) for x in ('name', 'version', 'source', 'checksum')))
    return result

def compare(pairs, key):
    result = {}
    for name in pairs[0]['baseline']:
        ratios = [p['baseline'][name][key] / p['candidate'][name][key] for p in pairs]
        summary = sorted(ratios)
        result[name] = {'speedup': statistics.median(ratios),
                        'interval': [summary[2], summary[-3]],
                        **{role: statistics.median([p[role][name][key] / p[role][name]['rows'] for p in pairs])
                           for role in ('baseline', 'candidate')}}
    aggregate = {}
    for group in ('ready', 'packed', 'all'):
        values = []
        for pair in pairs:
            case_names = [n for n in result if not n.startswith('unfiltered') and
                          (group == 'all' or n.endswith(group))]
            values.append(math.exp(statistics.mean(math.log(pair['baseline'][n][key] / pair['candidate'][n][key]) for n in case_names)))
        ordered = sorted(values)
        aggregate[group] = {'speedup': statistics.median(values), 'interval': [ordered[2], ordered[-3]]}
    return {'cases': result, 'aggregate': aggregate}

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--repo', type=Path, default=Path.cwd())
    parser.add_argument('--base', required=True)
    parser.add_argument('--candidate', required=True)
    parser.add_argument('--output',type=Path, required=True)
    parser.add_argument('--work',type=Path, help='Retain the isolated Cargo workspace at this directory')
    parser.add_argument('--check-only', action='store_true')
    args=parser.parse_args()
    tmp=tempfile.TemporaryDirectory(prefix='convex-filter-') if not args.work else None
    work = (args.work or Path(tmp.name)).resolve()
    work.mkdir(exist_ok=True, parents=True)
    repo=args.repo.resolve()
    if work == repo or repo in work.parents:
        raise ValueError('Use a scratch directory outside the source checkout.')
    def git(*cmd):
        return subprocess.check_output(['git','-C',str(repo),*cmd],text=True).strip()
    base=git('rev-parse',args.base+'^{commit}')
    candidate=git('rev-parse',args.candidate+'^{commit}')
    deps=['crates/value','crates/errors','crates/metrics','crates/packed_value','crates/convex/sync_types','crates/common/src/types/maybe_value.rs','crates/common/src/query.rs','crates/common/src/pii.rs','crates/database/src/query/mod.rs','Cargo.lock','Cargo.toml']
    for p in deps:
        if git('rev-parse',base+':'+p)!=git('rev-parse',candidate+':'+p): raise RuntimeError(f'Dependency differs between revisions: {p}')
    env=dict(os.environ,CONVEX_REPO=str(repo),FILTER_WORKDIR=str(work),FILTER_BASE=base,FILTER_CANDIDATE=candidate)
    subprocess.run([sys.executable,str(HERE/'prepare.py')],env=env,check=True)
    target=Path(env.get('CARGO_TARGET_DIR',work/'target'))
    cargo=env.get('CARGO','cargo')
    def compile_binary(features):
        path=work/('bench-'+('-'.join(features) or 'baseline'))
        subprocess.run([cargo,'build','--release','-p','filter_runner','--features',','.join(features)],cwd=work,env=env,check=True,stdout=sys.stderr)
        shutil.copy2(target/'release/filter_runner',path)
        return path
    bins={'baseline':compile_binary([]),'candidate':compile_binary(['candidate'])}
    actual=package_ids(work/'Cargo.lock')
    full=package_ids(work/'upstream.lock')
    assert actual-{('filter_runner','0.1.0','','')} <= full
    doc={'base':base,'candidate':candidate,'pinned_packages':len(actual)-1,
         'compiler':subprocess.check_output([env.get('RUSTC','rustc'),'--version'],text=True).strip()}
    def observe(path, suite):
        out=subprocess.check_output([str(path),suite,'holdout'])
        if suite=='check':return json.loads(out)
        rows=[json.loads(line) for line in out.splitlines()]
        return {r['case']:r for r in rows}
    expected=observe(bins['baseline'],'check')
    assert expected==observe(bins['candidate'],'check')
    doc['checks']={'traces':len(expected['traces']),'events':expected['checks']}
    if not args.check_only:
        pairs=[]
        for i in range(13):
            roles=['baseline','candidate'] if i%2==0 else ['candidate','baseline']
            records={role:observe(bins[role],'bench') for role in roles}
            for k,v in records['baseline'].items():
                other=records['candidate'][k]
                assert (v['rows'],v['digest'])==(other['rows'],other['digest'])
            pairs.append(records)
        doc['wall']=compare(pairs,'ns')
        doc['cpu']=compare(pairs,'cpu_ns')
        doc['pairs']=pairs
        doc['allocations']={role:observe(compile_binary(features),'bench') for role,features in
                            [('baseline',['allocs']),('candidate',['candidate','allocs'])]}
    args.output.write_text(json.dumps(doc,indent=2)+'\n')
    print(json.dumps({k:doc[k] for k in ('checks','pinned_packages')}))
    if not args.check_only: print(json.dumps({k:doc[k]['aggregate'] for k in ('cpu','wall')}))

if __name__=='__main__':main()
