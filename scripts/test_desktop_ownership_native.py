import importlib.util
import json
from pathlib import Path
import sqlite3
import tempfile
import unittest

spec = importlib.util.spec_from_file_location(
    "desktop_ownership_native", Path(__file__).with_name("desktop-ownership-native.py"),
)
ownership = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ownership)


class ReplacementPublicationTests(unittest.TestCase):
    def test_keeps_the_replacement_panel_independent_without_changing_controls(self):
        path = Path(__file__).with_name("fixtures") / "compiled-flight-publication.json"
        source = json.loads(path.read_text(encoding="utf-8"))
        alternate = ownership.replacement(source)
        initial = json.loads(source["canonicalDocument"])
        changed = json.loads(alternate["canonicalDocument"])
        self.assertNotEqual(initial["ui"]["id"], changed["ui"]["id"])
        self.assertNotEqual(source["publicationHash"], alternate["publicationHash"])
        self.assertEqual(initial["ui"]["controls"], changed["ui"]["controls"])
        self.assertEqual(source["assets"], alternate["assets"])


class CapturedApplicationTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.database = Path(directory.name) / "private # settings.sqlite3"
        self.connection = sqlite3.connect(self.database)
        self.addCleanup(self.connection.close)
        self.connection.execute(
            "CREATE TABLE records (domain TEXT, key TEXT, payload BLOB, PRIMARY KEY (domain, key))"
        )
        self.connection.commit()

    def test_reads_exact_epoch_and_reference(self):
        epoch = 134400728194018763
        identity = {"pid": 42, "epoch": epoch, "path": "receiver.exe"}
        self.connection.executemany("INSERT INTO records VALUES (?,?,?)", [
            ("outputs", "unrelated", json.dumps({"applications": {"reference": {"pid": 9}}})),
            ("outputs", "desktop-preferences", json.dumps({"applications": {"reference": identity}}).encode()),
        ])
        self.connection.commit()
        self.assertEqual(ownership.captured_application(self.database, "reference"), identity)
        self.assertGreater(epoch, 2**53)
        with self.assertRaisesRegex(AssertionError, "reference was not persisted"):
            ownership.captured_application(self.database, "missing")

    def test_missing_row_or_database_is_not_created(self):
        with self.assertRaisesRegex(AssertionError, "preferences were not persisted"):
            ownership.captured_application(self.database, "reference")
        missing = self.database.with_name("missing.sqlite3")
        with self.assertRaises(sqlite3.OperationalError):
            ownership.captured_application(missing, "reference")
        self.assertFalse(missing.exists())


if __name__ == "__main__":
    unittest.main()
