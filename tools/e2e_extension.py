"""Ende-zu-Ende-Test der Erweiterung in einem echten Browser (eigenes Profil, unsichtbar).

Aufruf:  python tools/e2e_extension.py [--edge]     (ohne Angabe: Firefox)
Startet lokale Testseiten und einen nachgebauten Velo-Host unter eigenem Namen
(com.velo.e2e). Das installierte Velo und die normalen Browser-Profile bleiben unberührt.

Ablauf: 1. ohne VPN-Wahl, 2. Velo sperrt einzelne Aufträge, 3. VPN fehlt ganz, 4. der Host stürzt ab.
Die Reihenfolge zählt: Nach der ersten Sperre weiß die Erweiterung, dass ein VPN gewählt ist.
"""
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
import winreg
from pathlib import Path
from urllib.parse import quote, urlparse

ROOT = Path(__file__).resolve().parent.parent
HOST = "com.velo.e2e"
EDGE = "--edge" in sys.argv[1:]
BROWSER = "Edge" if EDGE else "Firefox"
VENDOR = r"Microsoft\Edge" if EDGE else "Mozilla"
KEY = rf"Software\{VENDOR}\NativeMessagingHosts\{HOST}"
GOOD = {"js": "a" * 32, "captcha": "b" * 32, "link": "d" * 32, "popup": "e" * 32, "cdn": "f" * 32, "vpn": "9" * 32, "vpnklick": "8" * 32, "aus": "7" * 32,
        "einmal": "6" * 32, "blob": "5" * 32, "form": "4" * 32, "letzter": "3" * 32, "fremd": "2" * 32}
FAKE = "c" * 32
# Erst nach dem Absturz-Fall "aus" oeffnen: hier sperrt Velo, danach gilt ein VPN als gewaehlt
# "letzter" kommt zum Schluss: spaetere Tabs gingen sonst in seinem Fenster auf
BLOCKED = ["vpn", "vpnklick", "fremd", "letzter"]
# Diese Downloads behaelt der Browser, Velo bekommt sie nie
BROWSER_ONLY = {"blob", "form", "vpnklick", "letzter", "fremd"}
# Velo oeffnet nie zwei Tabs desselben Hosters gleichzeitig: jede Seite hat ihre eigene Adresse.
# Nur "link" und "popup" teilen sich absichtlich eine, um die Zuordnung zu pruefen.
IPS = {"js": 1, "captcha": 2, "link": 3, "popup": 3, "cdn": 4, "vpn": 5, "vpnklick": 6, "aus": 7, "fake": 8,
       "einmal": 9, "blob": 10, "form": 11, "letzter": 12, "fremd": 13, "steuer": 14}
# Fremder Dateiserver ohne HTTPS. Firefox loest den Namen selbst auf 127.0.0.1 auf.
CDN = "dateien.test"

NATIVE = r'''
import glob, json, os, struct, sys, time
log, good = sys.argv[1], set(sys.argv[2].split(","))
i, o = sys.stdin.buffer, sys.stdout.buffer
while True:
    n = i.read(4)
    if len(n) < 4: break
    m = json.loads(i.read(struct.unpack("<I", n)[0]))
    before = [json.load(open(p, encoding="utf-8")) for p in glob.glob(os.path.join(log, "*.json"))]
    # Viele Hosts laufen gleichzeitig: jede Nachricht bekommt eine eigene Datei, erst fertig mit ihrem Namen
    name = os.path.join(log, f"{time.time_ns()}-{os.getpid()}")
    with open(name, "w", encoding="utf-8") as f: json.dump({**m, "zeit": time.time()}, f)
    os.rename(name, name + ".json")
    with open(os.path.join(os.path.dirname(log), "modus")) as f: modus = f.read()
    ok = m.get("cmd") != "job" or m.get("token") in good
    clicked = m.get("event") == "clicked"
    vpn = (modus == "weg" or m.get("cmd") == "download" and m.get("job") == "9" * 32 or clicked and m.get("token") in ("8" * 32, "3" * 32)
           # fremd: das VPN faellt nach dem ersten Klick weg
           or clicked and m.get("token") == "2" * 32 and any(b.get("token") == "2" * 32 and b.get("event") == "clicked" for b in before))
    reply = {"ok": ok, "version": "e2e", "error": None if ok else "Unbekannter Auftrag"}
    if vpn: reply = {"ok": False, "blocked": True, "error": "VPN fehlt"}
    # einmal: Velo bekommt die Adresse nicht mehr
    elif m.get("cmd") == "download" and m.get("job") == "6" * 32: reply = {"ok": False, "error": "HTTP 403"}
    # wie keep.rs: alte Datei zur Seite legen, bei der Uebergabe zurueck
    p = m.get("path") if m.get("cmd") == "keep" else m.get("target")
    if m.get("cmd") == "keep":
        there = "schutzlos" not in p and os.path.exists(p) and os.path.getsize(p) > 0 and os.path.getmtime(p) * 1000 < m["since"]
        if there: os.replace(p, p + ".velo-alt")
        reply = {"ok": there}
    elif p and os.path.exists(p + ".velo-alt"): os.replace(p + ".velo-alt", p)
    r = json.dumps(reply).encode()
    # Velo ist abgestuerzt: keine Antwort, die Verbindung bricht ab
    if modus == "tot" or m.get("cmd") == "download" and m.get("job") == "7" * 32: sys.exit(1)
    o.write(struct.pack("<I", len(r)) + r); o.flush()
'''

