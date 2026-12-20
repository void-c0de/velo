# Velo entwickeln

Rust + Tauri 2, Svelte 5 + GSAP. Was Velo kann und wie man es installiert, steht in der [README](../README.md).

## Aufbau
- `crates/engine` – Download-Engine (dynamische Segmente, Resume, Limiter, Schnittstellen-Bindung)
- `crates/core` – Warteschlange, Speicher, Kill-Switch, Online-Prüfung
- `crates/store` – SQLite
- `crates/links` – Link-Erkennung (Text/HTML, Weiterleitungen, Pakete)
- `crates/bridge` – Protokoll + Named Pipe Browser ↔ App, Registry-Anmeldung
- `crates/nmhost` – Native-Messaging-Host (`velo-host.exe`)
- `crates/testserver` – lokaler Testserver für die Tests
- `app/` – Oberfläche (SvelteKit) und Tauri-Shell
- `extension/` – Browser-Erweiterung (Chrome/Edge/Opera/Brave/Firefox)

## Entwickeln
```
cargo test --workspace
cd app && npm install && npm run tauri dev
```

## Bauen
```
python tools/build_release.py      # Installer (NSIS)
python tools/build_extension.py    # Erweiterung + Host-Manifeste
python tools/sign_firefox.py       # Firefox-Signatur (AMO-Schlüssel nötig)
```

## Pixeldrain-Konto

Unter **Einstellungen → Filehoster-Konten** lässt sich ein Pixeldrain-API-Schlüssel
hinterlegen und entfernen. Velo prüft den Schlüssel über die offizielle Kontoschnittstelle
und speichert ihn in der Windows-Anmeldeinformationsverwaltung. Für weitere Downloads
gelten die Bedingungen und Transferlimits des verbundenen Kontos.

## Filehoster und Captchas

Velo erkennt Download-Seiten an ihrem Aufbau, nicht am Namen. Braucht eine Seite
JavaScript oder ein Captcha, zeigt der LinkGrabber **Browser**. Nach **Laden** öffnet
Velo die Seite im Standardbrowser, und die Velo-Erweiterung (ab 0.2.0) startet den
Download von selbst. Ein Captcha löst du selbst, danach geht es automatisch weiter.
Ohne Erweiterung klickst du auf der Seite selbst auf Download.

Im Browser funktioniert **Mit Velo laden** per Rechtsklick auch auf Knöpfen.

## Downloads planen

Wähle im Eingabebereich **Planen** oder im LinkGrabber **Später starten** und gib
einen Starttermin in Ortszeit an. Termine lassen sich in den Download-Details
ändern oder entfernen. Velo speichert sie über Neustarts hinweg und startet den
Download bei laufender App, sobald Termin, Hoster-Wartezeit und Queue es zulassen.
Für wartende und laufende Einträge lässt sich in den Download-Details ein
Pausentermin setzen. Zur angegebenen Ortszeit pausiert Velo den Download und
speichert den Fortschritt zum späteren Fortsetzen.

## Updates

Installiere einmal den Velo-Installer ab 0.1.1. Velo sucht beim Start und danach alle
sechs Stunden nach einer neueren stabilen Version, nach einem Fehlschlag schon nach einer
Viertelstunde. Unter **Einstellungen → Updates** kannst du zusätzlich selbst suchen und
die Installation mit Neustart starten.

Velo fragt GitHub ohne Anmeldung. Nur bei einem privaten Repository braucht der
Windows-Benutzer GitHub CLI und eine Anmeldung mit Leserechten.

Ist in den Einstellungen eine Netzwerkschnittstelle (VPN) gewählt, laufen Suche und
Download der Updates nur darüber. Ist sie nicht verbunden, fragt Velo nirgends nach.

`python tools/build_release.py` erzeugt einen Installer und eine gleichnamige `.exe.sig`.
Der Build verwendet den lokalen Schlüssel `schluessel/velo-updater.key`.
Auf einem anderen Signierrechner setzt du `TAURI_SIGNING_PRIVATE_KEY` auf den Pfad zum
passenden privaten Schlüssel und bei Bedarf `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
Sichere den privaten Schlüssel außerhalb des Repositories. Der öffentliche Schlüssel
steht in `app/src-tauri/tauri.conf.json`.

Ein Push allein löst kein Update aus. Eine neue Version veröffentlichst du so:

```
python tools/publish_release.py 0.2.0 "Was ist neu"
```

Das Skript setzt die Version, führt alle Tests aus, baut und signiert den Installer,
pusht den Tag und legt den GitHub-Release mit beiden Dateien an.
Der Tag muss zur Build-Version passen, etwa `v0.1.2` für
`Velo_0.1.2_x64-setup.exe` und `Velo_0.1.2_x64-setup.exe.sig`. Velo prüft die
Signatur und die darin gebundene Version vor dem Start des Installers.

Vor jedem Hochladen sucht `tools/privacy_check.py` in Verlauf, Programmen und Installer nach
privaten Daten und Schlüsseln. Für jeden Push einschalten:

```
git config core.hooksPath tools/hooks
```
