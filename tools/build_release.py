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
import zipfile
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


# Gehoeren nicht in die ausgelieferte Erweiterung
EXTENSION_SKIP = shutil.ignore_patterns("*.test.js", "node_modules", ".vite")


def differences(xpi: zipfile.ZipFile, folder: Path) -> list[str]:
    """Dateien, die in der xpi anders sind als im Ordner. Zeilenenden und Manifest-Format zählen nicht."""
    def normal(name: str, data: bytes):
        return json.loads(data) if name == "manifest.json" else data.replace(b"\r\n", b"\n")

    signed = {n: normal(n, xpi.read(n)) for n in xpi.namelist() if not n.startswith("META-INF/") and not n.endswith("/")}
    ours = {}
    for path in folder.rglob("*"):
        parts = path.relative_to(folder).parts
        if path.is_file() and not any(EXTENSION_SKIP(None, [p]) for p in parts):
            name = "/".join(parts)
            ours[name] = normal(name, path.read_bytes())
    return sorted(n for n in signed.keys() | ours.keys() if signed.get(n) != ours.get(n))


def prepare_extension(side: Path, velo: str, root: Path = ROOT) -> dict[str, str]:
    """Legt die signierte Firefox-Datei und den Chromium-Ordner bereit, damit es ohne Netz geht.

    Ergebnis: Quelle (ab app/src-tauri) -> Ziel neben dem Programm. Die Firefox-Datei heißt in jeder
    Velo-Version (`velo`) anders: Hält ein Programm die alte offen, scheitert das Update sonst an ihr.
    """
    version = json.loads((root / "extension" / "manifest.json").read_text(encoding="utf-8"))["version"]
    xpi = root / "dist" / "firefox" / f"Velo-{version}.xpi"
    if not xpi.is_file():
        sys.exit(
            f"Die signierte Firefox-Erweiterung {version} fehlt: {xpi.relative_to(root)}\n"
            "Zuerst signieren: python tools/sign_firefox.py"
        )
    with zipfile.ZipFile(xpi) as z:
        if "META-INF/mozilla.rsa" not in z.namelist():
            sys.exit(f"{xpi.name} ist nicht von Mozilla signiert.")
        if json.loads(z.read("manifest.json"))["version"] != version:
            sys.exit(f"{xpi.name} enthält eine andere Version als {version}.")
        changed = differences(z, root / "extension")
    if changed:
        sys.exit(
            f"{xpi.name} hat einen anderen Inhalt als extension/: {', '.join(changed)}\n"
            "Version in extension/manifest.json erhöhen und neu signieren: python tools/sign_firefox.py"
        )
    output = side / "extension"
    if output.exists():
        shutil.rmtree(output)
    shutil.copytree(root / "extension", output / "chromium", ignore=EXTENSION_SKIP)
    shutil.copy2(xpi, output / "velo.xpi")
    names = {"velo.xpi": f"velo-{velo}.xpi"}
    files = sorted(p.relative_to(output).as_posix() for p in output.rglob("*") if p.is_file())
    return {f"binaries/extension/{f}": f"erweiterung/{names.get(f, f)}" for f in files}


def prepare_archiver(side: Path) -> dict[str, str]:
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

    return {f"binaries/archive/{name}": f"archive/{name}" for name in ARCHIVE_RESOURCES}


def write_config(side: Path, resources: dict[str, str]) -> Path:
    config = side / "velo-release.json"
    config.write_text(
        json.dumps({"bundle": {"resources": resources, "createUpdaterArtifacts": True}}),
        encoding="utf-8",
    )
    return config


def prepare_host(side: Path) -> None:
    side.mkdir(parents=True, exist_ok=True)
    run(["cargo", "build", "--release", "-p", "velo-host"], ROOT)
    shutil.copy2(TARGET / "release" / "velo-host.exe", side / f"velo-host-{TRIPLE}.exe")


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
    side = ROOT / "app" / "src-tauri" / "binaries"
    side.mkdir(exist_ok=True)
    # Zuerst: Fehlt die Datei, soll das nicht erst nach dem langen Bauen auffallen
    tauri_config = json.loads((ROOT / "app" / "src-tauri" / "tauri.conf.json").read_text(encoding="utf-8"))
    version = tauri_config["version"]
    extension = prepare_extension(side, version)
    prepare_host(side)
    config = write_config(side, prepare_archiver(side) | extension)
    run(["npm", "run", "tauri", "build", "--", "--config",
         config.relative_to(ROOT / "app").as_posix()], ROOT / "app")
    installer = TARGET / "release" / "bundle" / "nsis" / f"Velo_{version}_x64-setup.exe"
    signature = installer.with_suffix(".exe.sig")
    if not installer.is_file() or not signature.is_file():
        sys.exit("Der signierte Installer oder seine .sig-Datei fehlt.")
    print("Installer:", installer)
    print("Signatur:", signature)


if __name__ == "__main__":
    main()
