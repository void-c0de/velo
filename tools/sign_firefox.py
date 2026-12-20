"""Signiert die Erweiterung bei Mozilla (Kanal "nicht gelistet") -> dauerhaft installierbare .xpi.

Voraussetzung: kostenloses Konto auf addons.mozilla.org und API-Schluessel von
https://addons.mozilla.org/developers/addon/api/key/ als Umgebungsvariablen:
    $env:AMO_JWT_ISSUER = "user:..."
    $env:AMO_JWT_SECRET = "..."
Aufruf:  python tools/sign_firefox.py
Jede Signierung braucht eine neue Versionsnummer in extension/manifest.json.
"""
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "dist" / "firefox"


def user_env(name: str) -> str | None:
    """Erst Prozess-Umgebung, dann dauerhafte Benutzer-Variable (HKCU\\Environment)."""
    v = os.environ.get(name)
    if v or sys.platform != "win32":
        return v
    import winreg

    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, "Environment") as k:
            return winreg.QueryValueEx(k, name)[0]
    except OSError:
        return None


def main() -> None:
    key, secret = user_env("AMO_JWT_ISSUER"), user_env("AMO_JWT_SECRET")
    if not key or not secret:
        sys.exit("AMO_JWT_ISSUER und AMO_JWT_SECRET fehlen (siehe Kopf dieser Datei).")
    with tempfile.TemporaryDirectory() as tmp:
        src = Path(tmp) / "ext"
        shutil.copytree(ROOT / "extension", src, ignore=shutil.ignore_patterns("*.test.js", "node_modules", ".vite"))
        OUT.mkdir(parents=True, exist_ok=True)
        cmd = [
            "npx", "--yes", "web-ext", "sign",
            "--channel", "unlisted",
            "--source-dir", str(src),
            "--artifacts-dir", str(OUT),
        ]
        # Schluessel nur per Umgebung: npx schreibt die ganze Befehlszeile in die Ausgabe
        env = {**os.environ, "WEB_EXT_API_KEY": key, "WEB_EXT_API_SECRET": secret}
        r = subprocess.run(cmd, shell=sys.platform == "win32", env=env)
        if r.returncode != 0:
            sys.exit("Signieren fehlgeschlagen")
    print("Signierte Erweiterung:", *OUT.glob("*.xpi"))


if __name__ == "__main__":
    main()
