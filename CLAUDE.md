# Velo – Projektwissen für Claude

Download-Manager für Windows 11 (Ziel: IDM/JDownloader/FDM-Funktionsumfang, schnelle Glas-UI).
Stack: Rust (Cargo-Workspace) + Tauri 2, Oberfläche Svelte 5 + GSAP. Repo: github.com/void-c0de/velo. Es startet ohne den alten Verlauf, der liegt im privaten `velo-alt`.

## Arbeitsregeln
- Immer **Deutsch**, kurz und kompakt (auch Zwischenmeldungen, Code-Kommentare, Testnamen).
- Testgetrieben: erst Test (rot), dann Fix, dann Test (grün). "Fertig" nur mit gelaufenem Prüfbefehl + Ergebnis.
- Tests nie abschwächen oder weglassen, um grün zu werden.
- **Keine Lösungen für einzelne Seiten** (Vorgabe des Nutzers): Filehoster werden am Aufbau der Seite erkannt, nie am Namen. Klappt ein Hoster nicht, die allgemeine Erkennung verbessern und mit einer nachgebauten Testseite absichern.
- Kleine, gezielte Änderungen statt Dateien neu zu schreiben.
- Geheimnisse nie in Chat/Repo: `*.pem`, `.env`, AMO-Schlüssel stehen in `.gitignore`.
- **Nichts Privates hochladen** (Vorgabe des Nutzers): Öffentlich erscheint nur `void-c0de`, nie Windows-Name, echter Name, E-Mail oder lokale Pfade. `tools/privacy_check.py` prüft Verlauf, Programme und Installer, als `pre-push`-Hook (`git config core.hooksPath tools/hooks`) und in `publish_release.py`. Nie mit `--no-verify` umgehen. Eigene Wörter stehen in `schluessel/privat.txt`.
- **Zwei Sprachen:** Der deutsche Text im Code ist der Schlüssel (`tr`, `trn`, `trm`). Englisch steht in `app/src/lib/en.ts`, für Meldungen aus Rust in `app/src/lib/core.en.ts` und gleich in `extension/core.en.js`. `i18n.test.ts` findet Lücken.
- Look: Acrylic ist Standard (Nutzer-Favorit). Kein CSS-`backdrop-filter` als Glas-Ersatz.

## Prüfbefehle
```
cargo test --workspace                                  # alle Rust-Tests
cargo clippy --workspace --all-targets -- -D warnings   # muss sauber sein
cd app && npm run check                                 # svelte-check, 0 Fehler
cd app && npx vitest run                                # UI-Logik
cd extension && node ../app/node_modules/vitest/vitest.mjs run  # Erweiterungs-Logik
python tools/e2e_extension.py                           # Erweiterung in echtem Firefox (eigenes Profil), mit --edge in Edge
python tools/e2e_update.py                              # aktualisiert sich die Erweiterung selbst? (Firefox, mit --edge in Edge)
cargo run -p velo-hosters --example find -- <URL>       # zeigt, was der Auflöser auf einer Seite findet
cargo run -p velo-engine --example vpncheck -- "Mullvad" "Ethernet 2"   # laufen gebundene Verbindungen wirklich über das VPN?
cargo run -p velo-core --example check -- <URL>         # Status wie im LinkGrabber (ganzer Weg, nicht nur der Auflöser)
```
Alles liegt im Projektordner. Nicht im Git: `target/` (Build), `dist/` (Erweiterung, Firefox-xpi), `schluessel/` (Update- und Erweiterungs-Schlüssel, nie löschen: kein `git clean -x`).

