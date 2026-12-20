"""Aufruf: python -m unittest discover tools"""
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

import privacy_check as p


class Sperre(unittest.TestCase):
    checks = p.patterns(["geheimling", "abc"])

    def test_findet_namen_in_jeder_schreibweise(self):
        for data in (b"C:\\Users\\Geheimling\\x", "GEHEIMLING".encode("utf-16-le"), b"C:/Users/abc/x", "\\abc\\".encode("utf-16-le")):
            self.assertTrue(p.scan(data, self.checks), data)

    def test_kurze_woerter_nur_allein(self):
        self.assertEqual(p.scan(b"xabcx 1abc", self.checks), {})

    def test_findet_schluessel(self):
        self.assertTrue(p.scan(b"ghp_" + b"a" * 36, self.checks))
        self.assertTrue(p.scan(b"-----BEGIN PRIVATE " + b"KEY-----\n" + b"A" * 64, self.checks))

    def test_woerter_vom_rechner_und_aus_der_liste(self):
        with tempfile.TemporaryDirectory() as t:
            extra = Path(t) / "privat.txt"
            extra.write_text("Mail@Example.com\n\n", encoding="utf-8")
            words = p.private_words({"USERNAME": "Konto", "COMPUTERNAME": "PC-1"}, Path("C:/Users/Heim"), extra)
        self.assertEqual(words, ["heim", "konto", "mail@example.com", "pc-1"])

    def test_geloeschtes_im_verlauf_und_falscher_absender(self):
        with tempfile.TemporaryDirectory() as t:
            repo = Path(t)

            def commit(mail):
                p.git("add", "-A", cwd=repo)
                p.git("-c", f"user.name={p.ALIAS}", "-c", f"user.email={mail}", "commit", "-qm", "x", cwd=repo)

            p.git("init", "-q", cwd=repo)
            (repo / "a.txt").write_text("harmlos")
            commit("1+x@users.noreply.github.com")
            self.assertEqual(p.check_git(self.checks, repo), [])
            (repo / "a.txt").write_text("geheimling")
            commit("1+x@users.noreply.github.com")
            (repo / "a.txt").write_text("wieder harmlos")
            commit("echt@example.com")
            bad = p.check_git(self.checks, repo)
            self.assertEqual(len(bad), 2, bad)

    def test_schaut_in_archive(self):
        with tempfile.TemporaryDirectory() as t:
            f = Path(t) / "a.zip"
            with zipfile.ZipFile(f, "w", zipfile.ZIP_DEFLATED) as z:
                z.writestr("b.txt", "geheimling " * 50)
            self.assertTrue(p.check_files([f], self.checks))


if __name__ == "__main__":
    unittest.main()
