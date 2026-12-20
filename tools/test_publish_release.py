"""Aufruf: python -m unittest discover tools"""
import hashlib
import json
import tempfile
import unittest
from pathlib import Path

import publish_release as p


class FirefoxUpdates(unittest.TestCase):
    def setUp(self):
        self.manifest = json.loads((p.ROOT / "extension" / "manifest.json").read_text(encoding="utf-8"))
        self.gecko = self.manifest["browser_specific_settings"]["gecko"]

    def test_datei_passt_zur_signierten_erweiterung(self):
        with tempfile.TemporaryDirectory() as tmp:
            xpi = Path(tmp) / "Velo-Firefox.xpi"
            xpi.write_bytes(b"signiert")
            file = p.firefox_updates(xpi, "v9.8.7", self.manifest)
            [entry] = json.loads(file.read_text(encoding="utf-8"))["addons"][self.gecko["id"]]["updates"]
        self.assertEqual(entry["version"], self.manifest["version"])
        # Fester Ort dieser Version: "latest" zeigt spaeter auf eine andere Datei
        self.assertEqual(entry["update_link"], f"https://github.com/{p.REPO}/releases/download/v9.8.7/Velo-Firefox.xpi")
        self.assertEqual(entry["update_hash"], "sha256:" + hashlib.sha256(b"signiert").hexdigest())
        self.assertEqual(entry["applications"]["gecko"]["strict_min_version"], self.gecko["strict_min_version"])

    def test_erweiterung_fragt_genau_diese_datei_ab(self):
        self.assertEqual(self.gecko["update_url"], f"https://github.com/{p.REPO}/releases/latest/download/{p.FIREFOX_UPDATES}")


if __name__ == "__main__":
    unittest.main()
