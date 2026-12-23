import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from library_admin import import_zim, storage


class ImportTests(unittest.TestCase):
    def test_fixture_and_failures(self):
        fixture = Path(__file__).resolve().parent.parent / "tests/fixtures/zim/fixture_d05b.zim"
        digest = hashlib.sha256(fixture.read_bytes()).hexdigest()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.assertGreater(storage(root)["total_bytes"], 0)
            with self.assertRaises(ValueError):
                import_zim(root, fixture, "0" * 64)
            self.assertEqual(list(root.iterdir()), [])
            with patch("library_admin.storage", return_value={"free_bytes": 0}):
                with self.assertRaises(OSError):
                    import_zim(root, fixture, digest)
            self.assertEqual(list(root.iterdir()), [])
            result = import_zim(root, fixture, digest)
            self.assertEqual(result["sha256"], digest)
            self.assertEqual((root / fixture.name).read_bytes(), fixture.read_bytes())
            with self.assertRaises(FileExistsError):
                import_zim(root, fixture, digest)
            self.assertEqual(len(list(root.iterdir())), 1)


if __name__ == "__main__":
    unittest.main()