## Aufbau
| Pfad | Inhalt |
|---|---|
| `crates/engine` | HTTP-Engine: Probe, dynamische Segmente, Resume/Checkpoints, GCRA-Limiter, pro Host gelerntes Verbindungslimit auf Zeit, geteilt nur bei Streit um Plätze (`hosts.rs`), Schnittstellen-Bindung (`set_bind`) |
| `crates/core` | `Manager`: Warteschlange/Slots, SQLite über store, Kill-Switch (`net_guard`), `check_link` (LinkGrabber), Hoster-Auflösung (`direct`) |
| `crates/store` | SQLite: downloads, segments, kv (Settings), Migration `headers`-Spalte |
| `crates/links` | Link-Erkennung aus Text/HTML: `grab`, `grab_html`, `normalize` (Weiterleitungen, Tracking), `classify` (Direct/Video/Torrent/Magnet/Hoster/Page), `packages` (part1/2.rar) |
| `crates/hosters` | Filehoster → Direktlink: Pixeldrain (Datei+Liste), Mediafire (auch `data-scrambled-url`), Google Drive (Virenscan-Formular), Dropbox (`dl=1`), OneDrive (Shares-API). `generic.rs`: allgemeiner Auflöser für alle anderen Seiten |
| `crates/bridge` | Native-Messaging-Protokoll, Named Pipe `\\.\pipe\velo-bridge-{USER}`, Registry-Anmeldung der Browser + Autostart |
| `crates/effects` | Fenster-Effekte: Wackeln, Flaschengeist, Verbrennen, mit Lastgrenze |
| `crates/nmhost` | `velo-host.exe`: Browser ↔ Pipe, startet Velo bei Bedarf |
| `crates/testserver` | Lokaler Testserver (Range, Drosselung, Abbrüche, 429, Cookies) + `spawn_pages` für gespeicherte Hoster-Seiten |
| `app/src-tauri` | Tauri-Shell: Commands, Tray, Single-Instance, Fenster-Effekt, Pipe-Server, `--minimized`, `--unregister` |
| `app/src` | Svelte-UI: Liste, Sidebar, Detail-Panel (Segment-Visualizer, Speed-Graph), LinkGrabber, Einstellungen |
| `app/src/lib/themes` | Baukasten fürs Aussehen: `blocks.ts` (Bausteine), `presets/` (Themes), `css/<baustein>/<wert>.css`, `theme.svelte.ts` (Zustand), `parts.ts` (Element → Baustein) |
| `extension/` | MV3-Erweiterung (Chromium + Firefox): Kontextmenü „Mit Velo laden", Download-Übernahme, Popup |
| `tools/` | `publish_release.py` (Version veröffentlichen), `build_release.py` (Installer), `build_extension.py`, `sign_firefox.py` |

