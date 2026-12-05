#!/usr/bin/env python3
"""Restore only hash-pinned library fixtures from an archive into a new directory.

Never extracts archive paths, links, Git metadata, binaries or other roots. The
manifest is the original library-inputs.json; source files remain byte-identical.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import tarfile


def sha256(path):
    digest = hashlib.sha256()
    with path.open('rb') as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b''):
            digest.update(chunk)
    return digest.hexdigest()


def restore(archive, manifest_path, expected_archive_sha256, root, proof):
    requested = root.absolute()
    if os.path.lexists(requested) or os.path.lexists(proof):
        raise ValueError('source root and proof must be new; no overwrite')
    manifest = json.loads(manifest_path.read_text())
    if set(manifest) != {'itoa', 'ryu', 'memchr'}:
        raise ValueError('expected exactly the three pinned library fixtures')
    wanted = {}
    for repo, files in manifest.items():
        if not isinstance(files, dict) or not files:
            raise ValueError('empty or invalid file manifest')
        for relative, digest in files.items():
            path = PurePosixPath(relative)
            if (path.is_absolute() or path.as_posix() != relative or not path.parts
                    or any(part in {'.', '..', '.git'} for part in path.parts)
                    or '\\' in relative or len(digest) != 64
                    or any(c not in '0123456789abcdef' for c in digest)):
                raise ValueError('unsafe manifest path or digest')
            wanted[f'library/sources/{repo}/{relative}'] = (repo, relative, digest)
    actual_archive_sha = sha256(archive)
    if actual_archive_sha != expected_archive_sha256:
        raise ValueError('archive SHA256 mismatch')
    payloads = {}
    size = 0
    with tarfile.open(archive, 'r|gz') as source:
        for member in source:
            if member.name not in wanted:
                continue
            if member.name in payloads or not member.isfile() or member.size > 4 * 1024 * 1024:
                raise ValueError('duplicate, non-regular or oversized selected archive entry')
            data = source.extractfile(member).read()
            if hashlib.sha256(data).hexdigest() != wanted[member.name][2]:
                raise ValueError('source hash mismatch: ' + member.name)
            size += len(data)
            if size > 32 * 1024 * 1024:
                raise ValueError('restored library payload exceeds budget')
            payloads[member.name] = data
            if len(payloads) == len(wanted):
                break
    if payloads.keys() != wanted.keys():
        raise ValueError('archive lacks selected files')
    # No output exists until every selected source has been verified.
    root = requested.resolve()
    root.mkdir(parents=True, exist_ok=False)
    for member in sorted(payloads):
        repo, relative, _ = wanted[member]
        destination = root / repo / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        if not destination.parent.resolve().is_relative_to(root):
            raise ValueError('source destination escaped new root')
        with destination.open('xb') as target:
            target.write(payloads[member])
    observed = {str(path.relative_to(root)): sha256(path) for path in root.rglob('*') if path.is_file()}
    expected = {f'{repo}/{relative}': digest for repo, relative, digest in wanted.values()}
    if observed != expected:
        raise ValueError('restored inventory/hash mismatch')
    result = dict(status='restored', archive_sha256=actual_archive_sha,
        manifest_sha256=sha256(manifest_path), root=str(root), files=len(expected), bytes=size,
        files_sha256=observed, source_roots={name: str(root / name) for name in manifest},
        root_existed_before=False, git_metadata_restored=False, archive_links_extracted=False,
        scope='Exact pinned library fixture bytes with recorded Cargo metadata overlay; not full upstream checkouts')
    proof.parent.mkdir(parents=True, exist_ok=True)
    with proof.open('x') as output:
        json.dump(result, output, indent=2)
        output.write('\n')
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ('archive', 'manifest', 'root', 'proof'):
        parser.add_argument('--' + arg, type=Path, required=True)
    parser.add_argument('--archive-sha256', required=True)
    args = parser.parse_args()
    result = restore(args.archive, args.manifest, args.archive_sha256, args.root, args.proof)
    print(json.dumps(dict(status=result['status'], root=result['root'], files=result['files'], bytes=result['bytes'])))


if __name__ == '__main__':
    main()
