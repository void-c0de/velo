//! Fehlerprotokoll auf der Platte, damit sich Probleme spaeter klaeren lassen. Nichts davon wird
//! verschickt. Private Daten filtert `clean`, bevor etwas die Datei erreicht.
//!
//! Geschrieben wird nur in einem eigenen Thread. Wer etwas meldet, wartet nie: Auch unter einer
//! Sperre kostet das nur das Einreihen.

use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{LazyLock, OnceLock};
use std::time::{Duration, Instant};

use regex::{Captures, Regex};
use tauri::Manager as _;
use velo_core::{Item, State};

use crate::waiting::blocking;
use crate::{Res, err};

/// So gross wird eine der beiden Dateien hoechstens
const MAX_FILE: u64 = 1 << 20;
/// So viele Meldungen duerfen auf das Schreiben warten, weitere fallen weg
const MAX_WAITING: usize = 500;
/// Laengere Meldungen werden gekuerzt
const MAX_TEXT: usize = 600;
/// So viel zeigt und kopiert die Oberflaeche
const MAX_SHOWN: u64 = 128 << 10;
/// Dieselbe Meldung zaehlt so lange nur mit
const REPEAT: Duration = Duration::from_secs(60);
const END: &str = "beendet";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Level {
    Info,
    Error,
    Crash,
}

enum Msg {
    Line(Level, &'static str, String),
    Flush(SyncSender<()>),
    Clear(SyncSender<io::Result<()>>),
}

static WRITER: OnceLock<SyncSender<Msg>> = OnceLock::new();

fn send(level: Level, area: &'static str, text: String) {
    if let Some(tx) = WRITER.get() {
        let _ = tx.try_send(Msg::Line(level, area, text));
    }
}

pub fn info(area: &'static str, text: impl Into<String>) {
    send(Level::Info, area, text.into());
}

pub fn error(area: &'static str, text: impl Into<String>) {
    send(Level::Error, area, text.into());
}

/// Wartet kurz, bis alles auf der Platte ist.
fn flush(limit: Duration) {
    let (tx, rx) = sync_channel(1);
    if WRITER.get().is_some_and(|w| w.try_send(Msg::Flush(tx)).is_ok()) {
        let _ = rx.recv_timeout(limit);
    }
}

fn file(data: &Path) -> File {
    File { now: data.join("protokoll.log"), old: data.join("protokoll.alt.log"), max: MAX_FILE }
}

/// Beginnt das Protokoll im Datenordner. Ab jetzt stehen auch Abstuerze darin.
pub fn start(data: &Path) {
    let (tx, rx) = sync_channel(MAX_WAITING);
    if WRITER.set(tx).is_err() {
        return;
    }
    let file = file(data);
    let unclean = file.unclean_end();
    let _ = std::thread::Builder::new().name("protokoll".into()).spawn(move || Writer::new(file).run(rx));
    if unclean {
        error("Start", "Die letzte Sitzung endete unerwartet");
    }
    info("Start", format!("Velo {} gestartet", env!("CARGO_PKG_VERSION")));
    velo_core::trace::listen(|text| error("Download", text));
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let text = p.payload().downcast_ref::<&str>().map(|s| s.to_string());
        let text = text.or_else(|| p.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        let at = p.location().map(|l| format!("{}:{}", source(l.file()), l.line())).unwrap_or_default();
        send(Level::Crash, "Absturz", format!("{at} {text}"));
        // Nur wenn Velo gleich endet. Sonst liefe die Wartezeit vielleicht unter einer Sperre.
        if cfg!(panic = "abort") || std::thread::current().name() == Some("main") {
            flush(Duration::from_millis(500));
        }
        before(p);
    }));
}

/// Velo endet jetzt.
pub fn finish() {
    info("Ende", END);
    flush(Duration::from_millis(500));
}

/// Quelldatei ohne den Ordner, in dem gebaut wurde
fn source(file: &str) -> String {
    let parts: Vec<&str> = file.split(['/', '\\']).collect();
    parts[parts.len().saturating_sub(3)..].join("/")
}

// ---- Datei ----

struct File {
    now: PathBuf,
    old: PathBuf,
    max: u64,
}

impl File {
    /// Ist die Datei voll, ersetzt sie die aeltere und eine neue beginnt.
    fn append(&self, line: &str) -> io::Result<()> {
        if fs::metadata(&self.now).is_ok_and(|m| m.len() + line.len() as u64 + 1 > self.max) {
            fs::rename(&self.now, &self.old)?;
        }
        let mut f = fs::OpenOptions::new().create(true).append(true).open(&self.now)?;
        f.write_all(format!("{line}\n").as_bytes())
    }