## Wichtige Entscheidungen
- Hoster-Downloads speichern die **Hoster-Seite** als URL, nicht den Direktlink: `start_row` löst bei jedem Start neu auf (Direktlinks laufen ab).
- **Webseiten** (`Manager::locate`): Liefert ein Link HTML, sucht `generic::discover` den Download (Knöpfe, Formulare, Skripte, Countdown, Cookies pro Auflösung). Nur echte Datei-Antworten zählen. Ergebnis gilt 2 Minuten, damit Prüfen, Hinzufügen und Starten nicht dreimal warten. HTML wird nie als Datei gespeichert, außer bei ausdrücklichen `.htm(l)`-Adressen.
- **Über den Browser** (`browser_jobs.rs`, `extension/resolver.js`): Bei Captcha, JavaScript oder langem Countdown öffnet Velo die Seite mit einmaliger Kennung `#velo-job=…`. Die Erweiterung lässt sie von Velo bestätigen, klickt sich durch und schickt den Download mit der Kennung zurück. Höchstens 2 Tabs gleichzeitig. Captcha-Felder klickt sie nie an, das macht der Nutzer. Gelöste Links laufen ab (`browser_queue.rs`): Eine Seite geht erst auf, wenn offene Tabs plus gelöste Wartende in die freien Download-Plätze passen (`Slots::room`). Seiten zum Selbstklicken zählen als offen, Gelöste, die gar nicht starten können, zählen nicht (`Manager::ready`). Ist alles belegt, darf es eine sein, außer es laden nur Downloads aus dem Browser. Gelöstes kommt in der Warteschlange nach vorn und wird unter `browser-geloest` gemerkt. „Erneut öffnen“ hält nur die Höchstzahl der Tabs auf. Ob ein Platz frei wurde, sieht die 2-Sekunden-Schleife in `lib.rs`.
- **Pop-ups** (`extension/opener.js`): In Tabs von Velo ersetzt sie `window.open`, weil der Pop-up-Blocker skriptgesteuerte Klicks sperrt. Dateien lädt der Tab selbst, Werbung wird nicht geöffnet.
- **VPN-Sperre** (`net_guard`): Fehlt die gewählte Schnittstelle, geht nichts hinaus, auch keine DNS-Abfrage (`BoundDns`), und es wird keine Seite im Browser geöffnet. `net_guard` fragt immer frisch nach. Antwort `blocked: true`: Die Erweiterung gibt den Download dann **nicht** an den Browser zurück. Vor jedem Klick fragt sie Velo. Den Browser selbst kann Velo nicht binden, das schafft nur der Lockdown-Modus des VPN.
- **Starten und Pausieren** (`Manager::launch`, `starting`): Starts laufen gleichzeitig als eigene Tasks und halten nie eine Sperre über ein `await`. Sperrreihenfolge: starting → running → store. Ein angehaltener Download belegt seinen Platz, bis sein Stand gesichert ist (`halting`, `take_off`). Ein Start von Hand verdrängt den zuletzt gestarteten Download (`resume`, `shrink`).
- **Auslastung** (`auto.rs`): Bei `auto_parallel` startet Velo mehr als `max_parallel` Downloads (höchstens 20), solange das Gesamttempo steigt. Lehnt der Server ab (429/503), wartet nur der zusätzliche Download (mindestens 60 s, ohne dass es als Fehlversuch zählt).
- **Dateien** sind unter Windows „sparse“, sonst füllt Windows große Dateien mit Nullen auf und blockiert den PC. Freier Platz wird deshalb vor dem Start geprüft (`check_space`).
- **Nichts doppelt** (`add_or_reuse`): gleiche Adresse oder gleicher Name mit gleicher Größe. Fertiges wird übersprungen, Angefangenes fortgesetzt. Entfernte fertige Dateien merkt sich `kv` unter `fertig:<Pfad>`. Liegt die Datei schon fertig da, fragt Velo mit Speicherort nach (`velo://already`, `DuplicateDialog`). „Trotzdem neu laden“ (`redownload_items`) ersetzt die alte Datei erst, wenn die neue vollständig ist. Antwortete der Server beim Hinzufügen nicht (`unbesehen:<id>`), prüft es der Start und hält mit `THERE` einmal an, außer der andere Eintrag ist selbst angehalten oder gescheitert.
- **„Ersetzen“ im Browser** (`keep.rs`, `Request::Keep`, `Download.target`): Firefox löscht beim Abbrechen die alte Datei. Die Erweiterung lässt sie deshalb vorher von Velo zur Seite legen (`.velo-alt`, höchstens 30 s). Velo lädt dann genau an den gewählten Ort (`AddOptions.replace`). Nach einem Absturz legt der nächste Start die Datei zurück (`remember_aside`).
- **Keine vertauschten Archivteile** (`Jobs::mixed_up`, `finish_manual`, `other_number`): Nennt der Server eine andere Teilnummer als erwartet, gewinnt der Name des Servers und der Auftrag bleibt offen.
- **Netzausfall** (`try_later`, `lost_connection`): Verbindungsfehler sind kein Fehlschlag. Der Eintrag bleibt in der Warteschlange und versucht es mit wachsendem Abstand erneut (5 s bis 5 min, höchstens 50-mal ohne neue Daten). Antworten des Servers wie 401, 403, 404 und 410 gelten weiter als Fehler.
- **Server ausgelastet** (`Refusal`, `wait_for_server`, `busy_wait`): 408, 429, 500, 502, 503 und 504 sind kein Fehlschlag. Der Eintrag wartet mit dem Text `BUSY` und einem Termin in `retry_at`, der einen Neustart überlebt und keinen Platz belegt. `Retry-After` (Sekunden oder Datum, eine Auswertung für alle in `engine/error.rs`) gilt bis höchstens 24 Stunden, sonst wächst der Abstand von 30 s auf 30 min. Nach 20 Ablehnungen ohne neue Daten ist es ein Fehler. Neue Daten zählen nur, wenn der Server Fortsetzen erlaubt (`can_resume`), sonst beginnt jeder Versuch bei null. „Fortsetzen“ von Hand startet sofort, ein Starttermin des Nutzers ersetzt die Wartezeit (`skip_busy`), nur die Frist eines Hosters (`HosterWait`, ohne Text am Eintrag, 429 und 503 mit Zeitangabe) gilt weiter. Belegt Velo die Plätze dort selbst (`Error::Crowded`), geben laufende Downloads schon für die erste Anfrage eines neuen einen ab (`Engine::probe`). Was der Server wegen bloßer Anfragen ablehnt, senkt das Limit der Downloads nicht dauerhaft (`Member::guest`). Bekommt der neue keinen Platz, wartet er mindestens 60 s, ohne dass es als Versuch zählt. Endet vorher ein eigener Download dort, geht es sofort weiter. Solange fragt von diesem Server immer nur einer auf einmal, nach zwei Ablehnungen in Folge nur alle 5 s, bis er 10 s nichts mehr abgelehnt hat (`crowd.rs`). Ein zugesagter Download ohne Verbindung hat dabei nur 5 s Vorrang (`PRIORITY`). Abgelehnte stellen sich unter denen vom selben Server hinten an. Eine Adresse, die auf verschiedene Server weiterleitet, zählt dabei nicht zum vollen. Eine 503-Seite ohne Skript, Formular oder Weiterleitung ist Überlastung, jede andere kann eine Schutzseite sein und geht in den Browser (`needs_browser`).
- **Neustart:** Was beim Beenden lief, lädt beim nächsten Start von selbst weiter (`recover_after_crash`). Von Hand Pausiertes bleibt pausiert.
- **Datenbank kaputt oder gesperrt** (`rescue.rs`, `later.rs`, `Store::salvage`): Lesbare Einträge ziehen in eine neue Datei um, die alte bleibt als `velo.db.kaputt-<Zeit>`, ein Fenster sagt es. Nimmt die Datenbank einen Endstand nicht an, wartet er im Speicher. Solange startet nichts Neues, Anhalten und Entfernen gehen (`true_rows`).
- **Teildateien** heißen `<Ziel>.velo-part` und werden erst nach dem Fertigwerden umbenannt. Am Ziel liegt bis dahin ein leerer Platzhalter.
- **Warteschlange**: Reihenfolge steht in `downloads.position`. Die Oberfläche rechnet jeden Schritt in „vor Eintrag X“ um (`order.ts`, `Manager::reorder`).
- **Entfernen** (`remove_items`): erst die Datei, dann der Eintrag. Angefangenes geht immer mit, Fertiges bleibt, kommt in den Papierkorb oder wird gelöscht (`FileMode`).
- **Ziehen** (`DownloadList.svelte`, `drag.ts`, `planDrop`): Zeigerereignisse, nicht das Ziehen des Browsers, sonst springt `DropOverlay` an. Bei anderer Sortierung schaltet Verschieben (Ziehen, Menü, Alt+Pfeil) auf „Warteschlange“ um (`#toQueue`). Solange gezogen wird, friert `dl.drag` die Reihenfolge ein.
- **Archive als eine Zeile** (`packs.ts`, `PackRow.svelte`): nur eine Ansicht, nichts davon steht in der Datenbank. Markiert, verschoben und gelöscht werden immer die einzelnen Einträge. `dl.rows` sind die Zeilen (Pakete haben negative Nummern), `dl.visible` die Einträge dahinter. `rows` und `visible` lesen nie Bytes, sonst rechnet jedes Update die ganze Liste neu. Ein zugeklapptes Paket ist immer ganz oder gar nicht markiert. Ein ladendes Paket steht oben und ist beim Verschieben kein Nachbar (`loadingParts`).
- **Fehlerprotokoll** (`logbook.rs`): `protokoll.log` im Datenordner, höchstens 2 × 1 MB, eigener Schreib-Thread. `clean` filtert alles Private, neue Meldungen immer über `logbook::error/info`. Die Oberfläche zeigt mit `explain` einfache Sätze (`errors.ts`), `report` schickt dazu die Ursache ins Protokoll.
- **Erweiterung anbieten** (`extension.rs`, `ExtensionSettings.svelte`): Der Installer legt `erweiterung/velo-<Velo-Version>.xpi` (eigener Name je Version, weil eine offene Datei sonst das Update stört) und `erweiterung/chromium` neben `velo.exe`. Jede Anfrage über die Pipe gilt als Kontakt (`Envelope.from`, den Browser ergänzt der Host). Velo installiert nie selbst etwas.
- **Updates der Erweiterung** (`background.js`, „Eigene Updates“): Firefox fragt `firefox-updates.json` im neuesten Release ab (`update_url`), deshalb muss die Datei in jedem Release liegen. Chromium lädt sich neu, wenn im Ordner von Velo eine neuere Fassung liegt. Beides wartet, bis kein Auftrag und kein Download läuft.
- **Speicherort**: Downloads aus dem Browser landen in dem Ordner, den der Browser vorgibt, sonst in Velos Ordner.
- **Verschieben und Umbenennen** (`relocate.rs`): Vor dem ersten Handgriff steht `umzug:<id>` in `kv`, das Original bleibt, bis der Eintrag auf die neue Datei zeigt. Kopiert wird nur auf ein anderes Laufwerk, bei Teildateien nur das Geladene. Nach einem Absturz klärt `mend`, wo die Daten liegen, vorher startet der Eintrag nicht (`away`). Eine kopierte Teildatei zählt ohne ihr Original nie als Stand (`copied`), und Reste eines gescheiterten Umzugs räumt Velo nur noch weg (`given_up`). Archivteile bekommen nie einen anderen Namen.
- **Voller Datenträger** (`room.rs`): Was nicht passt, wartet in `no_space`, statt zu scheitern. Gerechnet wird pro Laufwerk, 500 MB bleiben frei. `tend` fragt nur den freien Platz ab, nie den Server.
- **LinkGrabber** (`grabfilter.ts`): zeigt nur Downloads, Webseiten auf Wunsch. Sind nur Webseiten da, werden sie gezeigt. Dateinamen hinter `#` zählen als Name.
- **Themes** (`lib/themes`, Vorgabe des Nutzers: alles modular): Ein Theme ist nur eine Vorauswahl von Bausteinen. Gespeichert wird in `Settings.look` das Theme und nur das selbst Getauschte (`own`), das bleibt beim Themewechsel. Neuer Wert: in `BLOCKS` eintragen und `css/<baustein>/<wert>.css` anlegen. Neues Theme: eine Datei unter `presets/`. Beides wird von selbst eingesammelt, `files.test.ts` prüft es. Teile nehmen nur Farben der Palette, `border-radius` gehört zu `corners`. Neue Bedienelemente bekommen eine Zeile in `parts.ts`, sonst lassen sie sich nicht antippen. Beim Antippen (`PartPick`) kommt kein Klick und keine Taste durch, außer in `data-pick-ignore`.
- **Fenster-Effekte** (`themes/window.ts`, `WindowEffects.svelte`): gehören zu keinem Theme, einzeln schaltbar, ab Werk aus. Ohne Wackeln zieht Tauri das Fenster (`data-tauri-drag-region`), mit Wackeln `window_drag`. Fehlt ein Befehl, macht es das Fenster selbst.
- Hoster-Tests laufen offline gegen gespeicherte Seiten (`Hosters::with_override`, `Manager::override_hoster`).
- Keine Captcha-Umgehung, keine Umgehung verschleierter Schutzmechanismen (z. B. Gofile `wt.obf.js` → nicht unterstützt).
- Cookies aus dem Browser gehen nur an die Download-URL selbst, nie an gesammelte fremde Links.
- **Neu laden** (`Manager::restart`, `redownload_items`): geht in jedem Zustand. Fertiges bleibt liegen, bis die neue Datei vollständig ist, Angefangenes, bis der Server wirklich liefert (`anew`). Liegt am Ziel eine fremde Datei (`is_foreign`), lädt Velo daneben. Downloads aus dem Browser holen dort einen frischen Link (`reload.rs`, Spalte `page`). Die Seite, auf der der Nutzer selbst geklickt hat, steht getrennt in `click_page`: Dort klickt Velo nie von selbst, „Neu laden“ geht direkt. Aus privaten Fenstern schickt die Erweiterung keine Seite mit.
- **Abgelaufene Links** (`core/refresh.rs`, `reload.rs`): Bei 401, 403, 404, 410 oder HTML statt Datei lädt Velo mit einem frischen Link an derselben Stelle weiter. Hoster-Seiten löst es selbst neu auf, Seiten aus `page` stellt es wieder beim Browser an (`Wish.go_on`, nach einem Neustart erst auf „Fortsetzen“). Bei `click_page` hält der Eintrag an: „Fortsetzen“ öffnet die Seite, der Klick des Nutzers wird über Seite, Name und Größe zugeordnet (`go_on_with`). Jeder weitere Versuch braucht neue Daten (`Tries`), nur ein beim Warten abgelaufener Link zählt nicht (höchstens dreimal). Ist der Server gerade ausgelastet oder nicht erreichbar, behält Velo den frischen Link und prüft ihn erst beim Start (`postpone`, `unsure`). Passt der Link nicht sicher zum Geladenen, bleiben Stand und Adresse (`NotSame`). Klickt der Nutzer selbst, ist die Zuordnung nur vermutet (`take_guess`): Unpassendes wird ein normaler neuer Download, der Auftrag bleibt, und die Seite des Klicks gilt erst nach der Prüfung (`note_click`). Antwortet der Server gerade nicht, zählt nur der Name, und der Start prüft nach (`add_rejected`). Ungeprüfte Links merkt sich `kv` samt alter Quelle unter `frisch:<id>`. Pausieren und Entfernen beenden das Warten auf den Browser (`stop_asking`, `drop_unwanted`). „Neu laden“ beginnt dagegen immer von vorn.
- **Nie zwei Fassungen mischen** (`engine/version.rs`, `swapped`): Beim Fortsetzen zählen Größe, ETag, Datum und Stichproben. Neue Kennung und neues Datum heißt neue Fassung. Andere Größe oder Teilnummer hält mit Meldung an.
- **Cookies** fertiger Downloads löscht Velo aus der Datenbank. Für „Trotzdem neu laden“ bleiben sie nur im Speicher (`offered`).
- **VPN bei Updates** (`core/access.rs`): Suche und Download laufen nur über die gewählte Schnittstelle. Ist Velo aus, liest `velo-host` die Wahl aus `vpn-gewaehlt.txt` oder `velo.db` und sperrt den Browser, wenn das VPN fehlt.
- **Archive** (`archive*.rs`, `rar5.rs`): Vor dem Entpacken prüft Velo die Teile. Abbrechen löscht nur, was der Lauf selbst angelegt hat (`leftovers.rs`).
- **Entpacken im Hintergrund** (`archive_queue.rs`, `ArchiveJobs.svelte`): immer nur ein Archiv, der Rest wartet. Offene Aufträge stehen in `kv` unter `entpacken-auftraege`, Passwörter nie. Ein Eintrag gilt nur mit `id` und `created_at` als derselbe, weil die Datenbank Nummern neu vergibt. `look` erkennt Fertiges an der Liste, nicht am Tick: Der kommt, bevor die Datenbank den Endstand kennt. Fertiges gilt so lange als neu, bis sein Archiv bereit ist: Teile im Browser (`Jobs::expected`) oder mitten im Umzug halten es auf. Beenden und Update halten mit `halt` an, danach beginnt das Archiv von vorn. Solange Velo Teile liest, lassen sie sich nicht löschen, verschieben oder neu laden (`not_reading`).
- **Archivpasswörter probieren** (`archive::unlock`): erst auflisten, dann je Passwort nur die geschützte Datei prüfen, die am schnellsten geht. Trifft der Dateiname nichts, meldet 7-Zip Erfolg, deshalb die Gegenprobe ohne Passwort. Unter 4 Byte passt die Prüfsumme auch zufällig, dann muss eine größere Datei ebenfalls aufgehen. Das Passwort geht nur über die Standardeingabe an 7-Zip.
- **Archivteile aufräumen** (`archive_cleanup.rs`, `after_unpack`, ab Werk liegen lassen): Weg kommt nur, was seit dem Start unverändert ist und als fertiger Eintrag in der Liste steht, der Eintrag geht mit. Nach „Trotzdem entpacken“ mit Problemen, wenn 7-Zip nicht nachweislich alles gelesen hat (`is_whole`, auch angehängte Daten) oder etwas vom Entpackten fehlt (`Before.content`), bleibt alles liegen. Vor dem endgültigen Löschen schreibt Velo das Entpackte sicher auf die Platte (`secure`). Der Papierkorb läuft nicht über `remove_items`: Fragt Windows nach, stünden sonst alle Downloads. Einträge verschwinden dabei ohne Tick, die Oberfläche holt die Liste neu (`#showArchives`).
- **Browser-Aufträge** überleben einen Neustart als „wartend“ mit neuer Kennung und öffnen von selbst keine Tabs.
- **Updates:** Velo findet nur GitHub-Releases, keine Commits. Zuerst `version` der Erweiterung prüfen und mit `sign_firefox.py` signieren, dann `python tools/publish_release.py <version> "<Neuerungen>"`. Das Release enthält auch `Velo-Firefox.xpi` und `Velo-Chromium.zip`.
- Pipe statt localhost-Port; Host nimmt nur die feste Erweiterungs-ID an.

