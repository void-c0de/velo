"""Aktualisiert sich die Erweiterung in echten Browsern von selbst? (eigenes Profil, unsichtbar)

Aufruf:  python tools/e2e_update.py [--edge]     (ohne Angabe: Firefox)
Edge: Der Ordner bekommt eine neuere Fassung, wie nach einem Velo-Update.
Firefox: Eine ältere signierte Fassung aus dist/firefox findet über die Update-Datei die neueste.
Das installierte Velo und die normalen Browser-Profile bleiben unberührt.
"""
import functools
import http.server
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import winreg
import zipfile
from pathlib import Path

from publish_release import FIREFOX_UPDATES, firefox_updates

ROOT = Path(__file__).resolve().parent.parent
HOST = "com.velo.e2eupdate"
KEY = rf"Software\Microsoft\Edge\NativeMessagingHosts\{HOST}"
NATIVE = r'''
import json, struct, sys
i, o = sys.stdin.buffer, sys.stdout.buffer
m = json.loads(i.read(struct.unpack("<I", i.read(4))[0]))
with open(sys.argv[1], "a") as f: f.write((m.get("from") or {}).get("version", "?") + "\n")
o.write(struct.pack("<I", 11) + b'{"ok":true}'); o.flush()
'''


def program(*places: tuple[str, str]) -> str:
    found = next((p for env, rest in places if (p := Path(os.environ[env]) / rest).exists()), None)
    return str(found) if found else sys.exit("Browser nicht gefunden.")


def wait(what, seconds: float):
    end = time.time() + seconds
    while time.time() < end:
        if got := what():
            return got
        time.sleep(0.25)
    return None