    /// Die letzten `max` Bytes, immer ganze Zeilen
    fn tail(&self, max: u64) -> io::Result<String> {
        let mut data = Vec::new();
        for path in [&self.old, &self.now] {
            match fs::File::open(path) {
                Ok(mut f) => {
                    let size = f.metadata()?.len();
                    f.seek(SeekFrom::Start(size.saturating_sub(max + 1)))?;
                    f.read_to_end(&mut data)?;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        let from = data.len().saturating_sub(max as usize);
        let cut = match from {
            0 => 0,
            n => data[n - 1..].iter().position(|b| *b == b'\n').map_or(data.len(), |i| n + i),
        };
        Ok(String::from_utf8_lossy(&data[cut..]).into_owned())
    }

    fn clear(&self) -> io::Result<()> {
        for path in [&self.old, &self.now] {
            match fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// Fehlt am Schluss die Zeile vom Beenden?
    fn unclean_end(&self) -> bool {
        let text = self.tail(4096).unwrap_or_default();
        text.lines().next_back().is_some_and(|l| !l.ends_with(END))
    }
}

struct Writer {
    file: File,
    last: Option<(Level, &'static str, String, Instant)>,
    repeats: u32,
}

impl Writer {
    fn new(file: File) -> Self {
        Self { file, last: None, repeats: 0 }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        for msg in rx {
            match msg {
                Msg::Line(level, area, text) => self.line(level, area, &text, Instant::now()),
                Msg::Flush(done) => {
                    self.told_repeats();
                    let _ = done.try_send(());
                }
                Msg::Clear(done) => {
                    (self.last, self.repeats) = (None, 0);
                    let _ = done.try_send(self.file.clear());
                }
            }
        }
    }

    fn line(&mut self, level: Level, area: &'static str, text: &str, now: Instant) {
        let text = clean(text);
        if self.last.as_ref().is_some_and(|(l, a, t, at)| *l == level && *a == area && *t == text && now.duration_since(*at) < REPEAT) {
            self.repeats += 1;
            return;
        }
        self.told_repeats();
        let mark = match level {
            Level::Info => "      ",
            Level::Error => "FEHLER",
            Level::Crash => "CRASH ",
        };
        let _ = self.file.append(&format!("{} {mark} [{area}] {text}", clock()));
        self.last = Some((level, area, text, now));
    }

    fn told_repeats(&mut self) {
        let n = std::mem::take(&mut self.repeats);
        if n > 0 {
            let _ = self.file.append(&format!("{}        … noch {n}-mal", clock()));
        }
    }
}

#[cfg(windows)]
fn clock() -> String {
    // SAFETY: fuellt nur die uebergebene Struktur.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        t
    };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

#[cfg(not(windows))]
fn clock() -> String {
    std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs().to_string()
}

// ---- Private Daten ----

/// Entfernt alles Private: Adressen bis auf den Host, Namen, Pfade, Zugangsdaten. Im Zweifel
/// faellt eher zu viel weg.
pub(crate) fn clean(text: &str) -> String {
    type Rules = Vec<(Regex, &'static str)>;
    fn rules(list: &[(&str, &'static str)]) -> Rules {
        list.iter().map(|(re, to)| (Regex::new(re).expect("fester Ausdruck"), *to)).collect()
    }
    static BEFORE: LazyLock<Rules> = LazyLock::new(|| {
        rules(&[
            (r"(?i)\b(magnet|data|blob|javascript|file|about):\S+", "$1:…"),
            (r"(?i)\b(set-cookie|cookie|authorization|bearer)\b.*", "$1 …"),
            (r"(?i)([\w-]*(?:passwor[td]|kennwort|token|secret|api[-_ ]?key|schl\w{1,2}ssel|session|signature|sid))\s*[:=].*", "$1: …"),
            // Hier folgt ein freier Text mit Namen: Nur der feste Anfang und die Fehlernummer bleiben
            (r"(?i)(Archivs fehlt|Archiv ist beschädigt|existiert bereits|Ordner nicht gefunden|7-Zip|Ungültige Adresse):.*?(?: (\(os error \d+\)))?$", "$1: … $2"),
            // Sonst stehen Namen und Ordner in Anfuehrungszeichen (201E und 201C: unten und oben). Ein
            // Name kann selbst welche enthalten, deshalb bis zum letzten.
            (r"\u{201E}.*\u{201C}|\u{201E}.*", "\u{201E}…\u{201C}"),
            (r#""[^"]*(?:"|$)"#, "\"…\""),
        ])
    });
    static AFTER: LazyLock<Rules> = LazyLock::new(|| {
        // Konto- und Ordnername von Windows, falls sie doch irgendwo stehen
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        let names = [std::env::var("USERNAME").unwrap_or_default(), home.rsplit(['\\', '/']).next().unwrap_or_default().into()];
        let names: Vec<String> = names.iter().filter(|n| n.chars().count() >= 3).map(|n| regex::escape(n)).collect();
        let mut all = rules(&[
            (r"[^\s@/]+@[^\s@/]+\.[^\s@/]+", "…@…"),
            (r"(?i)\b((?:[a-z0-9-]+\.)+[a-z]{2,}(?::\d+)?)[/?#]\S*", "$1/…"),
            (
                r"(?i)[^\s/\\:]+\.(?:zip|rar|7z|r\d\d|tar|gz|xz|bz2|iso|img|exe|msi|apk|dmg|pdf|epub|docx?|xlsx?|pptx?|txt|csv|jpe?g|png|gif|webp|mp[34]|m4[av]|mkv|avi|mov|webm|flac|wav|ogg|srt|dlc|velo-part|velo-alt)\b\S*",
                "…",
            ),
        ]);
        if !names.is_empty() {
            all.extend(rules(&[(&format!(r"(?i)\b(?:{})\b", names.join("|")), "…")]));
        }
        all
    });
    fn apply(rules: &Rules, text: String) -> String {
        rules.iter().fold(text, |t, (re, to)| re.replace_all(&t, *to).into_owned())
    }
    static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)([a-z][a-z0-9+.-]*)://(\S*)").unwrap());
    static PATH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)(?:\\\\\?\\)?(?:\b[a-z]:[\\/]|\\\\)[^:"<>|?*\u{201E}\u{201C}]*"#).unwrap());
    static SECRET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z0-9+/_=-]{20,}").unwrap());

    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = URL.replace_all(&text, |c: &Captures| {
        let host = c[2].split(['/', '?', '#', '\\']).next().unwrap_or_default();
        let host = host.rsplit('@').next().unwrap_or_default();
        let host: String = host.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | ':')).collect();
        format!("{}://{}/…", &c[1], host.trim_end_matches(':'))
    });
    let text = apply(&BEFORE, text.into_owned());
    let text = PATH.replace_all(&text, |c: &Captures| {
        // Die Fehlernummer von Windows ist das Wichtigste
        let code = c[0].find(" (os error").map_or("", |at| &c[0][at..]);
        format!("<Pfad>{code}")
    });
    let text = apply(&AFTER, text.into_owned());
    let text = SECRET.replace_all(&text, |c: &Captures| {
        let has = |f: fn(&char) -> bool| c[0].chars().any(|c| f(&c));
        if has(char::is_ascii_digit) && has(char::is_ascii_alphabetic) { "…".into() } else { c[0].to_string() }
    });
    let text = text.trim_end();
    match text.char_indices().nth(MAX_TEXT) {
        Some((at, _)) => format!("{} …", &text[..at]),
        None => text.to_string(),
    }
}

// ---- Was im Protokoll steht ----

/// Merkt sich den Stand der Downloads und meldet neue Fehler.
#[derive(Default)]
pub struct Failures {
    known: Option<std::collections::HashMap<i64, (State, Option<String>)>>,
}

impl Failures {
    /// Neue Fehler seit dem letzten Mal. Beim ersten Mal keine: Die standen schon im Protokoll.
    pub fn update(&mut self, items: &[Item]) -> Vec<String> {
        let state = items.iter().map(|i| (i.id, (i.state, i.error.clone()))).collect();
        let Some(old) = self.known.replace(state) else { return Vec::new() };
        let new = |i: &&Item| i.error.is_some() && old.get(&i.id).is_none_or(|(s, e)| (*s, e) != (i.state, &i.error));
        items.iter().filter(new).map(describe).collect()
    }
}

fn describe(i: &Item) -> String {
    let mut text = i.error.clone().unwrap_or_default();
    // Adresse zuerst, der Dateiname steckt oft darin. Hoster nennen manchmal nur die Kennung am Ende.
    let id = i.url.rsplit('/').next().unwrap_or_default();
    for private in [&i.url, &i.path, &i.filename, id] {
        if private.chars().count() > 2 {
            text = text.replace(private, "…");
        }
    }
    let host = url::Url::parse(&i.url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    let what = match i.state {
        State::Failed => "fehlgeschlagen",
        State::Queued => "wartet",
        State::Running => "aktiv",
        State::Paused => "pausiert",
        State::Done => "fertig",
    };
    format!("nr. {} von {host} {what}: {text}", i.id)
}

/// Meldet, wenn die VPN-Sperre greift oder endet.
pub fn vpn(status: &velo_core::NetStatus) {
    static BLOCKED: AtomicBool = AtomicBool::new(false);
    if BLOCKED.swap(status.blocked, Ordering::Relaxed) != status.blocked {
        if status.blocked {
            info("VPN", "Sperre aktiv, die gewählte Schnittstelle fehlt");
        } else {
            info("VPN", "Sperre aufgehoben");
        }
    }
}

// ---- Fuer die Einstellungen ----

#[tauri::command]
pub async fn read_log(app: tauri::AppHandle) -> Res<String> {
    let data = app.path().app_data_dir().map_err(err)?;
    blocking(move || {
        flush(Duration::from_secs(1));
        file(&data).tail(MAX_SHOWN).map_err(err)
    })
    .await?
}

#[tauri::command]
pub async fn clear_log() -> Res<()> {
    blocking(|| {
        let (tx, rx) = sync_channel(1);
        let late = || "Das Protokoll lässt sich nicht leeren.".to_string();
        WRITER.get().and_then(|w| w.try_send(Msg::Clear(tx)).ok()).ok_or_else(late)?;
        rx.recv_timeout(Duration::from_secs(3)).map_err(|_| late())?.map_err(|_| late())
    })
    .await?
}

/// Technische Ursache einer Meldung, die der Nutzer nur vereinfacht sieht, oder ein Fehler der Oberflaeche.
#[tauri::command]
pub fn log_error(text: String) {
    error("Oberfläche", text.chars().take(4 * MAX_TEXT).collect::<String>());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::awake::tests::item;

    fn temp(max: u64) -> (tempfile::TempDir, File) {
        let dir = tempfile::tempdir().unwrap();
        let f = File { max, ..file(dir.path()) };
        (dir, f)
    }

    #[test]
    fn adressen_bis_auf_den_host() {
        for (text, want) in [
            ("error sending request for url (https://cdn.example/geheim/a.zip?token=abc): refused", "error sending request for url (https://cdn.example/… refused"),
            ("http://nutzer:pass@h.example:8080/x#y weg", "http://h.example:8080/… weg"),
            ("siehe h.example/datei/geheim?x=1 bitte", "siehe h.example/… bitte"),
            ("https://h.example/a|b(c)'d weg", "https://h.example/… weg"),
            ("magnet:?xt=urn:btih:abc weg", "magnet:… weg"),
        ] {
            assert_eq!(clean(text), want);
        }
    }

    #[test]
    fn keine_namen_und_pfade() {
        for text in [
            r"C:\Users\geheim\Mein Ordner\geheim.zip: Zugriff verweigert (os error 5)",
            r"Datei C:\Users\geheim\x y (os error 5)",
            r"\\server\geheim\x: weg (os error 5)",
            r"\\?\C:\geheim\x: weg (os error 5)",
            "D:/geheim/x: weg (os error 5)",
            "In „D:\\geheim: x“ darf Velo nicht schreiben (os error 5)",
            "Der Server liefert „geheim.part2.rar“ statt „geheim.part1.rar“ (os error 5)",
            "Os { path: \"C:\\\\geheim\\\\x\" } (os error 5)",
            "Das Archiv ist beschädigt: geheim.7z.001 (os error 5)",
            "Das Archiv ist beschädigt: „Steuer geheim 2024/Auszug geheim.heic“ (os error 5)",
            // Auch der Name selbst darf Anfuehrungszeichen enthalten
            "Nicht geladen: „Urlaub „Anna“ geheim“. Zugriff verweigert (os error 5)",
            "Ordner nicht gefunden: D:\\Fotos „Anna“ geheim (os error 5)",
        ] {
            let got = clean(text);
            assert!(!got.contains("geheim") && got.ends_with("(os error 5)"), "{text} -> {got}");
        }
    }

    #[test]
    fn keine_namen_aus_fremden_ausgaben() {
        assert_eq!(clean("7-Zip: ERROR: Befund geheim Meier.heic Can not open"), "7-Zip: …");
        assert_eq!(clean("Ungültige Adresse: mein geheim er Text: relative URL without a base"), "Ungültige Adresse: …");
    }

    #[test]
    fn keine_zugangsdaten() {
        for text in [
            "Cookie: a=geheim; b=geheim",
            "Authorization: Basic geheim",
            "Bearer geheim",
            "Archivpasswort: geheim mit Leerzeichen",
            "api_key=geheim",
            "API-Key: geheim",
            "session = geheim",
            "geheim@mail.example schreibt",
            "Antwort geheim1234567890abcdef weg",
        ] {
            assert!(!clean(text).contains("geheim"), "{text} -> {}", clean(text));
        }
        // Lange deutsche Woerter sind kein Schluessel
        let text = "Die Windows-Anmeldeinformationsverwaltung antwortet nicht";
        assert_eq!(clean(text), text);
    }

    #[test]
    fn nie_der_windows_name() {
        if let Ok(name) = std::env::var("USERNAME")
            && name.len() >= 3
        {
            assert!(!clean(&format!("Konto {} fehlt", name.to_uppercase())).to_lowercase().contains(&name.to_lowercase()));
        }
    }

    #[test]
    fn eine_zeile_und_nicht_zu_lang() {
        assert_eq!(clean("a\r\n\tb"), "a b");
        assert!(clean(&"ä ".repeat(5000)).chars().count() <= MAX_TEXT + 2);
    }

    #[test]
    fn bleibt_unter_der_grenze_und_behaelt_das_neueste() {
        let (dir, f) = temp(1000);
        for i in 0..500 {
            f.append(&format!("Zeile {i}")).unwrap();
        }
        let size: u64 = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum();
        assert!(size <= 2000, "{size}");
        let text = f.tail(1 << 20).unwrap();
        assert!(text.ends_with("Zeile 498\nZeile 499\n"));
        // Ausschnitt ueber beide Dateien, nur ganze Zeilen
        let some = f.tail(1100).unwrap();
        assert!(some.len() <= 1100 && some.len() > 1050 && some.starts_with("Zeile ") && text.ends_with(&some), "{some}");
        f.clear().unwrap();
        assert_eq!(f.tail(100).unwrap(), "");
        f.clear().unwrap();
    }

    #[test]
    fn gleiche_meldungen_zaehlen_nur_mit() {
        let (_dir, f) = temp(MAX_FILE);
        let (mut w, t) = (Writer::new(f), Instant::now());
        for secs in [0, 2, 4, 70] {
            w.line(Level::Error, "Test", "Server weg", t + Duration::from_secs(secs));
        }
        w.line(Level::Info, "Test", "Server da", t + Duration::from_secs(71));
        let text = w.file.tail(9999).unwrap();
        let lines: Vec<&str> = text.lines().map(|l| &l[20..]).collect();
        assert_eq!(lines, ["FEHLER [Test] Server weg", "       … noch 2-mal", "FEHLER [Test] Server weg", "       [Test] Server da"]);
    }

    #[test]
    fn erkennt_ein_unerwartetes_ende() {
        let (_dir, f) = temp(MAX_FILE);
        assert!(!f.unclean_end(), "erster Start");
        let mut w = Writer::new(f);
        w.line(Level::Info, "Start", "Velo gestartet", Instant::now());
        assert!(w.file.unclean_end());
        w.line(Level::Info, "Ende", END, Instant::now());
        assert!(!w.file.unclean_end());
    }

    #[test]
    fn meldet_jeden_neuen_fehler_einmal_und_ohne_namen() {
        let mut f = Failures::default();
        let broken = |state, e: &str| Item {
            error: Some(e.into()),
            url: "https://h.example/ordner/Mein Urlaub.bin".into(),
            filename: "Mein Urlaub.bin".into(),
            path: r"D:\Mein Urlaub.bin".into(),
            ..item(1, state)
        };
        let failed = broken(State::Failed, "Mein Urlaub.bin: Status 404");
        assert!(f.update(std::slice::from_ref(&failed)).is_empty(), "von vor dem Start");
        assert!(f.update(std::slice::from_ref(&failed)).is_empty());
        assert!(f.update(&[item(1, State::Running)]).is_empty());
        assert_eq!(f.update(&[failed]), ["nr. 1 von h.example fehlgeschlagen: …: Status 404"]);
        assert_eq!(f.update(&[broken(State::Queued, "Keine Verbindung")]), ["nr. 1 von h.example wartet: Keine Verbindung"]);
    }

    #[test]
    fn quelldatei_ohne_bauordner() {
        assert_eq!(source(r"C:\Users\geheim\velo\crates\core\src\lib.rs"), "core/src/lib.rs");
        assert_eq!(source("lib.rs"), "lib.rs");
    }
}
