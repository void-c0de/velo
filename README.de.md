# Velo

**Schneller Download-Manager für Windows 11.** Links einfügen oder im Browser klicken, den Rest macht Velo.

[![Velo in Aktion](docs/velo-preview.webp)](https://github.com/void-c0de/velo/raw/main/docs/velo-trailer.mp4)

[**⬇ Velo herunterladen**](https://github.com/void-c0de/velo/releases/latest) · [English](README.md)

**Trailer mit Ton:**

https://github.com/user-attachments/assets/45b47da6-261e-4c13-80be-ede298d7a799

## Was Velo kann

- **Schnell:** lädt jede Datei über mehrere Verbindungen und passt sich dem Server an.
- **Weiterladen:** Pause, Neustart oder Netzausfall kosten nichts. Velo macht dort weiter, wo es war.
- **Filehoster:** erkennt Download-Seiten an ihrem Aufbau. Nur ein Captcha löst du selbst.
- **Browser:** übernimmt Downloads aus Firefox, Chrome, Edge, Brave und Opera.
- **VPN-Schutz:** Wählst du dein VPN aus, lädt Velo nur darüber. Fällt es aus, hält Velo an.
- **Archive:** prüft ZIP, 7z und RAR, findet fehlende oder kaputte Teile, lädt sie neu und entpackt im Hintergrund, auf Wunsch automatisch. Probiert gemerkte Passwörter und räumt die Archivdateien danach auf Wunsch weg.
- **Ordnung:** Reihenfolge per Ziehen, Dateien verschieben und umbenennen, Warteschlange, Starttermine, Tempolimit, Prüfsummen. Nichts wird doppelt geladen.
- **Dein Look:** Ein Theme ist nur der Anfang. Farben, Hintergrund, jede Art von Knopf, Balken, Symbole und Fensterknöpfe tauschst du einzeln, oder du tippst ein Teil an und wählst eine andere Machart. Glas ist kein Muss, ebenso wenig Wackeln, Flaschengeist und Verbrennen des Fensters.
- **Deutsch und Englisch**, ohne Werbung, ohne Konto.

## Installieren

1. Auf der [Download-Seite](https://github.com/void-c0de/velo/releases/latest) die Datei `Velo_…_x64-setup.exe` laden und öffnen.
2. Windows warnt wahrscheinlich mit „Der Computer wurde durch Windows geschützt“, weil Velo kein gekauftes Zertifikat hat. **Weitere Informationen → Trotzdem ausführen**.
3. Fertig. Neue Versionen findet Velo selbst: **Einstellungen → Updates**.

### Browser-Erweiterung

Velo bringt sie mit: **Einstellungen → Browser-Erweiterung** zeigt deine Browser und was jeweils zu tun ist. Oder von Hand:

**Firefox:** `Velo-Firefox.xpi` von der Download-Seite laden und ins Firefox-Fenster ziehen, dann **Hinzufügen**.

**Chrome, Edge, Brave und Opera:**

1. `Velo-Chromium.zip` laden und in einen Ordner entpacken, der liegen bleibt.
2. `chrome://extensions` öffnen (Edge: `edge://extensions`) und den **Entwicklermodus** einschalten.
3. **Entpackte Erweiterung laden** und den Ordner auswählen.

Velo muss vorher einmal gestartet worden sein.

Ab Version 0.2.6 aktualisiert sich die Erweiterung selbst: Firefox fragt diese GitHub-Seite, die anderen Browser übernehmen die Fassung, die jedes Velo-Update mitbringt. Dafür müssen sie den Ordner aus Velos Einstellungen geladen haben, nicht die ZIP-Datei.

## Gut zu wissen

- Den Browser selbst kann Velo nicht an dein VPN binden. Vollen Schutz gibt nur die Sperre im VPN-Programm (bei Mullvad „Lockdown-Modus“).
- Videoportale mit eigenem Player und Torrents kann Velo noch nicht laden.
- Lade nur, was du laden darfst.

Fehler gefunden? Schreib ein [Issue](https://github.com/void-c0de/velo/issues). **Einstellungen → Hilfe → Für Hilfe kopieren** liefert dazu ein Fehlerprotokoll ohne Dateinamen, Passwörter und vollständige Adressen.

---

Selbst bauen: [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) (Englisch) · Lizenz: [MIT](LICENSE). Zum Entpacken liegt [7-Zip](https://www.7-zip.org) mit eigener Lizenz bei.