def edge(tmp: Path, procs: list) -> dict[str, bool]:
    ext, log = tmp / "ext", tmp / "gemeldet"
    shutil.copytree(ROOT / "extension", ext, ignore=shutil.ignore_patterns("*.test.js", "node_modules", ".vite"))
    lib = ext / "lib.js"
    lib.write_text(lib.read_text(encoding="utf-8").replace('"com.velo.app"', f'"{HOST}"'), encoding="utf-8")
    (tmp / "host.py").write_text(NATIVE)
    (tmp / "host.bat").write_text(f'@echo off\r\n"{sys.executable}" -u "{tmp / "host.py"}" "{log}"\r\n', encoding="utf-8")
    ext_id = (ROOT / "tools" / "extension-id.txt").read_text().strip()
    (tmp / "host.json").write_text(json.dumps({"name": HOST, "description": "Velo E2E", "path": str(tmp / "host.bat"), "type": "stdio",
                                               "allowed_origins": [f"chrome-extension://{ext_id}/"]}))
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, KEY) as k:
        winreg.SetValueEx(k, "", 0, winreg.REG_SZ, str(tmp / "host.json"))
    exe = program(("ProgramFiles(x86)", r"Microsoft\Edge\Application\msedge.exe"), ("ProgramFiles", r"Microsoft\Edge\Application\msedge.exe"))
    prefs = tmp / "profil" / "Default" / "Preferences"
    prefs.parent.mkdir(parents=True)
    prefs.write_text(json.dumps({"extensions": {"ui": {"developer_mode": True}}}))
    manifest = ext / "manifest.json"
    data = json.loads(manifest.read_text(encoding="utf-8"))
    old, new = data["version"], "99.0.0"
    # Neue Dateien liegen kurz nach dem Start im Ordner: die laufende Fassung prueft dann erneut
    back = ext / "background.js"
    text = back.read_text(encoding="utf-8")
    assert text.count("30 * 60_000") == 1
    back.write_text(text.replace("30 * 60_000", "3_000"), encoding="utf-8")
    procs.append(subprocess.Popen([exe, f"--user-data-dir={tmp / 'profil'}", f"--load-extension={ext}", "--headless=new", "--no-first-run",
                                   "--no-default-browser-check", "--disable-sync", "--remote-debugging-port=0",
                                   "--disable-features=DisableLoadExtensionCommandLineSwitch", "about:blank"],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    said = lambda: log.read_text().split() if log.exists() else []
    first = wait(lambda: old in said(), 60)
    manifest.write_text(json.dumps({**data, "version": new}), encoding="utf-8")
    then = wait(lambda: new in said(), 60)
    time.sleep(20)  # ein zweites Neuladen fiele hier auf
    print("Info: gemeldet:", *said())
    return {f"{old} meldet sich": bool(first), "lädt sich nach dem Velo-Update selbst neu": bool(then), "und nur einmal": said().count(new) == 1}


class Marionette:
    """Fernsteuerung, die Firefox mitbringt."""

    def __init__(self, port: int):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=90)
        self.n = 0
        self.read()

    def read(self):
        size = b""
        while (c := self.sock.recv(1)) != b":":
            size += c
        data = b""
        while len(data) < int(size):
            data += self.sock.recv(int(size) - len(data))
        return json.loads(data)

    def call(self, name: str, **args):
        self.n += 1
        raw = json.dumps([0, self.n, name, args]).encode()
        self.sock.sendall(str(len(raw)).encode() + b":" + raw)
        _, _, error, value = self.read()
        if error:
            raise RuntimeError(f"{name}: {error['message']}")
        return value

    def script(self, code: str, *args):
        head = 'const { AddonManager, AddonManagerPrivate } = ChromeUtils.importESModule("resource://gre/modules/AddonManager.sys.mjs");'
        code = f"const done = arguments[arguments.length - 1]; (async () => {{ {head} {code} }})().then((v) => done([v ?? null]), (e) => done(String(e)));"
        value = self.call("WebDriver:ExecuteAsyncScript", script=code, args=list(args))["value"]
        return value[0] if isinstance(value, list) else sys.exit(f"Skript in Firefox: {value}")


def own_address(xpi: Path) -> bool:
    with zipfile.ZipFile(xpi) as z:
        return "update_url" in json.loads(z.read("manifest.json"))["browser_specific_settings"]["gecko"]


def firefox(tmp: Path, procs: list) -> dict[str, bool]:
    signed = sorted((ROOT / "dist" / "firefox").glob("Velo-*.xpi"), key=lambda p: [int(n) for n in p.stem[5:].split(".")])
    # Ab 0.2.6 fragt die Erweiterung fest GitHub. Nur aeltere lassen sich auf die Testadresse lenken.
    signed = [p for p in signed[:-1] if not own_address(p)][-1:] + signed[-1:]
    if len(signed) < 2:
        sys.exit("Zwei signierte Fassungen in dist/firefox nötig.")
    old, new = (p.stem[5:] for p in signed)
    web = tmp / "web"
    web.mkdir()
    xpi = Path(shutil.copy2(signed[1], web / "Velo-Firefox.xpi"))
    with zipfile.ZipFile(xpi) as z:
        manifest = json.loads(z.read("manifest.json"))
    hits: list[str] = []

    class Handler(http.server.SimpleHTTPRequestHandler):
        def log_message(self, _format: str, *args: object) -> None:
            hits.append(str(args[0]))

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Handler, directory=str(web)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    # Dieselbe Datei wie im Release, nur der Ort ist der lokale
    updates = firefox_updates(xpi, "v0.0.0", manifest)
    data = json.loads(updates.read_text(encoding="utf-8"))
    data["addons"]["velo@velo.app"]["updates"][0]["update_link"] = f"{base}/{xpi.name}"
    updates.write_text(json.dumps(data), encoding="utf-8")
    profile = tmp / "profil"
    profile.mkdir()
    prefs = {"marionette.port": 0, "extensions.checkUpdateSecurity": False, "extensions.install.requireBuiltInCerts": False,
             "extensions.update.requireBuiltInCerts": False, "extensions.update.enabled": True, "extensions.update.autoUpdateDefault": True,
             # gilt fuer Fassungen ohne eigene Adresse
             "extensions.update.url": f"{base}/{FIREFOX_UPDATES}", "extensions.update.background.url": f"{base}/{FIREFOX_UPDATES}",
             "app.update.disabledForTesting": True, "datareporting.policy.dataSubmissionEnabled": False}
    (profile / "user.js").write_text("".join(f"user_pref({json.dumps(k)}, {json.dumps(v)});\n" for k, v in prefs.items()))
    exe = program(("ProgramFiles", r"Mozilla Firefox\firefox.exe"), ("LOCALAPPDATA", r"Mozilla Firefox\firefox.exe"))
    # Die signierte Erweiterung ruft den echten Host: Er soll das laufende Velo nicht erreichen
    env = {**os.environ, "MOZ_REMOTE_ALLOW_SYSTEM_ACCESS": "1", "VELO_PIPE": r"\\.\pipe\velo-e2e-niemand", "VELO_DATA": str(tmp / "daten")}
    procs.append(subprocess.Popen([exe, "-headless", "-no-remote", "-profile", str(profile), "-marionette"],
                                  env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    active = profile / "MarionetteActivePort"
    if not wait(lambda: active.exists() and active.read_text().strip(), 120):
        sys.exit("Firefox startet nicht.")
    m = Marionette(int(active.read_text()))
    m.call("WebDriver:NewSession", capabilities={})
    m.call("Marionette:SetContext", value="chrome")
    get = 'const a = await AddonManager.getAddonByID("velo@velo.app"); '
    version = lambda: m.script(get + "return a?.version;")
    m.call("Addon:Install", path=str(signed[0]), temporary=False)
    before = version()
    m.script("await AddonManagerPrivate.backgroundUpdateCheck();")
    after = wait(lambda: version() == new, 60)
    enabled = m.script(get + "return a.isActive && a.signedState > 0;")
    # Die Fassung von jetzt, unsigniert und nur voruebergehend: kennt sie ihre Adresse?
    ext = tmp / "ext"
    shutil.copytree(ROOT / "extension", ext, ignore=shutil.ignore_patterns("*.test.js", "node_modules", ".vite"))
    m.call("Addon:Install", path=str(ext), temporary=True)
    url = json.loads((ext / "manifest.json").read_text(encoding="utf-8"))["browser_specific_settings"]["gecko"]["update_url"]
    known = m.script(get + "return a.updateURL;")
    print("Info:", before, "->", new, *hits)
    server.shutdown()
    return {f"{old} ist installiert": before == old, f"Firefox holt {new} von selbst": bool(after), "und sie ist aktiv und signiert": bool(enabled),
            "die jetzige Fassung kennt ihre Update-Adresse": known == url}


def main() -> None:
    sys.stdout.reconfigure(encoding="utf-8")
    tmp = Path(tempfile.mkdtemp(prefix="velo-e2e-"))
    procs: list[subprocess.Popen] = []
    try:
        checks = (edge if "--edge" in sys.argv[1:] else firefox)(tmp, procs)
    finally:
        for p in procs:  # nur den selbst gestarteten Prozessbaum beenden
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(p.pid)], capture_output=True)
        try:
            winreg.DeleteKey(winreg.HKEY_CURRENT_USER, KEY)
        except FileNotFoundError:
            pass
        for _ in range(40):
            shutil.rmtree(tmp, ignore_errors=True)
            if not tmp.exists():
                break
            time.sleep(0.5)
        else:
            print(f"Nicht aufgeräumt: {tmp}")
    for name, ok in checks.items():
        print("OK    " if ok else "FEHLER", name)
    if not all(checks.values()):
        sys.exit(1)


if __name__ == "__main__":
    main()