## IDs und Pfade
- Chromium-Erweiterungs-ID `jajiepaaalpmmgkbiooilbhcipnbppip` (fester Key, Sicherung in `schluessel/`), Firefox-ID `velo@velo.app`, Host-Name `com.velo.app`.
- Installer: `target/release/bundle/nsis/Velo_<ver>_x64-setup.exe` (NSIS, currentUser, Deutsch).
- Erweiterung zum Laden: `dist/extension`; signierte Firefox-Datei: `dist/firefox/Velo-<ver>.xpi`.
- Firefox signieren: Umgebungsvariablen `AMO_JWT_ISSUER`/`AMO_JWT_SECRET` (Benutzer-Variablen), dann `python tools/sign_firefox.py`. Bei neuer Version `version` im Manifest erhöhen.

## Stand (2026-12-19)
Fertig: Engine, Resume/Crash-Resume, UI (Acrylic, Tray, Animationen), VPN-Bindung + Kill-Switch, Link-Erkennung + LinkGrabber, Browser-Erweiterung + Host, Installer, Autostart, Firefox signiert, Filehoster Stufe 1 (siehe crates/hosters).

Neu in 0.3.0: allgemeine Hoster-Erkennung und Downloads über den Browser (Erweiterung 0.2.0). Offen dazu: Planen von Browser-Downloads.

