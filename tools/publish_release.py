"""Veröffentlicht eine neue Velo-Version, damit installierte Velos sie als Update finden.

Aufruf:  python tools/publish_release.py 0.2.0 "Kurze Beschreibung der Neuerungen"

Ablauf: Version setzen, Tests, signierten Installer bauen, committen, auf private Daten prüfen,
taggen, pushen, GitHub-Release mit Installer, Signatur und Erweiterungen anlegen.
Die Firefox-Erweiterung muss vorher signiert sein (tools/sign_firefox.py). Ein Push allein löst kein Update aus.
"""
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from build_release import prepare_host

ROOT = Path(__file__).resolve().parent.parent
APP = ROOT / "app"
REPO = "void-c0de/velo"
# Diese Datei fragt Firefox ab (update_url im Manifest). Sie gehört zu jedem Release.
FIREFOX_UPDATES = "firefox-updates.json"


def run(*cmd: str, cwd: Path = ROOT) -> None:
    print("»", " ".join(cmd), flush=True)
    exe = shutil.which(cmd[0]) or cmd[0]
    if subprocess.run([exe, *cmd[1:]], cwd=cwd).returncode != 0:
        sys.exit(f"Fehlgeschlagen: {' '.join(cmd)}")


def output(*cmd: str) -> str:
    return subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", check=True).stdout.strip()


def parse(version: str) -> tuple[int, ...]:
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        sys.exit("Version bitte als X.Y.Z angeben.")
    return tuple(map(int, version.split(".")))


def replace_once(path: Path, pattern: str, new: str) -> None:
    text = path.read_bytes().decode("utf-8")
    text, n = re.subn(pattern, lambda m: m[1] + new + m[2], text, count=1, flags=re.M)
    if n != 1:
        sys.exit(f"Versionsnummer nicht gefunden: {path}")
    path.write_bytes(text.encode("utf-8"))


def firefox_updates(xpi: Path, tag: str, manifest: dict) -> Path:
    """Sagt Firefox, welche Fassung es gibt und wo sie liegt."""
    gecko = manifest["browser_specific_settings"]["gecko"]
    update = {
        "version": manifest["version"],
        "update_link": f"https://github.com/{REPO}/releases/download/{tag}/{xpi.name}",
        "update_hash": f"sha256:{hashlib.sha256(xpi.read_bytes()).hexdigest()}",
        "applications": {"gecko": {"strict_min_version": gecko["strict_min_version"]}},
    }
    file = xpi.with_name(FIREFOX_UPDATES)
    file.write_text(json.dumps({"addons": {gecko["id"]: {"updates": [update]}}}, indent=2), encoding="utf-8")
    return file


def extensions(out: Path, tag: str) -> list[Path]:
    """Erweiterung für Firefox (signiert) und als ZIP für Chrome, Edge, Brave und Opera."""
    source = ROOT / "extension"
    manifest = json.loads((source / "manifest.json").read_text(encoding="utf-8"))
    version = manifest["version"]
    signed = ROOT / "dist" / "firefox" / f"Velo-{version}.xpi"
    if not signed.is_file():
        sys.exit(f"Firefox-Erweiterung {version} ist noch nicht signiert: python tools/sign_firefox.py")
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp) / "Velo-Erweiterung"
        shutil.copytree(source, folder, ignore=shutil.ignore_patterns("*.test.js", "node_modules", ".vite"))
        chromium = shutil.make_archive(str(out / "Velo-Chromium"), "zip", tmp)
    xpi = Path(shutil.copy2(signed, out / "Velo-Firefox.xpi"))
    return [xpi, Path(chromium), firefox_updates(xpi, tag, manifest)]


def main() -> None:
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    version, notes = sys.argv[1], sys.argv[2]
    tag = f"v{version}"
    conf = APP / "src-tauri" / "tauri.conf.json"
    current = json.loads(conf.read_text(encoding="utf-8"))["version"]

    if output("git", "status", "--porcelain"):
        sys.exit("Es gibt uncommittete Änderungen. Bitte zuerst committen.")
    if output("git", "branch", "--show-current") != "main":
        sys.exit("Releases nur vom Branch main.")
    run("git", "fetch", "origin", "main", "--tags")
    if output("git", "rev-list", "HEAD..origin/main"):
        sys.exit("origin/main ist weiter als der lokale Stand. Bitte zuerst abgleichen.")
    if output("git", "tag", "--list", tag):
        sys.exit(f"{tag} gibt es schon.")
    if parse(version) <= parse(current):
        sys.exit(f"Die neue Version muss höher als {current} sein.")

    out = ROOT / "dist" / "installer"
    out.mkdir(parents=True, exist_ok=True)
    extras = extensions(out, tag)

    replace_once(conf, r'^(  "version": ")[^"]+(")', version)
    replace_once(APP / "src-tauri" / "Cargo.toml", r'^(version = ")[^"]+(")', version)
    run("npm", "version", version, "--no-git-tag-version", "--allow-same-version", cwd=APP)

    # Beim Bauen legt Tauri diese Kopie neben die Programme. Eine alte landete sonst in den Tests.
    prepare_host(APP / "src-tauri" / "binaries")
    run("cargo", "test", "--workspace")
    run("cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings")
    run("npm", "run", "check", cwd=APP)
    run("npx", "vitest", "run", cwd=APP)
    run(sys.executable, "tools/build_release.py")

    built = ROOT / "target" / "release" / "bundle" / "nsis" / f"Velo_{version}_x64-setup.exe"
    files = [*(shutil.copy2(f, out) for f in (built, built.with_suffix(".exe.sig"))), *extras]

    run("git", "commit", "-aqm", f"Version {version}")
    # Muss nach dem Commit laufen, damit auch er geprüft ist. Programme, Installer und Verlauf.
    programs = [ROOT / "target" / "release" / name for name in ("velo.exe", "velo-host.exe")]
    run(sys.executable, "tools/privacy_check.py", *map(str, [*files, *programs]))
    run("git", "tag", tag)
    run("git", "push", "--atomic", "origin", "main", tag)
    run("gh", "release", "create", tag, *map(str, files), "--repo", REPO, "--verify-tag", "--latest",
        "--title", f"Velo {version}", "--notes", notes)
    print(f"Velo {version} ist veröffentlicht.")


if __name__ == "__main__":
    main()