# Nur in der Testkopie: oeffnet Tabs und Fenster, haelt Downloads an und setzt sie fort (wie der Nutzer)
HOOK = r'''
api.tabs.onUpdated.addListener(async (_, change) => {
  const code = /#befehl=(.+)$/.exec(change.url ?? "")?.[1];
  if (!code) return;
  const c = JSON.parse(atob(code));
  if (c.art === "tab") api.tabs.create({ url: c.url, active: false });
  if (c.art === "fenster") api.windows.create({ url: c.url });
  if (c.art === "ersetzen") api.downloads.download({ url: c.url, filename: c.name, conflictAction: "overwrite", saveAs: false });
  if (c.art === "pause" || c.art === "resume") {
    for (const d of await api.downloads.search({})) if (d.url.endsWith(c.url)) api.downloads[c.art](d.id);
  }
});
'''

PAGES = {
    # Knopf per JavaScript, Werbe-Tab, Countdown, zweiter Knopf, Link kommt per fetch
    "/js": """<h1>Film.rar</h1><a href="/premium" style="font-size:40px">Premium Download</a>
        <button id=b style="width:200px;height:50px">Free Download</button><script>
        b.onclick = () => { if (b.dataset.s) { fetch('/api').then(r => r.json()).then(j => location.href = j.url); return; }
          window.open('http://localhost:PORT/ad'); b.dataset.s = 1; b.disabled = true; let n = 3;
          const t = setInterval(() => { b.textContent = 'Wait ' + n + ' seconds'; if (n-- == 0) { clearInterval(t); b.textContent = 'Download'; b.disabled = false; } }, 1000); };
        </script>""",
    "/ad": "<h1>Werbung</h1><script>setInterval(() => fetch('/ad-lebt'), 500)</script>",
    # Captcha-Feld ohne Klasse, feste Zeitangabe auf dem Knopf, danach startet es von selbst: der "Nutzer" loest es nach 9 Sekunden, vorher darf nichts geklickt werden
    "/captcha": """<h1>Archiv.zip</h1><div style="width:300px;height:65px;background:#ccc"><input type=hidden name="cf-turnstile-response"></div>
        <button id=b style="width:270px;height:56px"><b>Free download</b><br><small>5 second wait, standard speed</small></button>
        <button onclick="fetch('/premium')" style="width:270px;height:56px"><b>Download now</b><br><small>Premium from $5.00/month</small></button>
        <script>let ok = false;
        setTimeout(() => { ok = true; document.querySelector('input').value = 'x'; }, 9000);
        b.onclick = () => { if (!ok) return fetch('/zu-frueh'); b.disabled = true; let n = 5;
          const t = setInterval(() => { b.textContent = 'Starting in ' + n + ' s'; if (n-- == 0) { clearInterval(t); location.href = '/get/captcha'; } }, 1000); };</script>""",
    # Weiterleitung wirft die Adresse weg, die Kennung muss ueberleben
    "/ziel": """<h1>Paket.7z</h1><a class=btn href="/get/link" style="display:inline-block;width:200px;height:50px">Herunterladen</a>""",
    # Erster Klick oeffnet nur Werbung, der zweite die Datei per Pop-up
    "/popup": """<h1>Spiel.part1.rar</h1><button id=b style="width:200px;height:50px">DOWNLOAD</button><script>let n = 0;
        b.onclick = () => { if (!n++) window.open('http://localhost:PORT/ad'); else window.open('/get/popup'); };</script>""",
    # Pop-up fuehrt auf einen fremden Dateiserver, Adresse wird erst nachtraeglich gesetzt
    "/cdn": """<h1>Musik.zip</h1><button id=b style="width:200px;height:50px">Download</button><script>
        b.onclick = () => { const w = window.open('', '_blank'); setTimeout(() => { w.location.href = 'http://CDN:PORT/get/cdn'; }, 500); };</script>""",
    # Velo lehnt ab, weil das VPN fehlt: der Browser darf nicht selbst laden
    "/vpn": """<h1>Geheim.zip</h1><a href="/get/vpn" style="display:inline-block;width:200px;height:50px">Download</a>""",
    # VPN faellt weg, waehrend die Seite schon offen ist: kein Klick mehr
    "/vpnklick": """<h1>Geheim2.zip</h1><a href="/get/vpnklick" style="display:inline-block;width:200px;height:50px">Download</a>""",
    # Velo ist beim Uebergeben weg: der Browser laedt doch selbst
    "/aus": """<h1>Rest.zip</h1><a href="/get/aus" style="display:inline-block;width:200px;height:50px">Download</a>""",
    # Fremde Seite erfindet eine Kennung
    "/fake": """<h1>Boese.exe</h1><button style="width:200px;height:50px" onclick="fetch('/fake-geklickt')">Download</button>""",
    "/premium": "<h1>Kaufen</h1>",
    # Einmal-Link, Velo lehnt ab: die schon fertige Datei muss bleiben
    "/einmal": """<h1>Einmal.zip</h1><a href="/get/einmal" style="display:inline-block;width:200px;height:50px">Download</a>""",
    # Seite baut die Datei selbst
    "/blob": """<h1>Bau.zip</h1><button id=b style="width:200px;height:50px">Download</button><script>
        b.onclick = () => setTimeout(() => { const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob(['x'.repeat(1000)])); a.download = 'blob.xyz'; document.body.append(a); a.click(); a.remove(); }, 300);</script>""",
    # Letzter Knopf ist ein Formular
    "/form": """<h1>Formular.zip</h1><form method=post action="/get/form"><button style="width:200px;height:50px">Download</button></form>""",
    # Einziger Tab im Fenster
    "/letzter": """<h1>Letzter.zip</h1><a href="/get/letzter" style="display:inline-block;width:200px;height:50px">Download</a>
        <script>setInterval(() => fetch('/letzter-lebt'), 300)</script>""",
    # Pop-up auf fremden Server, waehrend das VPN wegfaellt
    "/fremd": """<h1>Fremd.zip</h1><button id=b style="width:200px;height:50px">Download</button><script>
        b.onclick = () => setTimeout(() => window.open('http://CDN:PORT/get/fremd'), 500);</script>""",
    # Fuehrt Befehle des Tests aus: wie ein Nutzer, der auf gewoehnlichen Seiten etwas laedt
    "/steuer": """<h1>Steuerung</h1><script>
        setInterval(async () => { const c = await (await fetch('/befehl')).json(); if (!c) return;
          if (c.art === 'rahmen') { const f = document.createElement('iframe'); f.src = c.url; document.body.append(f); }
          else if (c.art === 'link') { const a = document.createElement('a'); a.href = c.url; a.download = ''; document.body.append(a); a.click(); }
          else if (c.art === 'formular') { const f = document.createElement('form'); f.method = 'post'; f.action = c.url; document.body.append(f); f.submit(); }
          else location.hash = 'befehl=' + btoa(JSON.stringify(c)); }, 250);</script>""",
}
SLOW = 400  # Stuecke zu 1000 Byte, zehn je Sekunde


