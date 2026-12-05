import hashlib
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from restore_rust_library_corpus import restore, sha256


class Restore(unittest.TestCase):
    def fixture(self, root, *, bad_bytes=False, symlink=False, unsafe=False):
        archive, manifest = root / 'source.tar.gz', root / 'inputs.json'
        expected = b'pub fn fixed() {}\n'
        files = {repo: {'src/lib.rs': hashlib.sha256(expected).hexdigest()} for repo in ('itoa', 'ryu', 'memchr')}
        if unsafe:
            files['itoa'] = {'../escape': hashlib.sha256(expected).hexdigest()}
        manifest.write_text(json.dumps(files))
        with tarfile.open(archive, 'w:gz') as tar:
            for repo in files:
                entry = tarfile.TarInfo(f'library/sources/{repo}/src/lib.rs')
                data = b'wrong' if bad_bytes else expected
                if symlink and repo == 'itoa':
                    entry.type = tarfile.SYMTYPE
                    entry.linkname = '/outside'
                    tar.addfile(entry)
                else:
                    entry.size = len(data)
                    tar.addfile(entry, io.BytesIO(data))
            entry = tarfile.TarInfo('library/sources/itoa/.git/config')
            entry.size = 7
            tar.addfile(entry, io.BytesIO(b'ignored'))
        return archive, manifest

    def test_only_whitelist_files_and_no_overwrite(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory); archive, manifest = self.fixture(root)
            target, proof = root / 'sources', root / 'proof.json'
            result = restore(archive, manifest, sha256(archive), target, proof)
            self.assertEqual(result['files'], 3)
            self.assertFalse((target / 'itoa/.git').exists())
            with self.assertRaises(ValueError):
                restore(archive, manifest, sha256(archive), target, root / 'other.json')
            self.assertEqual((target / 'itoa/src/lib.rs').read_text(), 'pub fn fixed() {}\n')

    def test_invalid_archives_never_publish_partial_sources(self):
        for flags in ({'bad_bytes': True}, {'symlink': True}, {'unsafe': True}, {}):
            with self.subTest(flags=flags), tempfile.TemporaryDirectory() as directory:
                root = Path(directory); archive, manifest = self.fixture(root, **flags)
                digest = sha256(archive) if flags else '0' * 64
                with self.assertRaises(ValueError):
                    restore(archive, manifest, digest, root / 'sources', root / 'proof.json')
                self.assertFalse((root / 'sources').exists())
                self.assertFalse((root / 'proof.json').exists())


if __name__ == '__main__':
    unittest.main()