## Ziel (vom Nutzer beschlossen am 2026-12-22, der Reihe nach)
Bei „weiter“ hier nachsehen, Erledigtes abhaken. Veröffentlicht wird nur auf Zusage.
- [x] **Etappe 1, Zuverlässigkeit:** abgelaufene Links auffrischen und weiterladen, Herkunftsseite merken, bei Limit und überlastetem Server warten, nicht bei einer Verbindung pro Server hängen bleiben, `sparse` nach dem Laden zurücknehmen (ISO), Captcha-Seiten erst bei freiem Platz, festes dunkles Fenster bei hellem Windows, Markierung „aus dem Internet“, getarnte Dateinamen
- [x] **Etappe 2, Archive ohne Handarbeit:** Entpacken im Hintergrund mit Warteschlange, automatisch wenn alle Teile da sind, gemerkte Passwörter durchprobieren, danach aufräumen und Ordner öffnen
- [x] **Etappe 3:** mehrteilige Archive als eine aufklappbare Zeile
- **Etappe 4 gestrichen** (Nutzer, 2026-12-22): kein MCP-Zugang, nicht wieder vorschlagen

Danach offen: Update-Reste von Velo im Temp-Ordner (`Velo-*-updater-*`) nach dem Update löschen, gesammelte Links im LinkGrabber behalten, weitere Premium-Accounts und DLC-Import, weitere Scheduler-Aktionen (etwa Shutdown), Queue-Regeln, Video-Grabber yt-dlp, Torrent librqbit, Site-Grabber, Clipboard-Monitor. Alle 165 gesammelten Ideen stehen lokal in `dist/Velo-Ideen.md`.