def main() -> None:
    sys.stdout.reconfigure(encoding="utf-8")
    firefox = next((p for p in (Path(os.environ["ProgramFiles"]) / "Mozilla Firefox" / "firefox.exe",
                                Path(os.environ["LOCALAPPDATA"]) / "Mozilla Firefox" / "firefox.exe") if p.exists()), None)
    if EDGE:
        firefox = next((p for p in (Path(os.environ[v]) / "Microsoft" / "Edge" / "Application" / "msedge.exe"
                                    for v in ("ProgramFiles(x86)", "ProgramFiles")) if p.exists()), None)
    if not firefox:
        sys.exit(f"{BROWSER} nicht gefunden.")
    hits: list[tuple[float, str]] = []
    commands: list[dict] = []
    cut: list[float] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_HEAD(self) -> None:
            self.do_GET()

        def do_POST(self) -> None:
            self.rfile.read(int(self.headers.get("Content-Length") or 0))
            self.do_GET()

        def slow(self) -> None:
            """Grosse Datei, tropfenweise. Laesst sich fortsetzen."""
            start = int((self.headers.get("Range") or "bytes=0-").split("=")[1].split("-")[0])
            total = SLOW * 1000
            self.send_response(206 if start else 200)
            if start:
                self.send_header("Content-Range", f"bytes {start}-{total - 1}/{total}")
            self.send_header("Content-Type", "application/x-unbekannt")
            self.send_header("Content-Disposition", 'attachment; filename="langsam.xyz"')
            self.send_header("Content-Length", str(total - start))
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("ETag", '"eins"')
            self.end_headers()
            try:
                while start < total:
                    start += self.wfile.write(b"x" * min(1000, total - start))
                    time.sleep(0.1)
            except OSError:
                cut.append(time.time())  # Browser hat abgebrochen

        def do_GET(self) -> None:
            path = urlparse(self.path).path
            if path == "/befehl":
                body = json.dumps(commands.pop(0) if commands else None).encode()
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            name = path if self.command == "GET" else f"{self.command} {path}"
            again = any(p == name for _, p in hits)
            hits.append((time.time(), name))
            if path == "/get/langsam":
                return self.slow()
            if path == "/get/einmal" and again or path.startswith("/get/form") and self.command != "POST":
                self.send_error(403 if path == "/get/einmal" else 405)
                return
            if path == "/link":
                self.send_response(302)
                self.send_header("Location", "/ziel")
                self.end_headers()
                return
            body, kind, extra = b"", "text/html; charset=utf-8", {}
            if path in PAGES:
                body = PAGES[path].replace("PORT", str(port)).replace("CDN", CDN).encode()
            elif path == "/api":
                body, kind = json.dumps({"url": "/get/js"}).encode(), "application/json"
            elif path.startswith("/get/"):
                # unbekannter Typ und klein: nur der Auftrag sorgt fuer die Uebernahme
                body, kind = b"x" * 1000, "application/x-unbekannt"
                extra = {"Content-Disposition": f'attachment; filename="{path[5:]}{"" if "." in path else ".xyz"}"'}
            elif path == "/bild.png":
                body, kind = b"x" * 1000, "image/png"
            self.send_response(200)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(body)))
            for k, v in extra.items():
                self.send_header(k, v)
            self.end_headers()
            if self.command == "HEAD":
                return
            try:
                if path in ("/get/aus", "/get/ersetzen.zip", "/get/schutzlos.zip"):
                    # noch nicht fertig, wenn die Erweiterung den Download uebernimmt
                    self.wfile.write(body[:500])
                    time.sleep(3)
                    body = body[500:]
                self.wfile.write(body)
            except OSError:
                pass  # Browser hat abgebrochen

        def log_message(self, *_: object) -> None:
            pass

    servers = [http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)]
    port = servers[0].server_address[1]
    servers += [http.server.ThreadingHTTPServer((f"127.0.0.{i}", port), Handler) for i in sorted({*IPS.values()} - {1})]
    for s in servers:
        threading.Thread(target=s.serve_forever, daemon=True).start()
    base = {name: f"http://127.0.0.{i}:{port}" for name, i in IPS.items()}

    tmp = Path(tempfile.mkdtemp(prefix="velo-e2e-"))
    proc = None
    try:
        ext = tmp / "ext"
        downloads = tmp / "downloads"
        downloads.mkdir()
        shutil.copytree(ROOT / "extension", ext, ignore=shutil.ignore_patterns("*.test.js", "node_modules", ".vite"))
        lib = ext / "lib.js"
        text = lib.read_text(encoding="utf-8")
        assert text.count('"com.velo.app"') == 1
        lib.write_text(text.replace('"com.velo.app"', f'"{HOST}"'), encoding="utf-8")

        # „Speichern unter“ laesst sich unsichtbar nicht bedienen. Eigene Downloads koennen ebenso
        # ueberschreiben: Fuer diese zwei gilt der Download als gewoehnlich.
        back = ext / "background.js"
        text = back.read_text(encoding="utf-8")
        start = "api.downloads.onCreated.addListener(handover(async (item) => {"
        assert text.count(start) == 1
        back.write_text(text.replace(start, start + '\n  if (/ersetzen|schutzlos/.test(item.url)) item = { ...item, byExtensionId: undefined };'), encoding="utf-8")
        for n in ("ersetzen.zip", "schutzlos.zip"):
            (downloads / n).write_text("alt")

        with (ext / "background.js").open("a", encoding="utf-8") as f:
            f.write(HOOK)

        mode = tmp / "modus"
        mode.write_text("")
        log = tmp / "host-log"
        log.mkdir()
        (tmp / "host.py").write_text(NATIVE, encoding="utf-8")
        bat = tmp / "host.bat"
        bat.write_text(f'@echo off\r\n"{sys.executable}" -u "{tmp / "host.py"}" "{log}" {",".join(GOOD.values())}\r\n', encoding="utf-8")
        manifest = tmp / "host.json"
        ext_id = (ROOT / "tools" / "extension-id.txt").read_text().strip()
        allowed = {"allowed_origins": [f"chrome-extension://{ext_id}/"]} if EDGE else {"allowed_extensions": ["velo@velo.app"]}
        manifest.write_text(json.dumps({"name": HOST, "description": "Velo E2E", "path": str(bat), "type": "stdio", **allowed}), encoding="utf-8")
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER, KEY) as k:
            winreg.SetValueEx(k, "", 0, winreg.REG_SZ, str(manifest))

        page = {name: f"{base[name]}/{name}#velo-job={token}" for name, token in {**GOOD, "fake": FAKE}.items()}
        urls = [f"{base['steuer']}/steuer", *(u for name, u in page.items() if name not in BLOCKED)]
        cmd = ["npx", "--yes", "web-ext", "run", "--source-dir", str(ext), "--firefox", str(firefox), "--no-reload",
               "--no-input", "--arg=-headless", "--pref=browser.download.folderList=2", f"--pref=network.dns.localDomains={CDN}",
               # web-ext schreibt den Wert ungeschuetzt nach user.js: mit einfachen \\ verwirft Firefox ihn
               # und speichert im echten Download-Ordner des Nutzers
               f"--pref=browser.download.dir={str(downloads).replace(chr(92), chr(92) * 2)}"]
        for u in urls:
            cmd += ["--start-url", u]
        if EDGE:
            prefs = tmp / "profil" / "Default" / "Preferences"
            prefs.parent.mkdir(parents=True)
            prefs.write_text(json.dumps({"download": {"default_directory": str(downloads), "prompt_for_download": False},
                                         "profile": {"default_content_setting_values": {"automatic_downloads": 1}},
                                         "extensions": {"ui": {"developer_mode": True}}}), encoding="utf-8")
            cmd = [str(firefox), f"--user-data-dir={tmp / 'profil'}", f"--load-extension={ext}", "--headless=new", "--no-first-run",
                   "--no-default-browser-check", "--disable-sync", f"--host-resolver-rules=MAP {CDN} 127.0.0.1", "--enable-logging=stderr",
                   "--disable-features=DisableLoadExtensionCommandLineSwitch,msSmartScreenProtection", "--remote-debugging-port=0", "about:blank"]
        out = (tmp / "web-ext.log").open("w", encoding="utf-8")
        proc = subprocess.Popen(cmd if EDGE else [shutil.which("npx") or "npx", *cmd[1:]], stdout=out, stderr=subprocess.STDOUT)
        out.close()  # sonst laesst sich der Ordner am Ende nicht loeschen
        if EDGE:
            # Unsichtbar nimmt Edge beim Start nur eine Adresse an: die uebrigen Tabs einzeln oeffnen
            active, control = tmp / "profil" / "DevToolsActivePort", []
            for _ in range(300):
                try:
                    control = active.read_text().split()
                except OSError:
                    pass  # noch nicht da, oder Edge schreibt sie gerade
                if control:
                    break
                time.sleep(0.1)
            assert control, "Edge ist nicht gestartet"
            time.sleep(3)  # bis die Erweiterung laeuft
            debug = f"http://127.0.0.1:{control[0]}/json"
            print("Info: Erweiterung geladen:", any(ext_id in t["url"] for t in json.load(urllib.request.urlopen(f"{debug}/list"))), flush=True)
            for u in urls:
                urllib.request.urlopen(urllib.request.Request(f"{debug}/new?{quote(u, safe='')}", method="PUT")).close()

        def messages() -> list[dict]:
            return sorted((json.loads(f.read_text(encoding="utf-8")) for f in log.glob("*.json")), key=lambda m: m["zeit"])

        # Bis Firefox steht, vergehen unter Last auch zwei Minuten: zaehlt nicht mit
        end = time.time() + 300
        while not hits and time.time() < end:
            time.sleep(0.2)

        def wait(done, seconds: float) -> None:
            end = time.time() + seconds
            while time.time() < end and not done():
                time.sleep(0.25)

        def paths() -> list[str]:
            return [p for _, p in list(hits)]

        def files() -> list[str]:
            return sorted(f.name for f in downloads.iterdir())

        def handed() -> set:
            return {m["job"] for m in messages() if m["cmd"] == "download"}

        def told(name: str, event: str) -> bool:
            return any(m["cmd"] == "job" and m["token"] == GOOD[name] and m["event"] == event for m in messages())

        # 1. Kein VPN gewaehlt
        commands.append({"art": "rahmen", "url": "/get/langsam"})
        def part() -> int:
            """Groesse der angefangenen Datei, Firefox haengt an ihren Namen etwas Zufaelliges an."""
            return max((f.stat().st_size for f in downloads.glob("*.crdownload" if EDGE else "langsam*.part")), default=-1)

        wait(lambda: part() > 3000, 60)
        for n in ("ersetzen.zip", "schutzlos.zip"):
            commands.append({"art": "ersetzen", "url": f"{base['steuer']}/get/{n}", "name": n})
        commands.append({"art": "pause", "url": "/get/langsam"})
        first = {GOOD[n] for n in GOOD if n not in BROWSER_ONLY and n not in BLOCKED}
        wait(lambda: first <= handed() and told("blob", "closed") and told("form", "closed") and {"aus.xyz", "einmal.xyz"} <= set(files()), 90)
        wait(lambda: not [f for f in files() if f.startswith("aus") and f.endswith(".part")], 20)

        # 2. Velo sperrt einzelne Auftraege
        commands.extend({"art": "fenster" if n == "letzter" else "tab", "url": page[n]} for n in BLOCKED)
        wait(lambda: GOOD["vpn"] in handed() and all(told(n, "clicked") for n in ("vpnklick", "letzter")) and "/fremd" in paths()
             and sum(m["cmd"] == "job" and m["token"] == GOOD["fremd"] and m["event"] == "clicked" for m in messages()) >= 2, 60)
        time.sleep(6)  # Werbe-Tab muss bis dahin zu sein
        # Ab hier zaehlen nur noch gewoehnliche Downloads
        msgs, seen, saved1 = messages(), paths(), files()
        ads = [t for t, p in hits if p == "/ad-lebt"]
        alive = [t for t, p in hits if p == "/letzter-lebt"]
        end1 = time.time()

        # 3. VPN fehlt: auch gewoehnliche Downloads duerfen nicht laufen
        mode.write_text("weg")
        before = part()
        plain = [("rahmen", "/get/gross.zip"), ("rahmen", "/get/klein.pdf"), ("rahmen", "/get/unbekannt"), ("link", "/bild.png"), ("formular", "/get/formular"), ("resume", "/get/langsam")]
        commands.extend({"art": a, "url": u} for a, u in plain)
        asked = {u for a, u in plain if a in ("rahmen", "link")} | {"POST /get/formular"}
        wait(lambda: asked <= set(paths()) and (EDGE or paths().count("/get/langsam") >= 2), 40)
        time.sleep(4)
        saved3, size3, cuts = files(), part(), len(cut)

        # 4. Host stuerzt ab, die VPN-Wahl ist bekannt
        mode.write_text("tot")
        commands.extend({"art": "rahmen", "url": u} for u in ("/get/tot.zip", "/get/tot2"))
        wait(lambda: {"/get/tot.zip", "/get/tot2"} <= set(paths()), 40)
        time.sleep(4)
        saved4, late = files(), paths()

        got = {m["job"]: m for m in msgs if m["cmd"] == "download" and m.get("job")}
        plainly = {m["url"].rsplit("/", 1)[-1]: m for m in msgs if m["cmd"] == "download" and not m.get("job")}
        old = downloads / "ersetzen.zip"
        print(f"Info: Ohne Schutz löscht {BROWSER} die alte Datei:", "nein" if (downloads / "schutzlos.zip").exists() else "ja")
        events = {n: [m["event"] for m in msgs if m["cmd"] == "job" and m["token"] == t] for n, t in {**GOOD, "fake": FAKE}.items()}
        own = {"aus.xyz", "einmal.xyz", "blob.xyz", "form.xyz", "langsam.xyz", "ersetzen.zip", "schutzlos.zip"}
        # Chromium behaelt die alte Datei von selbst und haelt Downloads nur an, statt sie abzubrechen:
        # Die Verbindung bleibt offen, beim Fortsetzen wird nicht neu gefragt.
        replaced = EDGE or Path(plainly.get("ersetzen.zip", {}).get("target") or "x") == old
        again = 1 if EDGE else 2
        checks = {
            "Ersetzen: alte Datei überlebt, Velo bekommt den genauen Ort": "ersetzen.zip" in plainly and replaced and old.exists() and old.read_text() == "alt",
            "JavaScript-Knopf mit Countdown": got.get(GOOD["js"], {}).get("url") == f"{base['js']}/get/js",
            "Captcha, danach Download": got.get(GOOD["captcha"], {}).get("url") == f"{base['captcha']}/get/captcha",
            "Weiterleitung behält die Kennung": got.get(GOOD["link"], {}).get("url") == f"{base['link']}/get/link",
            "Download per Pop-up": got.get(GOOD["popup"], {}).get("url") == f"{base['popup']}/get/popup",
            "Pop-up auf fremden Dateiserver": got.get(GOOD["cdn"], {}).get("url") == f"http://{CDN}:{port}/get/cdn",
            "Ohne VPN lädt auch der Browser nicht": GOOD["vpn"] in got and len([1 for m in msgs if m["cmd"] == "download" and m["url"].endswith("/get/vpn")]) == seen.count("/get/vpn") == 1,
            "VPN fällt bei offener Seite weg: kein Klick": "clicked" in events["vpnklick"] and "/get/vpnklick" not in seen,
            "VPN fällt im letzten Tab weg: Seite läuft nicht weiter": "clicked" in events["letzter"] and "/get/letzter" not in seen and bool(alive) and end1 - alive[-1] > 2,
            "Pop-up ohne VPN: fremder Server wird nicht gefragt": events["fremd"].count("clicked") == 2 and not [p for p in late if p.endswith("/get/fremd")],
            # aus: einmal abgebrochen, dann vom Browser selbst geladen; langsam: angehalten und fortgesetzt
            "Jede Datei nur einmal angefragt": all(late.count(p) == 1 for p in late if "/get/" in p and p not in ("/get/aus", "/get/langsam")),
            f"{BROWSER} hat nichts selbst gespeichert": {f for f in saved4 if not re.fullmatch(r".*\.crdownload" if EDGE else r"langsam.*\.part", f)} <= own,
            "Velo antwortet nicht: der Browser lädt selbst": GOOD["aus"] in got and saved1.count("aus.xyz") == 1 and seen.count("/get/aus") == again,
            "Velo lehnt ab: fertige Datei aus Einmal-Link bleibt": GOOD["einmal"] in got and "einmal.xyz" in saved4 and seen.count("/get/einmal") == 1,
            "Seite baut die Datei selbst: genau ein Klick": "blob.xyz" in saved1 and events["blob"].count("clicked") == 1 and events["blob"][-1] == "closed",
            "Formular bleibt im Browser": "form.xyz" in saved1 and GOOD["form"] not in got and seen.count("POST /get/form") == 1 and events["form"][-1] == "closed",
            "Ordner des Browsers geht mit": set(got) == first | {GOOD["vpn"]} and all(Path(m.get("dir") or "").resolve() == downloads.resolve() for m in got.values()),
            "Captcha gemeldet und dann weiter": events["captcha"][:3] == ["claim", "captcha", "working"],
            "Vor dem Captcha nichts geklickt": "/zu-frueh" not in seen,
            "Werbung bleibt nicht offen": "/ad" in seen and (not ads or end1 - ads[-1] > 2),
            "Premium nie angeklickt": "/premium" not in seen,
            "Erfundene Kennung löst nichts aus": events["fake"] == ["claim"] and "/fake-geklickt" not in seen,
            "Fertige Tabs melden keinen Abbruch": not any("closed" in e for n, e in events.items() if n not in ("blob", "form")),
            "Referer geht mit, aber ohne Kennung": ["Referer", f"{base['link']}/ziel"] in got.get(GOOD["link"], {}).get("headers", []),
            "Fremder Dateiserver erfährt nur die Herkunft": ["Referer", f"{base['cdn']}/"] in got.get(GOOD["cdn"], {}).get("headers", []),
            "VPN fehlt: gewöhnliche Downloads laufen nicht": asked <= set(late) and set(saved3) == set(saved1),
            "VPN fehlt: Fortsetzen wird angehalten, der Teil bleibt": late.count("/get/langsam") == again and (EDGE or cuts == 2) and 0 < before <= size3 < SLOW * 1000,
            "Host abgestürzt und VPN gewählt: Browser lädt nicht": {"/get/tot.zip", "/get/tot2"} <= set(late) and set(saved4) == set(saved3),
        }
        for name, ok in checks.items():
            print("OK    " if ok else "FEHLER", name)
        if not all(checks.values()):
            # Ablauf in zeitlicher Reihenfolge
            msgs = messages()
            t0 = hits[0][0] if hits else 0
            names = {t: n for n, t in {**GOOD, "fake": FAKE}.items()}
            steps = [(t, f"Server {p}") for t, p in hits if not p.endswith("-lebt")]
            steps += [(m["zeit"], f"Velo   {names.get(m.get('token') or m.get('job'), '?')}: {m.get('event') or m.get('url')}") for m in msgs]
            print(*(f"{t - t0:7.2f} {text}" for t, text in sorted(steps)), f"Gespeichert: {saved1} / {saved3} / {saved4}", f"Teil: {before}, {size3}, Abbrüche: {cuts}", f"Letzter Tab: {[round(t - t0, 1) for t in alive[-3:]]}, Ende {end1 - t0:.1f}", (tmp / "web-ext.log").read_text(encoding="utf-8", errors="replace")[-1500:], sep="\n")
            sys.exit(1)
    finally:
        if proc:
            # nur den selbst gestarteten Prozessbaum beenden
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(proc.pid)], capture_output=True)
        try:
            winreg.DeleteKey(winreg.HKEY_CURRENT_USER, KEY)
        except FileNotFoundError:
            pass
        for s in servers:
            s.shutdown()
        # Firefox gibt seine Dateien erst kurz nach dem Beenden frei
        for _ in range(40):
            shutil.rmtree(tmp, ignore_errors=True)
            if not tmp.exists():
                break
            time.sleep(0.5)
        else:
            print(f"Nicht aufgeräumt: {tmp}")


if __name__ == "__main__":
    main()
