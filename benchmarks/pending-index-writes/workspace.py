"""Create a release-only workspace from a pinned Convex revision."""
import json
import re
import subprocess
import tomllib
from pathlib import Path

from prepare import source


def external_packages(text):
    return {(p['name'], p['version'], p['source'], p.get('checksum'))
            for p in tomllib.loads(text)['package'] if 'source' in p}


def dependency_names(manifest):
    for section in [manifest, *manifest.get('target', {}).values()]:
        for key in ('dependencies', 'build-dependencies'):
            yield from section.get(key, {}).items()


def workspace(repo, revision, dest, roots=('database', 'indexing')):
    manifest_text = source(repo, revision, 'Cargo.toml')
    deps = tomllib.loads(manifest_text)['workspace']['dependencies']
    queue, members = list(roots), set()
    while queue:
        path = deps[queue.pop()]['path']
        if path in members:
            continue
        members.add(path)
        manifest = tomllib.loads(source(repo, revision, path + '/Cargo.toml'))
        for name, dep in dependency_names(manifest):
            if isinstance(dep, dict) and dep.get('workspace') and isinstance(deps.get(name), dict) and 'path' in deps[name]:
                queue.append(name)
    dest.mkdir(parents=True, exist_ok=True)
    archived = ['.cargo/config.toml', 'rust-toolchain', 'Cargo.lock', *sorted(members)]
    with subprocess.Popen(['git', '-C', str(repo), 'archive', revision, *archived], stdout=subprocess.PIPE) as archive:
        subprocess.run(['tar', '-x', '-C', str(dest)], stdin=archive.stdout, check=True)
    if archive.returncode:
        raise RuntimeError('Could not extract the production dependencies')
    manifest_text = re.sub(r'^members = .*$', 'members = ' + json.dumps(sorted(members)), manifest_text, count=1, flags=re.M)
    manifest_text = re.sub(r'^v8 = \{ git = .*?\n', '', manifest_text, flags=re.M)
    (dest / 'Cargo.toml').write_text(manifest_text)
    for name in members:
        path = dest / name / 'Cargo.toml'
        body = re.sub(r'^\[(?:target\.[^\n\]]+\.)?dev-dependencies\]\s*\n(?:(?!^\[)[\s\S])*', '', path.read_text(), flags=re.M)
        parsed = tomllib.loads(body)
        features = parsed.get('features', {})
        known = set(features) | {key for key, _ in dependency_names(parsed)}
        def keep_feature(entry):
            return entry.removeprefix('dep:').split('/')[0].rstrip('?') in known
        declarations = ''.join(key + ' = ' + json.dumps([v for v in values if keep_feature(v)]) + '\n' for key, values in features.items())
        body = re.sub(r'^\[features\]\s*\n(?:(?!^\[)[\s\S])*', '[features]\n' + declarations + '\n', body, flags=re.M)
        path.write_text(body)
    return sorted(members)
