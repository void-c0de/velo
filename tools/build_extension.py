"""Baut die Browser-Erweiterung + Native-Host-Manifeste nach dist/.

Aufruf:  python tools/build_extension.py [debug|release]
Danach:  powershell -ExecutionPolicy Bypass -File dist/register.ps1
"""
import json
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
PROFILE = sys.argv[1] if len(sys.argv) > 1 else "debug"
HOST_EXE = ROOT / "target" / PROFILE / "velo-host.exe"
EXT_ID = (ROOT / "tools" / "extension-id.txt").read_text().strip()
HOST = "com.velo.app"

# Registry-Schluessel der Browser (HKCU). Opera/Vivaldi/Brave lesen auch den Chrome-Schluessel.
CHROMIUM_KEYS = [
    r"Software\Google\Chrome\NativeMessagingHosts",
    r"Software\Microsoft\Edge\NativeMessagingHosts",
    r"Software\Chromium\NativeMessagingHosts",
    r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts",
]
FIREFOX_KEY = r"Software\Mozilla\NativeMessagingHosts"


def main() -> None:
    if not HOST_EXE.exists():
        sys.exit(f"Host fehlt: {HOST_EXE} (zuerst: cargo build -p velo-host)")
    ext = DIST / "extension"
    if ext.exists():
        shutil.rmtree(ext)
    shutil.copytree(
        ROOT / "extension",
        ext,
        ignore=shutil.ignore_patterns("*.test.js", "node_modules", ".vite"),
    )
    base = {"name": HOST, "description": "Velo Download-Manager", "path": str(HOST_EXE), "type": "stdio"}
    chrome = dict(base, allowed_origins=[f"chrome-extension://{EXT_ID}/"])
    firefox = dict(base, allowed_extensions=["velo@velo.app"])
    (DIST / f"{HOST}.chrome.json").write_text(json.dumps(chrome, indent=2), encoding="utf-8")
    (DIST / f"{HOST}.firefox.json").write_text(json.dumps(firefox, indent=2), encoding="utf-8")

    lines = ["# Registriert den Velo-Host fuer alle Browser (nur aktueller Benutzer)."]
    for k in CHROMIUM_KEYS:
        lines.append(f"New-Item -Force -Path 'HKCU:\\{k}\\{HOST}' -Value '{DIST / (HOST + '.chrome.json')}' | Out-Null")
    lines.append(f"New-Item -Force -Path 'HKCU:\\{FIREFOX_KEY}\\{HOST}' -Value '{DIST / (HOST + '.firefox.json')}' | Out-Null")
    lines.append("Write-Host 'Velo-Host registriert.'")
    (DIST / "register.ps1").write_text("\r\n".join(lines) + "\r\n", encoding="utf-8-sig")

    un = ["# Entfernt die Velo-Host-Registrierung."]
    for k in CHROMIUM_KEYS + [FIREFOX_KEY]:
        un.append(f"Remove-Item -ErrorAction SilentlyContinue -Path 'HKCU:\\{k}\\{HOST}'")
    un.append("Write-Host 'Velo-Host entfernt.'")
    (DIST / "unregister.ps1").write_text("\r\n".join(un) + "\r\n", encoding="utf-8-sig")
    print(f"Erweiterung: {ext}")
    print(f"ID (Chrome/Edge/Opera): {EXT_ID}")
    print(f"Host: {HOST_EXE}")


if __name__ == "__main__":
    main()
