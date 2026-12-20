"""Sperre vor jedem Hochladen: keine privaten Daten in Dateien, Commits und fertigen Programmen.

Aufruf:  python tools/privacy_check.py [--ref Commit] [Datei oder Ordner ...]

Geprüft werden alle Commits bis HEAD (oder bis `--ref`) samt Inhalt und Absender, dazu die genannten Dateien.
Installer werden vorher entpackt. Gesucht wird nach dem Windows-Namen, dem Rechnernamen, den
Wörtern aus `schluessel/privat.txt` (eins je Zeile, nicht im Git) und nach Schlüsseln.
Die Wörter selbst stehen nie in der Ausgabe. Ergebnis 1: Es gab Treffer, nichts hochladen.
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PRIVATE = ROOT / "schluessel" / "privat.txt"
ALIAS = "void-c0de"
KEYS = [
    rb"-----BEGIN [A-Z ]*PRIVATE KEY-----\s+[A-Za-z0-9+/=]{20}",
    rb"\bgh[pousr]_[A-Za-z0-9]{36}",
    rb"\bgithub_pat_[A-Za-z0-9_]{50}",
    rb"\buser:\d{5,}:\d{2,}\b",
]


def private_words(env=os.environ, home: Path = Path.home(), extra: Path = PRIVATE) -> list[str]:
    words = {home.name, env.get("USERNAME", ""), env.get("COMPUTERNAME", "")}
    if extra.is_file():
        words |= set(extra.read_text(encoding="utf-8-sig").splitlines())
    return sorted({w.strip().lower() for w in words if len(w.strip()) >= 3})


def patterns(words: list[str]) -> list[tuple[str, re.Pattern[bytes]]]:
    """Kurze Wörter zählen nur allein stehend, sonst schlägt jeder Zufall in Programmen an."""
    found = []
    for i, word in enumerate(words, 1):
        for coding in ("utf-8", "utf-16-le"):
            raw, gap = re.escape(word.encode(coding)), rb"\x00" if coding == "utf-16-le" else b""
            if len(word) < 5:
                raw = rb"(?<![A-Za-z0-9]" + gap + rb")" + raw + rb"(?![A-Za-z0-9]" + gap + rb")"
            found.append((f"privates Wort {i}", re.compile(raw, re.I)))
    return found + [("Schlüssel", re.compile(k)) for k in KEYS]


def scan(data: bytes, checks) -> dict[str, int]:
    hits: dict[str, int] = {}
    for name, pattern in checks:
        if n := len(pattern.findall(data)):
            hits[name] = hits.get(name, 0) + n
    return hits


def git(*args: str, cwd: Path = ROOT, data: bytes | None = None) -> bytes:
    return subprocess.run(["git", *args], cwd=cwd, input=data, capture_output=True, check=True).stdout


def check_git(checks, cwd: Path = ROOT, ref: str = "HEAD") -> list[str]:
    """Alles, was ein Push von `ref` hochlädt: Absender, Texte und jede Fassung jeder Datei."""
    bad = []
    for line in git("log", "--format=%h%x00%an%x00%ae%x00%cn%x00%ce", ref, cwd=cwd).decode("utf-8").splitlines():
        commit, author, mail, committer, cmail = line.split("\0")
        if not (author == committer == ALIAS and all(m.endswith("@users.noreply.github.com") for m in (mail, cmail))):
            bad.append(f"Commit {commit}: Absender ist nicht {ALIAS} mit GitHub-Adresse")
    objects = git("rev-list", "--objects", ref, cwd=cwd).decode("utf-8", "replace").splitlines()
    names = dict((o.split(" ", 1) + [""])[:2] for o in objects)
    out, pos = git("cat-file", "--batch", cwd=cwd, data="\n".join(names).encode() + b"\n"), 0
    for oid, name in names.items():
        end = out.index(b"\n", pos)
        size = int(out[pos:end].split()[2])
        body = name.encode() + b"\n" + out[end + 1:end + 1 + size]
        pos = end + size + 2
        bad += [f"Git {oid[:8]} {name}: {n}x {what}" for what, n in scan(body, checks).items()]
    return bad


def seven_zip() -> str:
    places = [os.environ.get("VELO_7ZIP"), shutil.which("7z"), r"C:\Program Files\7-Zip\7z.exe",
              *map(str, sorted(ROOT.glob("app/src-tauri/binaries/archive/7z.exe")))]
    exe = next((p for p in places if p and Path(p).is_file()), None)
    return exe or sys.exit("7-Zip fehlt, der Installer lässt sich nicht prüfen.")


def check_files(paths: list[Path], checks) -> list[str]:
    bad = []
    for path in paths:
        if not path.exists():
            sys.exit(f"Nicht gefunden: {path.name}")
        for f in [path] if path.is_file() else (p for p in path.rglob("*") if p.is_file()):
            bad += [f"{f.name}: {n}x {what}" for what, n in scan(f.name.encode() + b"\n" + f.read_bytes(), checks).items()]
            if f.name.endswith("-setup.exe") or f.suffix in (".xpi", ".zip"):
                with tempfile.TemporaryDirectory() as tmp:
                    done = subprocess.run([seven_zip(), "x", "-y", f"-o{tmp}", str(f)], capture_output=True)
                    inner = [p for p in Path(tmp).rglob("*") if p.is_file()]
                    if done.returncode or not inner:
                        sys.exit(f"{f.name} lässt sich nicht entpacken und damit nicht prüfen.")
                    bad += [f"{f.name} > {b}" for b in check_files(inner, checks)]
    return bad


def main() -> None:
    words = private_words()
    checks = patterns(words)
    args = sys.argv[1:]
    ref = "HEAD"
    if args[:1] == ["--ref"]:
        ref, args = args[1], args[2:]
    bad = check_git(checks, ref=ref) + check_files([Path(a) for a in args], checks)
    if bad:
        print(*bad[:60], f"{len(bad)} Treffer. Nichts hochladen.", sep="\n")
        sys.exit(1)
    print(f"Sauber: {len(words)} private Wörter und {len(KEYS)} Schlüsselmuster geprüft, 0 Treffer.")


if __name__ == "__main__":
    main()
