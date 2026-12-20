"""Aufruf: python -m unittest discover tools"""
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import build_release as b


class Erweiterung(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.side = self.root / "binaries"
        self.side.mkdir()
        ext = self.root / "extension"
        (ext / "icons").mkdir(parents=True)
        (ext / "manifest.json").write_text(json.dumps({"version": "1.2.3"}), encoding="utf-8")
        for name in ("background.js", "background.test.js", "icons/32.png"):
            (ext / name).write_text("x", encoding="utf-8")

    def xpi(self, version="1.2.3", signed=True, **files):
        path = self.root / "dist" / "firefox" / "Velo-1.2.3.xpi"
        path.parent.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(path, "w") as z:
            # Mozilla formatiert das Manifest neu
            z.writestr("manifest.json", json.dumps({"version": version}, indent=2))
            for name, text in {"background.js": "x", "icons/32.png": "x", **files}.items():
                if text is not None:
                    z.writestr(name, text)
            if signed:
                z.writestr("META-INF/mozilla.rsa", "x")

    def test_legt_beides_bereit(self):
        self.xpi()
        (self.side / "extension").mkdir()
        (self.side / "extension" / "alt.js").write_text("x", encoding="utf-8")
        got = b.prepare_extension(self.side, "7.8.9", self.root)
        self.assertEqual(
            sorted(got.values()),
            ["erweiterung/chromium/background.js", "erweiterung/chromium/icons/32.png", "erweiterung/chromium/manifest.json", "erweiterung/velo-7.8.9.xpi"],
        )
        for source in got:
            self.assertTrue((self.root / source).is_file(), source)

    def test_klare_meldung(self):
        for make, text in (
            (lambda: None, "sign_firefox.py"),
            (lambda: self.xpi(signed=False), "nicht von Mozilla signiert"),
            (lambda: self.xpi(version="1.2.2"), "andere Version"),
            # Gleiche Nummer, anderer Inhalt: Firefox bekaeme eine alte Fassung
            (lambda: self.xpi(**{"background.js": "alt"}), "background.js"),
            (lambda: self.xpi(**{"icons/32.png": None}), "icons/32.png"),
            (lambda: self.xpi(**{"weg.js": "x"}), "weg.js"),
        ):
            make()
            with self.assertRaises(SystemExit) as e:
                b.prepare_extension(self.side, "7.8.9", self.root)
            self.assertIn(text, str(e.exception))

    def test_zeilenenden_zaehlen_nicht(self):
        (self.root / "extension" / "background.js").write_bytes(b"a\r\nb")
        self.xpi(**{"background.js": "a\nb"})
        b.prepare_extension(self.side, "7.8.9", self.root)


if __name__ == "__main__":
    unittest.main()
