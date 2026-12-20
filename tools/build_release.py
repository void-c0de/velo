"""Baut den Velo-Installer (NSIS, ohne Adminrechte).

Aufruf:  python tools/build_release.py
Ergebnis: target/release/bundle/nsis/Velo_<version>_x64-setup.exe
"""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.request import urlretrieve

ROOT = Path(__file__).resolve().parent.parent
TARGET = ROOT / "target"
TRIPLE = "x86_64-pc-windows-msvc"


def run(cmd: list[str], cwd: Path) -> None:
    print("»", " ".join(cmd), flush=True)
    r = subprocess.run(cmd, cwd=cwd, shell=sys.platform == "win32")
    if r.returncode != 0:
        sys.exit(f"Fehlgeschlagen ({r.returncode}): {' '.join(cmd)}")


SEVEN_ZIP_VERSION = "26.06"
SEVEN_ZIP_ASSETS = {
    "7z2606-extra.7z": "396c180f12d2247c24b0b1fcd482c6fc2a2700f61211ffede1061dd971f5e104",
    "7z2606-x64.exe": "9b697f65ecc2d9b0152f5ee96d72dde522a7827690349d9307935dacf40f42ec",
}
ARCHIVE_RESOURCES = ("7z.exe", "7z.dll", "License.txt")


def prepare_archiver(side: Path) -> Path:
    with tempfile.TemporaryDirectory(prefix="velo-7zip-") as tmp:
        staging = Path(tmp)
        for name, checksum in SEVEN_ZIP_ASSETS.items():
            package = staging / name
            urlretrieve(
                f"https://github.com/ip7z/7zip/releases/download/{SEVEN_ZIP_VERSION}/{name}",
                package,
            )
            if hashlib.sha256(package.read_bytes()).hexdigest() != checksum:
                sys.exit(f"Prüfsumme für {name} stimmt nicht.")
        extra, installer = SEVEN_ZIP_ASSETS
        subprocess.run(["tar.exe", "-xf", extra], cwd=staging, check=True)
        subprocess.run(
            [str(staging / "x64" / "7za.exe"), "e", "-y", installer, *ARCHIVE_RESOURCES],
            cwd=staging, check=True,
        )
        output = side / "archive"
        output.mkdir(exist_ok=True)
        for name in ARCHIVE_RESOURCES:
            shutil.copy2(staging / name, output / name)

    config = side / "velo-release.json"
    resources = {f"binaries/archive/{name}": f"archive/{name}" for name in ARCHIVE_RESOURCES}
    config.write_text(
        json.dumps({"bundle": {"resources": resources, "createUpdaterArtifacts": True}}),
        encoding="utf-8",
    )
    return config


def main() -> None:
    if not os.environ.get("TAURI_SIGNING_PRIVATE_KEY"):
        key = ROOT / "schluessel" / "velo-updater.key"
        if not key.is_file():
            sys.exit("Der lokale Velo-Update-Signierschlüssel fehlt (TAURI_SIGNING_PRIVATE_KEY).")
        os.environ["TAURI_SIGNING_PRIVATE_KEY"] = str(key)
        os.environ.setdefault("TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "")
    # Rust schreibt Quellpfade ins Programm: der Ordner des Nutzers darf dort nicht stehen
    flags = [f"--remap-path-prefix={ROOT}=velo", f"--remap-path-prefix={Path.home()}=home"]
    os.environ["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    run(["cargo", "build", "--release", "-p", "velo-host"], ROOT)
    side = ROOT / "app" / "src-tauri" / "binaries"
    side.mkdir(exist_ok=True)
    shutil.copy2(TARGET / "release" / "velo-host.exe", side / f"velo-host-{TRIPLE}.exe")
    config = prepare_archiver(side)
    run(["npm", "run", "tauri", "build", "--", "--config",
         config.relative_to(ROOT / "app").as_posix()], ROOT / "app")
    tauri_config = json.loads((ROOT / "app" / "src-tauri" / "tauri.conf.json").read_text(encoding="utf-8"))
    version = tauri_config["version"]
    installer = TARGET / "release" / "bundle" / "nsis" / f"Velo_{version}_x64-setup.exe"
    signature = installer.with_suffix(".exe.sig")
    if not installer.is_file() or not signature.is_file():
        sys.exit("Der signierte Installer oder seine .sig-Datei fehlt.")
    print("Installer:", installer)
    print("Signatur:", signature)


if __name__ == "__main__":
    main()