Click’n’Load läuft auf 127.0.0.1:9666. Velo fragt vor der Online-Prüfung der Links im LinkGrabber. Fertige ZIP-, 7z- und RAR-Archive bietet Velo über der Liste zum Entpacken an, sobald alle Teile da sind (Einstellungen → Archive: Fragen, Automatisch, Nie). Das Fenster öffnet sich nur auf Klick, etwa für ein Passwort oder bei Problemen. Passwörter lassen sich merken (höchstens 20, in der Windows-Anmeldeinformationsverwaltung, `archive_passwords.rs`), gemerkte probiert Velo von selbst. Ausgeblendete Archive lassen sich später über das Menü oder den Detailbereich entpacken. Der Installer bringt 7-Zip mit. Für den Entwicklungsbuild kann 7-Zip installiert oder der absolute Pfad per VELO_7ZIP gesetzt werden.

Pixeldrain, Mediafire und Google Drive melden HTTP-Wartezeiten im LinkGrabber als limitiert. HTTP 429 wird auch ohne Zeitangabe erkannt. Bei HTTP 503 wird ein gültiger Retry-After ausgewertet. Ausgewählte Links mit Wartezeit behalten ihren Termin in SQLite und werden danach über die normale Download-Warteschlange erneut gestartet. Wiederholte Hoster-Limits verschieben den Termin. Ohne Zeitangabe versucht es ein Eintrag der Warteschlange mit wachsendem Abstand von selbst weiter (siehe „Server ausgelastet“). Nur beim Hinzufügen meldet Velo die Ablehnung und legt keinen Eintrag an, außer es belegt die Plätze dort selbst: Dann wartet der neue Eintrag.

Pixeldrain-Konten können unter Einstellungen → Filehoster-Konten mit einem API-Schlüssel verbunden werden. Der Schlüssel liegt in der Windows-Anmeldeinformationsverwaltung und geht nur an Pixeldrain. Andere Hoster verwenden weiterhin ihre bisherigen Auflösungswege.

Verlangt ein Hoster ein Captcha, zeigt der LinkGrabber „Browser“. Nach „Laden“ öffnet Velo die Seite, der Nutzer löst das Captcha, den Rest erledigt die Erweiterung. Der Stand steht über der Download-Liste („Über den Browser“).

Über „Planen“ und den LinkGrabber oder über die Download-Details lassen sich einzelne Starttermine in Ortszeit setzen. Die Warteschlange berücksichtigt den späteren Zeitpunkt aus Starttermin und Hoster-Wartezeit. Termine bleiben in SQLite erhalten. Pausierte Einträge bleiben pausiert, bis sie manuell fortgesetzt werden. Ein einmaliger Pausentermin kann in den Download-Details für wartende und laufende Einträge gespeichert werden. Er löst beim Erreichen eine normale Pause mit Checkpoint aus.

Velo prüft beim Start und alle sechs Stunden auf signierte GitHub-Updates, ohne Anmeldung. Installation mit Neustart über Einstellungen → Updates. Entwickeln und Veröffentlichen: `docs/DEVELOPMENT.md`. Anleitung für Nutzer: `README.md` (Englisch, Startseite) und `README.de.md`. Alles, was Besucher auf GitHub lesen, ist Englisch, auch die Texte der Releases.

Fertige Downloads lassen sich in den Details gegen eine Prüfsumme (SHA-256, SHA-1, MD5, CRC32) abgleichen.

Integrationstests: Mit VELO_7ZIP und einem freien Port 9666 zusätzlich `cargo test -p velo --lib -- --ignored` ausführen.

Ungetestet: Installer auf dem echten System, Kill-Switch mit echtem VPN (Mullvad), Tray-Klick, Hoster gegen echte Live-Seiten.
