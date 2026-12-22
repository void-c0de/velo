use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Meldung nach „Abbrechen“. Die Oberflaeche zeigt sie nicht als Fehler.
pub const CANCELLED: &str = "Abgebrochen";
pub const PASSWORD: &str = "Archivpasswort fehlt oder ist falsch.";
pub const DOUBT: &str = "Das Passwort ist falsch oder das Archiv ist beschädigt.";
/// Mehr Fehlertext liest Velo nicht aus
const MAX_STDERR: usize = 1024 * 1024;

/// Fortschritt in Prozent und Abbruch eines laufenden Auftrags
#[derive(Clone, Copy)]
pub struct Watch<'a> {
    pub cancelled: &'a AtomicBool,
    pub progress: &'a (dyn Fn(u8) + Sync),
}

impl Watch<'_> {
    pub fn check(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Relaxed) { Err(CANCELLED.into()) } else { Ok(()) }
    }
}

pub fn find_tool(bundled: Option<PathBuf>) -> Option<PathBuf> {
    [
        bundled,
        std::env::var_os("VELO_7ZIP").map(PathBuf::from),
        std::env::var_os("ProgramFiles").map(|dir| PathBuf::from(dir).join("7-Zip").join("7z.exe")),
    ]
    .into_iter()
    .flatten()
    .find(|path| path.is_absolute() && path.is_file())
}

fn archive_type(path: &Path, header: &[u8]) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "zip" if header.starts_with(b"PK\x03\x04") || header.starts_with(b"PK\x05\x06") => {
            Some("zip")
        }
        "7z" if header.starts_with(b"7z\xbc\xaf\x27\x1c") => Some("7z"),
        "rar" if header.starts_with(b"Rar!\x1a\x07\x01\x00") => Some("Rar5"),
        "rar" if header.starts_with(b"Rar!\x1a\x07\x00") => Some("Rar"),
        _ => None,
    }
}

fn validate_listing(listing: &str) -> Result<(), String> {
    for line in listing.lines() {
        let Some((field, value)) = line.split_once(" = ") else {
            continue;
        };
        let unsafe_entry = match field {
            "Path" => value
                .split(['/', '\\'])
                .any(|part| part.is_empty() || velo_engine::filename::windows_name(part) != part),
            "Symbolic Link" | "Hard Link" | "Copy Link" => !value.is_empty(),
            "Alternate Stream" => value == "+",
            "Attributes" => value
                .split_whitespace()
                .any(|mode| mode.starts_with('l') && mode.len() == 10),
            _ => false,
        };
        if unsafe_entry {
            return Err("Archiv enthält einen unsicheren Pfad oder einen Dateilink.".into());
        }
    }
    Ok(())
}

fn validate_tree(directory: &Path) -> io::Result<()> {
    let mut pending = vec![directory.to_path_buf()];
    while let Some(path) = pending.pop() {
        for entry in path.read_dir()? {
            let entry = entry?;
            let ty = entry.file_type()?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if entry.metadata()?.file_attributes() & 0x400 != 0 {
                    return Err(io::Error::other("Archiv enthält einen Dateilink."));
                }
            }
            if ty.is_dir() {
                pending.push(entry.path());
            } else if !ty.is_file() {
                return Err(io::Error::other("Archiv enthält einen Dateilink."));
            }
        }
    }
    Ok(())
}

/// 7-Zip schreibt „ 42% 3 T Datei“ und ueberschreibt die Zeile mit `\r` oder Rueckschritten.
fn percent(line: &[u8]) -> Option<u8> {
    let line = line.trim_ascii_start();
    let n = line.iter().position(|b| !b.is_ascii_digit())?;
    if line[n] != b'%' {
        return None;
    }
    std::str::from_utf8(&line[..n]).ok()?.parse().ok().filter(|p| *p <= 100)
}

/// Liest bis zum Ende mit, damit 7-Zip nie auf Velo wartet. Behaelt hoechstens `max` Bytes.
fn drain(mut from: impl Read, max: usize, mut seen: impl FnMut(&[u8])) -> Vec<u8> {
    let (mut all, mut buf) = (Vec::new(), [0; 8192]);
    while let Ok(n @ 1..) = from.read(&mut buf) {
        seen(&buf[..n]);
        all.extend(&buf[..n.min(max - all.len())]);
    }
    all
}

struct Finished {
    ok: bool,
    stdout: Vec<u8>,
    stderr: String,
}

/// Fuehrt 7-Zip aus. Beim Abbrechen endet nur dieser eine Prozess.
fn run(
    binary: &Path,
    archive: &Path,
    format: &str,
    action: &str,
    switches: &[OsString],
    password: Option<&str>,
    watch: Watch,
) -> Result<Finished, String> {
    watch.check()?;
    let listing = action == "l";
    let mut command = Command::new(binary);
    command
        .arg(action)
        .arg(format!("-t{format}"))
        .arg("-sccUTF-8")
        .args(if listing { &["-bsp0"][..] } else { &["-bsp1", "-bso0"] });
    command.args(switches).arg("--").arg(archive);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Ohne Fenster und mit niedrigerem Vorrang: Downloads und Oberflaeche bleiben fluessig
        command.creation_flags(0x0800_0000 | 0x4000);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("7-Zip konnte nicht gestartet werden: {e}"))?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (stdout, stderr) = (stdout.expect("Ausgabe ist verbunden"), stderr.expect("Fehlerausgabe ist verbunden"));
    let input = child
        .stdin
        .take()
        .expect("Standardeingabe ist verbunden")
        .write_all(format!("{}\n", password.unwrap_or_default()).as_bytes());
    let (status, stdout, stderr) = std::thread::scope(|s| {
        let out = s.spawn(move || {
            if listing {
                return drain(stdout, usize::MAX, |_| {});
            }
            let (mut line, mut last) = (Vec::new(), None);
            drain(stdout, 0, |chunk| {
                for &b in chunk {
                    if matches!(b, b'\r' | b'\n' | 8) {
                        line.clear();
                    } else if line.len() < 8 {
                        line.push(b);
                        if let Some(p) = percent(&line).filter(|p| last != Some(*p)) {
                            last = Some(p);
                            (watch.progress)(p);
                        }
                    }
                }
            })
        });
        let err = s.spawn(move || drain(stderr, MAX_STDERR, |_| {}));
        let status = loop {
            if watch.cancelled.load(Ordering::Relaxed) {
                let _ = child.kill();
                break child.wait();
            }
            match child.try_wait() {
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Ok(Some(status)) => break Ok(status),
                Err(e) => break Err(e),
            }
        };
        (status, out.join().unwrap_or_default(), err.join().unwrap_or_default())
    });
    watch.check()?;
    let status = status.map_err(|e| e.to_string())?;
    if let Err(e) = input
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        return Err(e.to_string());
    }
    Ok(Finished { ok: status.success(), stdout, stderr: String::from_utf8_lossy(&stderr).into_owned() })
}

#[derive(Debug, Default, PartialEq)]
struct Entry {
    path: String,
    encrypted: bool,
    /// Alter Schutz von ZIP: Jedes 256. falsche Passwort faellt erst beim Entpacken auf
    weak: bool,
    /// In diesem Teil beginnt die Datei, ab 0
    volume: u32,
    size: u64,
    /// So viel muss 7-Zip entpacken, um diese Datei zu pruefen
    cost: u64,
}

/// Dateien aus `7z l -slt`, ohne Ordner
fn entries(listing: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    // Bei 7z und RAR haengen Dateien aneinander. Die Groessen stammen aus fremden Dateien.
    let (mut solid, mut block) = (false, None);
    let (mut before, mut blocks) = (0u64, HashMap::<u64, u64>::new());
    let mut done = |e: &mut Entry, solid: bool, block: Option<u64>| {
        before = before.saturating_add(e.size);
        let in_block = block.map(|b| {
            let sum = blocks.entry(b).or_default();
            *sum = sum.saturating_add(e.size);
            *sum
        });
        e.cost = in_block.unwrap_or(if solid { before } else { e.size });
    };
    // Bei 7z gibt es kein Feld „Folder“, nur die Attribute, etwa „D“ oder „RD drwxr-xr-x“
    let mut folder = None;
    for (field, value) in listing.lines().filter_map(|l| l.split_once(" = ")) {
        match (field, all.last_mut()) {
            ("Path", _) => {
                let (solid, block) = (std::mem::take(&mut solid), block.take());
                if folder.take() == Some(true) {
                    all.pop();
                } else if let Some(e) = all.last_mut() {
                    done(e, solid, block);
                }
                all.push(Entry { path: value.into(), ..Default::default() });
            }
            ("Folder", _) => folder = Some(value == "+"),
            ("Attributes", _) => _ = folder.get_or_insert(value.split(' ').next().is_some_and(|a| a.contains('D'))),
            ("Size", Some(e)) => e.size = value.trim().parse().unwrap_or(0),
            ("Block", _) => block = value.trim().parse().ok(),
            ("Solid", _) => solid = value == "+",
            ("Encrypted", Some(e)) => e.encrypted = value == "+",
            ("Method", Some(e)) => e.weak = value.contains("ZipCrypto"),
            ("Volume Index", Some(e)) => e.volume = value.trim().parse().unwrap_or(0),
            _ => {}
        }
    }
    if folder == Some(true) {
        all.pop();
    } else if let Some(e) = all.last_mut() {
        done(e, solid, block);
    }
    all
}

/// Was 7-Zip bemaengelt
#[derive(Debug, Default, PartialEq)]
struct Faults {
    password: bool,
    /// Falsches Passwort oder Schaden, das laesst sich nicht unterscheiden
    doubt: bool,
    /// Fehlende Teile
    missing: Vec<String>,
    /// Beschaedigte Dateien im Archiv
    files: Vec<String>,
    /// Das Archiv selbst ist unlesbar oder abgeschnitten
    archive: bool,
}

fn faults(stderr: &str, format: &str, entries: &[Entry]) -> Faults {
    let mut found = Faults::default();
    let mut unsure = Vec::new();
    for line in stderr.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("Missing volume : ") {
            found.missing.push(name.rsplit(['/', '\\']).next().unwrap_or(name).into());
        } else if line.starts_with("Cannot open encrypted archive") {
            found.password = true;
        } else if let Some((what, name)) = line.strip_prefix("ERROR: ").and_then(|l| l.split_once(" : ")) {
            match what {
                "Wrong password" => found.password = true,
                _ if what.ends_with("Wrong password?") => unsure.push(name.to_string()),
                "CRC Failed" | "Data Error" | "Unexpected end of data" | "Headers Error" => found.files.push(name.into()),
                _ => {}
            }
        } else if matches!(line, "Headers Error" | "Unexpected end of archive" | "Is not archive" | "Data Error" | "CRC Error")
            || line.starts_with("Cannot open the file as")
        {
            found.archive = true;
        }
    }
    // ZIP mit AES und RAR5 erkennen ein falsches Passwort sicher. Bei den anderen passt dann keine Datei.
    let none_fits = found.files.is_empty() && !unsure.is_empty() && unsure.len() >= entries.iter().filter(|e| e.encrypted).count();
    match format {
        "Rar5" => {}
        "zip" => found.doubt = none_fits && entries.iter().any(|e| e.weak),
        _ => found.password |= none_fits,
    }
    found.files.extend(unsure);
    if found.password {
        found.files.clear();
        found.archive = false;
        found.doubt = false;
    }
    let mut seen = std::collections::HashSet::new();
    found.files.retain(|f| seen.insert(f.clone()));
    found
}

/// Verstaendliche Meldung. Das Passwort steht nie darin.
fn failure(f: &Faults, stderr: &str, password: Option<&str>) -> String {
    if f.password {
        return PASSWORD.into();
    }
    if f.doubt {
        return if password.is_none_or(str::is_empty) { PASSWORD } else { DOUBT }.into();
    }
    if let Some(name) = f.missing.first() {
        return format!("Ein Teil des Archivs fehlt: „{name}“");
    }
    if let Some(name) = f.files.first() {
        return format!("Das Archiv ist beschädigt: „{name}“");
    }
    let mut details = stderr.trim().to_string();
    if let Some(p) = password.filter(|p| !p.is_empty()) {
        details = details.replace(p, "***");
    }
    if details.is_empty() {
        "Das Archiv konnte nicht entpackt werden.".into()
    } else {
        format!("7-Zip: {}", details.chars().take(500).collect::<String>())
    }
}

/// 7-Zip liest das Passwort als eine Zeile.
fn usable(password: &str) -> bool {
    password.len() <= 4096 && !password.contains(['\n', '\r', '\0'])
}

pub fn format_of(archive: &Path, password: Option<&str>) -> Result<&'static str, String> {
    if password.is_some_and(|p| !usable(p)) {
        return Err("Das Archivpasswort ist zu lang oder enthält einen Zeilenumbruch.".into());
    }
    if !archive.is_file() {
        return Err("Die Archivdatei fehlt.".into());
    }
    let is_zip = archive.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    let mut header = Vec::new();
    File::open(archive)
        .and_then(|file| file.take(8).read_to_end(&mut header))
        .map_err(|e| e.to_string())?;
    // Bei x.z01, x.z02 … x.zip steht der Anfang des Archivs in der .z01
    let split = || (is_zip && archive.with_extension("z01").is_file()).then_some("zip");
    Ok(archive_type(archive, &header).or_else(split).ok_or("Das Archiv ist keine unterstützte ZIP-, 7z- oder RAR-Datei.")?)
}

/// Inhalt auflisten. Auch mit Fehlern, solange sich das Archiv mit dem Passwort oeffnen laesst.
fn list(binary: &Path, archive: &Path, format: &str, password: Option<&str>, watch: Watch) -> Result<(Finished, String), String> {
    let done = run(binary, archive, format, "l", &["-ba".into(), "-slt".into()], password, watch)?;
    // Nicht nur nach dem Wort suchen: 7-Zip nennt auch den Dateinamen. Ein „?“ kommt darin nie vor.
    if done.stderr.lines().map(str::trim).any(|l| l.ends_with("Wrong password?") || l.trim_start_matches("ERROR: ").starts_with("Wrong password")) {
        return Err(PASSWORD.into());
    }
    let text = std::str::from_utf8(&done.stdout).map_err(|e| e.to_string())?.to_string();
    Ok((done, text))
}

/// Inhalt eines Archivs, das sich fehlerfrei auflisten laesst und nichts Unsicheres enthaelt
fn contents(binary: &Path, archive: &Path, format: &str, password: Option<&str>, watch: Watch) -> Result<Vec<Entry>, String> {
    let (done, listing) = list(binary, archive, format, password, watch)?;
    let entries = entries(&listing);
    if !done.ok {
        let mut text = done.stderr;
        if text.trim().is_empty() {
            // Einen fehlenden Teil nennt 7-Zip hier nur im Kopf der Liste, und den laesst `-ba` weg
            let full = run(binary, archive, format, "l", &["-slt".into()], password, watch)?;
            let full = String::from_utf8_lossy(&full.stdout);
            let head = full.lines().take_while(|l| !l.starts_with("----------"));
            text = head.filter_map(|l| l.strip_prefix("ERROR = ")).collect::<Vec<_>>().join("\n");
        }
        return Err(failure(&faults(&text, format, &entries), &text, password));
    }
    validate_listing(&listing)?;
    Ok(entries)
}

/// Ergebnis von „Archiv prüfen“
#[derive(Debug, Default, PartialEq)]
pub struct Tested {
    pub files: usize,
    pub damaged: Vec<String>,
    pub missing: Vec<String>,
    /// Teile, in denen je ein Fehler steckt: von, bis (ab 1)
    pub ranges: Vec<(u32, u32)>,
    /// Vielleicht stimmt auch nur das Passwort nicht
    pub doubt: bool,
}

impl Tested {
    pub fn clean(&self) -> bool {
        self.damaged.is_empty() && self.missing.is_empty() && self.ranges.is_empty() && !self.doubt
    }
}

/// Prueft das Archiv, ohne etwas zu entpacken.
pub fn test(binary: &Path, archive: &Path, password: Option<&str>, watch: Watch) -> Result<Tested, String> {
    let format = format_of(archive, password)?;
    let (_, listing) = list(binary, archive, format, password, watch)?;
    let entries = entries(&listing);
    let done = run(binary, archive, format, "t", &[], password, watch)?;
    if done.ok {
        return Ok(Tested { files: entries.len(), ..Default::default() });
    }
    let f = faults(&done.stderr, format, &entries);
    let no_password = f.doubt && password.is_none_or(str::is_empty);
    if f.password || no_password || (f.missing.is_empty() && f.files.is_empty() && !f.archive) {
        return Err(failure(&f, &done.stderr, password));
    }
    let range = |name: &String| {
        let at = entries.iter().position(|e| e.path == *name)?;
        Some((entries[at].volume + 1, entries.get(at + 1).map_or(u32::MAX, |next| next.volume + 1)))
    };
    let mut ranges: Vec<_> = if f.missing.is_empty() { f.files.iter().filter_map(range).collect() } else { Vec::new() };
    if f.archive && ranges.is_empty() {
        ranges.push((1, u32::MAX));
    }
    let damaged = if f.doubt { Vec::new() } else { f.files };
    Ok(Tested { files: entries.len(), damaged, missing: f.missing, ranges, doubt: f.doubt })
}

/// Welches der Passwoerter passt? `None`: Es ist keines noetig.
/// Geprueft wird nur die geschuetzte Datei, die am schnellsten geht, nicht das ganze Archiv.
pub fn unlock(binary: &Path, archive: &Path, passwords: &[String], watch: Watch) -> Result<Option<String>, String> {
    let watch = Watch { progress: &|_| {}, ..watch };
    let format = format_of(archive, None)?;
    let mut passwords = passwords.iter().filter(|p| !p.is_empty() && usable(p)).peekable();
    let entries = match contents(binary, archive, format, None, watch) {
        // Auch die Namen sind geschuetzt: Mit dem richtigen Passwort laesst sich das Archiv auflisten
        Err(e) if e == PASSWORD => {
            for p in passwords {
                match contents(binary, archive, format, Some(p), watch) {
                    Err(e) if e == PASSWORD => {}
                    other => return other.map(|_| Some(p.clone())),
                }
            }
            return Err(e);
        }
        other => other?,
    };
    if !entries.iter().any(|e| e.encrypted) {
        return Ok(None);
    }
    if passwords.peek().is_none() {
        return Err(PASSWORD.into());
    }
    // Lauter leere Dateien: Da gibt es nichts zu pruefen
    let Some(probe) = entries.iter().filter(|e| e.encrypted && e.size > 0).min_by_key(|e| e.cost) else {
        return Ok(passwords.next().cloned());
    };
    let only = ["-spd".into(), format!("-i!{}", probe.path).into()];
    // Trifft der Name nichts, meldet 7-Zip Erfolg, dann passte jedes Passwort. Ohne Passwort darf es
    // also nicht klappen, sonst muss das ganze Archiv herhalten.
    let missed = run(binary, archive, format, "t", &only, None, watch)?.ok;
    let (switches, checked) = if missed { (&[][..], &entries[..]) } else { (&only[..], std::slice::from_ref(probe)) };
    // Bei winzigen Dateien passt die Pruefsumme auch mal zufaellig, bei einem Byte jedes 256. Mal.
    // Dann muss noch eine groessere aufgehen.
    let larger = entries.iter().filter(|e| e.encrypted && e.size >= 4).min_by_key(|e| e.cost);
    let second = larger.filter(|_| !missed && probe.size < 4).map(|e| (["-spd".into(), format!("-i!{}", e.path).into()], e));
    let mut checks = vec![(switches, checked)];
    checks.extend(second.as_ref().map(|(only, e)| (&only[..], std::slice::from_ref(*e))));
    'next: for p in passwords {
        for (switches, checked) in &checks {
            let done = run(binary, archive, format, "t", switches, Some(p), watch)?;
            if done.ok {
                continue;
            }
            let f = faults(&done.stderr, format, checked);
            if !f.password && !f.doubt {
                return Err(failure(&f, &done.stderr, Some(p)));
            }
            continue 'next;
        }
        return Ok(Some(p.clone()));
    }
    Err(PASSWORD.into())
}

/// Besteht das Archiv laut 7-Zip aus genau so vielen Teilen und sonst nichts? Der Name allein beweist
/// es nicht: Neben einer vollstaendigen x.zip kann eine fremde x.z01 liegen, die 7-Zip nie liest. Und
/// haengt etwas hinter dem Archiv, warnt 7-Zip nur hier, das Entpacken gilt trotzdem als gelungen.
pub fn is_whole(binary: &Path, archive: &Path, password: Option<&str>, count: usize, watch: Watch) -> Result<bool, String> {
    let format = format_of(archive, password)?;
    let done = run(binary, archive, format, "l", &["-slt".into()], password, watch)?;
    let text = String::from_utf8_lossy(&done.stdout);
    let head: Vec<&str> = text.lines().take_while(|l| !l.starts_with("----------")).collect();
    // Der Kommentar kommt nach allen Warnungen und kann selbst so aussehen
    let warned = head.iter().take_while(|l| !l.starts_with("Comment = ")).any(|l| l.starts_with("WARNING") || l.starts_with("Tail Size = "));
    let mut named = head.iter().filter_map(|l| l.strip_prefix("Volumes = ")).map(|n| n.trim().parse() == Ok(count)).peekable();
    let counted = count == 1 || named.peek().is_some();
    Ok(done.ok && !warned && counted && named.all(|same| same))
}

/// Hierhin entpackt Velo dieses Archiv.
pub fn target(archive: &Path) -> Option<PathBuf> {
    let mut name = archive.file_name()?.to_os_string();
    name.push(".entpackt");
    Some(archive.with_file_name(name))
}

/// Der Zielordner, solange es ihn noch nicht gibt.
pub fn vacant(archive: &Path) -> Result<PathBuf, String> {
    let target = target(archive).ok_or("Der Archivname fehlt.")?;
    if target.symlink_metadata().is_ok() {
        return Err(format!("Der Zielordner existiert bereits: {}", target.display()));
    }
    Ok(target)
}

#[derive(Debug, PartialEq)]
pub struct Extracted {
    pub folder: PathBuf,
    /// Dateien laut Archiv: Pfad im Ordner und Groesse
    pub content: Vec<(PathBuf, u64)>,
}

/// `room` erfaehrt vor dem ersten Schreiben die entpackte Groesse und kann ablehnen.
/// `staged` erfaehrt den Zwischenordner, bevor etwas darin liegt. Er wird am Ende immer geloescht,
/// ausser Velo endet vorher oder Windows sperrt eine Datei.
pub fn extract(
    binary: &Path,
    archive: &Path,
    password: Option<&str>,
    watch: Watch,
    room: &dyn Fn(u64) -> Result<(), String>,
    staged: &dyn Fn(&Path),
) -> Result<Extracted, String> {
    let format = format_of(archive, password)?;
    vacant(archive)?;
    let entries = contents(binary, archive, format, password, watch)?;
    room(entries.iter().fold(0, |sum, e| sum.saturating_add(e.size)))?;

    let parent = archive.parent().ok_or("Der Archivordner fehlt.")?;
    let staging = tempfile::Builder::new()
        .prefix(crate::leftovers::PREFIX)
        .tempdir_in(parent)
        .map_err(|e| e.to_string())?;
    staged(staging.path());
    let contents = staging.path().join("inhalt");
    fs::create_dir(&contents).map_err(|e| e.to_string())?;
    let mut output = OsString::from("-o");
    output.push(&contents);
    let done = run(
        binary,
        archive,
        format,
        "x",
        &["-y".into(), "-aou".into(), "-snz".into(), output],
        password,
        watch,
    )?;
    if !done.ok {
        return Err(failure(&faults(&done.stderr, format, &entries), &done.stderr, password));
    }
    validate_tree(&contents).map_err(|e| e.to_string())?;
    let target = vacant(archive)?;
    fs::rename(&contents, &target)
        .map_err(|e| format!("Zielordner konnte nicht angelegt werden: {e}"))?;
    Ok(Extracted { folder: target, content: entries.into_iter().map(|e| (e.path.into(), e.size)).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    static IDLE: AtomicBool = AtomicBool::new(false);

    fn tool() -> PathBuf {
        std::env::var_os("VELO_7ZIP").expect("VELO_7ZIP setzen").into()
    }

    fn unpack(archive: &Path, password: Option<&str>) -> Result<PathBuf, String> {
        extract(&tool(), archive, password, Watch { cancelled: &IDLE, progress: &|_| {} }, &|_| Ok(()), &|_| {}).map(|e| e.folder)
    }

    fn opened_by(archive: &Path, passwords: &[&str]) -> Result<Option<String>, String> {
        let passwords: Vec<String> = passwords.iter().map(|p| p.to_string()).collect();
        unlock(&tool(), archive, &passwords, Watch { cancelled: &IDLE, progress: &|_| panic!("kein Fortschritt") })
    }

    /// Packt die Dateien mit dem Passwort „Richtig“
    fn pack(dir: &Path, name: &str, switches: &[&str], files: &[(&str, &[u8])]) -> PathBuf {
        let mut c = Command::new(tool());
        c.current_dir(dir).args(["a", "-spd", "-pRichtig"]).args(switches).arg(name).stdout(Stdio::null());
        for (file, content) in files {
            fs::write(dir.join(file), content).unwrap();
            c.arg(format!("./{file}"));
        }
        assert!(c.status().unwrap().success());
        dir.join(name)
    }

    fn tested(archive: &Path, password: Option<&str>) -> Result<Tested, String> {
        test(&tool(), archive, password, Watch { cancelled: &IDLE, progress: &|_| {} })
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut all: Vec<_> = dir.read_dir().unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }

    /// Legt die Teile an und liefert den Pfad von Teil 1
    fn film(dir: &Path, parts: &[Vec<u8>]) -> PathBuf {
        for (i, p) in parts.iter().enumerate() {
            fs::write(dir.join(format!("Film.part{}.rar", i + 1)), p).unwrap();
        }
        dir.join("Film.part1.rar")
    }

    /// Eine Datei ohne Kompression, verteilt auf x.z01 und x.zip
    fn split_zip(dir: &Path, data: &[u8]) -> PathBuf {
        let crc = {
            let mut c = !0u32;
            for b in data {
                c ^= u32::from(*b);
                (0..8).for_each(|_| c = if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 });
            }
            !c
        };
        let le2 = |v: &[usize]| v.iter().flat_map(|n| (*n as u16).to_le_bytes()).collect::<Vec<u8>>();
        let le4 = |v: &[usize]| v.iter().flat_map(|n| (*n as u32).to_le_bytes()).collect::<Vec<u8>>();
        let name = b"a.txt";
        let common = [le2(&[20, 0, 0, 0, 0x21]), le4(&[crc as usize, data.len(), data.len()]), le2(&[name.len(), 0])].concat();
        let half = data.len() / 2;
        let first = [b"PK\x07\x08PK\x03\x04", &common[..], name, &data[..half]].concat();
        // Verweist auf Teil 0, Stelle 4
        let list = [b"PK\x01\x02\x14\x00", &common[..], &le2(&[0, 0, 0]), &le4(&[0, 4]), name].concat();
        let end = [b"PK\x05\x06", &le2(&[1, 1, 1, 1])[..], &le4(&[list.len(), data.len() - half]), &le2(&[0])].concat();
        fs::write(dir.join("x.z01"), first).unwrap();
        fs::write(dir.join("x.zip"), [&data[half..], &list, &end].concat()).unwrap();
        dir.join("x.zip")
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn entpackt_alte_zip_reihen() {
        let temp = tempfile::tempdir().unwrap();
        let zip = split_zip(temp.path(), b"erste Haelfte, zweite Haelfte");
        let out = unpack(&zip, None).unwrap();
        assert_eq!(fs::read(out.join("a.txt")).unwrap(), b"erste Haelfte, zweite Haelfte");
        fs::remove_dir_all(out).unwrap();
        fs::remove_file(temp.path().join("x.z01")).unwrap();
        assert!(unpack(&zip, None).is_err());
        assert_eq!(names(temp.path()), ["x.zip"]);
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn zaehlt_die_teile_die_wirklich_dazugehoeren() {
        let watch = Watch { cancelled: &IDLE, progress: &|_| {} };
        let count = |archive: &Path, n| is_whole(&tool(), archive, Some("Richtig"), n, watch).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let zip = split_zip(temp.path(), b"erste Haelfte, zweite Haelfte");
        assert!(count(&zip, 2) && !count(&zip, 3));
        let rar = film(temp.path(), &crate::rar5::sample::film());
        let n = crate::rar5::sample::film().len();
        assert!(count(&rar, n) && !count(&rar, n + 1));
        // Allein nennt 7-Zip keine Anzahl
        let alone = pack(temp.path(), "y.7z", &["-mhe=on"], &[("b.txt", b"b")]);
        assert!(count(&alone, 1) && !count(&alone, 2));
    }

    #[test]
    fn archivtyp_muss_zur_datei_passen() {
        assert_eq!(
            archive_type(Path::new("probe.ZIP"), b"PK\x03\x04"),
            Some("zip")
        );
        assert_eq!(
            archive_type(Path::new("probe.7z"), b"7z\xbc\xaf\x27\x1c"),
            Some("7z")
        );
        assert_eq!(
            archive_type(Path::new("probe.rar"), b"Rar!\x1a\x07\x01\x00"),
            Some("Rar5")
        );
        assert_eq!(
            archive_type(Path::new("probe.zip"), b"Rar!\x1a\x07\x00"),
            None
        );
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn entpackt_drei_formate_mit_passwort_und_belaesst_das_original() {
        let temp = tempfile::tempdir().unwrap();
        let data: &[(&str, &[u8])] = &[
            (
                "beispiel.zip",
                include_bytes!("../tests/fixtures/beispiel.zip"),
            ),
            (
                "beispiel.7z",
                include_bytes!("../tests/fixtures/beispiel.7z"),
            ),
            (
                "beispiel.rar",
                include_bytes!("../tests/fixtures/beispiel.rar"),
            ),
        ];
        for (name, bytes) in data {
            let input = temp.path().join(name);
            fs::write(&input, bytes).unwrap();
            let output = temp.path().join(format!("{name}.entpackt"));
            assert!(unpack(&input, Some("falsch")).is_err());
            assert!(!output.exists());
            let extracted = unpack(&input, Some("Testkennwort")).unwrap();
            assert_eq!(extracted, output);
            assert_eq!(
                fs::read(extracted.join("beispiel.txt")).unwrap(),
                b"Velo Archivtest"
            );
            assert_eq!(&fs::read(&input).unwrap(), bytes);
            assert!(unpack(&input, Some("Testkennwort")).is_err());
        }
    }

    /// Sonst liefe ein Programm aus einem geladenen Archiv ohne Warnung von Windows.
    #[cfg(windows)]
    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn entpacktes_erbt_die_markierung_aus_dem_internet() {
        let mark = "[ZoneTransfer]\r\nZoneId=3\r\n";
        for (name, bytes) in [
            ("b.zip", &include_bytes!("../tests/fixtures/beispiel.zip")[..]),
            ("b.7z", include_bytes!("../tests/fixtures/beispiel.7z")),
            ("b.rar", include_bytes!("../tests/fixtures/beispiel.rar")),
        ] {
            for marked in [true, false] {
                let dir = tempfile::tempdir().unwrap();
                let input = dir.path().join(name);
                fs::write(&input, bytes).unwrap();
                if marked {
                    fs::write(dir.path().join(format!("{name}:Zone.Identifier")), mark).unwrap();
                }
                assert!(tested(&input, Some("Testkennwort")).unwrap().clean());
                let out = unpack(&input, Some("Testkennwort")).unwrap();
                assert_eq!(fs::read(out.join("beispiel.txt")).unwrap(), b"Velo Archivtest");
                let zone = fs::read_to_string(out.join("beispiel.txt:Zone.Identifier")).ok();
                assert_eq!(zone.as_deref(), marked.then_some(mark), "{name}");
            }
        }
    }

    #[test]
    fn archivliste_lehnt_unsichere_pfade_und_links_ab() {
        assert!(validate_listing("Path = Ordner\\Datei.txt\nAttributes = A\n").is_ok());
        // Harmlos im Archiv: Solche Namen gibt es in arabischen und hebraeischen Archiven
        assert!(validate_listing("Path = Ordner\u{200f}\\Datei\u{202e}\u{200b}.txt\n").is_ok());
        assert!(validate_listing("Path = ..\\fremd.txt\n").is_err());
        assert!(validate_listing("Path = Datei.txt:Zone.Identifier\n").is_err());
        assert!(validate_listing("Path = Ordner\nSymbolic Link = Ziel\n").is_err());
        assert!(validate_listing("Path = Ordner\nHard Link = Ziel\n").is_err());
    }

    #[test]
    fn fortschritt_steht_am_zeilenanfang() {
        for (line, p) in [("  0%", Some(0)), (" 42% 3 T Film 50%.bin", Some(42)), ("100%", Some(100))] {
            assert_eq!(percent(line.as_bytes()), p);
        }
        for line in ["", "  0M Scan", "4", "Film 50%", "300%", "101%"] {
            assert_eq!(percent(line.as_bytes()), None, "{line}");
        }
    }

    #[test]
    fn liest_dateien_und_ihre_teile_aus_der_liste() {
        let text = "Path = a\nFolder = +\n\nPath = a\\x = y.bin\nFolder = -\nEncrypted = +\nVolume Index = 2\n\nPath = leer\nFolder = +\n";
        assert_eq!(entries(text), [Entry { path: "a\\x = y.bin".into(), encrypted: true, volume: 2, ..Default::default() }]);
        let weak = |method| entries(&format!("Path = a\nEncrypted = +\nMethod = {method}\n"))[0].weak;
        assert!(weak("ZipCrypto Deflate") && !weak("AES-256 Store"));
    }

    /// So listet 7-Zip ein 7z auf: ohne „Folder“, vor dem D koennen noch andere Attribute stehen.
    #[test]
    fn erkennt_ordner_auch_ohne_eigenes_feld() {
        let of = |attributes| entries(&format!("Path = a\nSize = 0\nAttributes = {attributes}\n")).len();
        for folder in ["D", "RD", "HD", "D drwxr-xr-x"] {
            assert_eq!(of(folder), 0, "{folder}");
        }
        for file in ["", "A", "RHSA", "A -rw-r--r--", " 0D800000"] {
            assert_eq!(of(file), 1, "{file}");
        }
        // Sagt 7-Zip es ausdruecklich, gilt das
        assert_eq!(entries("Path = a\nFolder = -\nAttributes = D\n\nPath = b\nFolder = +\nAttributes = A\n").len(), 1);
    }

    #[test]
    fn liest_groesse_und_aufwand_aus_der_liste() {
        let costs = |text: &str| entries(text).into_iter().map(|e| (e.path, e.size, e.cost)).collect::<Vec<_>>();
        let of = |path: &str, size, cost| (path.to_string(), size, cost);
        // 7z: Um an eine Datei zu kommen, muss alles davor aus demselben Block entpackt werden
        let text = "Path = leer\nSize = 0\nBlock = \n\nPath = a\nSize = 100\nBlock = 0\n\nPath = b\nSize = 20\nBlock = 0\n\n\
                    Path = c\nSize = 50\nBlock = 1\n\nPath = d\nSize = 7\nBlock = 0\n";
        assert_eq!(costs(text), [of("leer", 0, 0), of("a", 100, 100), of("b", 20, 120), of("c", 50, 50), of("d", 7, 127)]);
        // RAR: „Solid“ heisst, dass alles davor gebraucht wird. Ordner zaehlen nicht.
        let text = "Path = a\nFolder = -\nSize = 100\nSolid = -\n\nPath = o\nFolder = +\nSize = 9\nSolid = -\n\n\
                    Path = b\nFolder = -\nSize = 50\nSolid = +\n\nPath = c\nFolder = -\nSize = 5\nSolid = -\n";
        assert_eq!(costs(text), [of("a", 100, 100), of("b", 50, 150), of("c", 5, 5)]);
        // ZIP: jede Datei fuer sich
        assert_eq!(costs("Path = a\nSize = 9\n\nPath = b\nSize = 3\n"), [of("a", 9, 9), of("b", 3, 3)]);
        assert_eq!(costs("Path = a\nSize = \n\nPath = b\nSize = viel\n"), [of("a", 0, 0), of("b", 0, 0)]);
        let max = u64::MAX;
        for how in ["Block = 0", "Solid = +"] {
            let text = format!("Path = a\nSize = {max}\n{how}\n\nPath = b\nSize = {max}\n{how}\n");
            assert_eq!(costs(&text), [of("a", max, max), of("b", max, max)], "{how}");
        }
    }

    #[test]
    fn ziel_liegt_neben_dem_archiv() {
        assert_eq!(target(Path::new("C:/dl/a.part1.rar")), Some(PathBuf::from("C:/dl/a.part1.rar.entpackt")));
        assert_eq!(target(Path::new("/")), None);
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn findet_das_passende_passwort() {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("b.zip", &include_bytes!("../tests/fixtures/beispiel.zip")[..]),
            ("b.7z", include_bytes!("../tests/fixtures/beispiel.7z")),
            ("b.rar", include_bytes!("../tests/fixtures/beispiel.rar")),
            ("alt.zip", include_bytes!("../tests/fixtures/zipcrypto.zip")),
        ] {
            let input = dir.path().join(name);
            fs::write(&input, bytes).unwrap();
            let long = "x".repeat(5000);
            let some = ["", "a\nb", "a\0", &long, "falsch", "falsch127", "Testkennwort", "danach"];
            assert_eq!(opened_by(&input, &some).unwrap().as_deref(), Some("Testkennwort"), "{name}");
            for wrong in [&["falsch", "falsch127"][..], &["a\nb"], &[]] {
                assert_eq!(opened_by(&input, wrong).unwrap_err(), PASSWORD, "{name}");
            }
        }
        assert_eq!(names(dir.path()).len(), 4, "nichts angelegt");
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn falsches_passwort_ist_auch_bei_mehreren_dateien_kein_schaden() {
        let files: &[(&str, &[u8])] =
            &[("a.txt", &[1; 3000]), ("b.txt", &[2; 90]), ("c[1].txt", &[3; 40]), ("@d.txt", &[4; 70]), ("leer.txt", b"")];
        for (name, switches) in [
            ("block.7z", &["-ms=on"][..]),
            ("einzeln.7z", &["-ms=off"]),
            ("namen.7z", &["-mhe=on"]),
            ("neu.zip", &["-mem=AES256"]),
            ("alt.zip", &["-mem=ZipCrypto"]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let input = pack(dir.path(), name, switches, files);
            assert_eq!(opened_by(&input, &["falsch", "Richtig"]).unwrap().as_deref(), Some("Richtig"), "{name}");
            assert_eq!(opened_by(&input, &["falsch", "auch falsch"]).unwrap_err(), PASSWORD, "{name}");
        }
        // Namen mit besonderer Bedeutung fuer 7-Zip, jeweils als einzige geschuetzte Datei
        for file in ["c[1].txt", "@d.txt", "-x.txt", "!e.txt", "ä €.txt"] {
            let dir = tempfile::tempdir().unwrap();
            let input = pack(dir.path(), "n.zip", &["-mem=AES256"], &[(file, b"abc")]);
            assert_eq!(opened_by(&input, &["falsch", "Richtig"]).unwrap().as_deref(), Some("Richtig"), "{file}");
        }
    }

    /// Ohne Kompression gepackt: eins.txt hat ein Byte, zwei.txt zwanzig. Bei „Zufall492“ stimmt die
    /// Pruefsumme von eins.txt trotz des falschen Passworts.
    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn winzige_datei_beweist_kein_passwort() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("winzig.7z");
        fs::write(&input, include_bytes!("../tests/fixtures/winzig.7z")).unwrap();
        let watch = Watch { cancelled: &IDLE, progress: &|_| {} };
        let only = ["-spd".into(), "-i!eins.txt".into()];
        assert!(run(&tool(), &input, "7z", "t", &only, Some("Zufall492"), watch).unwrap().ok, "die Falle gibt es");
        assert_eq!(opened_by(&input, &["Zufall492", "Richtig"]).unwrap().as_deref(), Some("Richtig"));
        assert_eq!(opened_by(&input, &["Zufall492"]).unwrap_err(), PASSWORD);
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn password_im_dateinamen_verdeckt_keinen_schaden() {
        let dir = tempfile::tempdir().unwrap();
        let input = pack(dir.path(), "passwords.7z", &[], &[("a.txt", &[1; 300])]);
        let data = fs::read(&input).unwrap();
        fs::write(&input, &data[..data.len() - 20]).unwrap();
        for e in [opened_by(&input, &["Richtig"]).unwrap_err(), unpack(&input, Some("Richtig")).unwrap_err()] {
            assert!(e != PASSWORD && e.starts_with("7-Zip: "), "{e}");
        }
        assert!(!tested(&input, Some("Richtig")).unwrap().clean());
    }

    /// Das Aufraeumen vergleicht damit, ob wirklich alles da ist.
    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn nennt_das_entpackte_so_wie_es_auf_der_platte_liegt() {
        for name in ["a.zip", "a.7z"] {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir(dir.path().join("tief")).unwrap();
            let input = pack(dir.path(), name, &[], &[("tief/ä €.txt", b"abc"), ("leer.txt", b""), ("c[1].txt", &[7; 900])]);
            let watch = Watch { cancelled: &IDLE, progress: &|_| {} };
            let done = extract(&tool(), &input, Some("Richtig"), watch, &|_| Ok(()), &|_| {}).unwrap();
            let mut sizes: Vec<u64> = done.content.iter().map(|(_, size)| *size).collect();
            sizes.sort();
            assert_eq!(sizes, [0, 3, 900]);
            for (path, size) in &done.content {
                assert_eq!(done.folder.join(path).metadata().unwrap().len(), *size, "{name}: {path:?}");
            }
        }
    }

    /// Einen Zeilenumbruch zeigt 7-Zip in der Liste als „_“. Dann trifft der Name nichts, und 7-Zip meldet Erfolg.
    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn ein_name_der_nichts_trifft_macht_kein_passwort_richtig() {
        let dir = tempfile::tempdir().unwrap();
        let input = pack(dir.path(), "n.zip", &["-mem=AES256"], &[("aXYZb.txt", b"abc")]);
        let mut bytes = fs::read(&input).unwrap();
        let at: Vec<usize> = (0..bytes.len() - 5).filter(|&i| &bytes[i..i + 5] == b"aXYZb").collect();
        assert_eq!(at.len(), 2, "vorn und im Verzeichnis");
        at.into_iter().for_each(|i| bytes[i + 2] = b'\n');
        fs::write(&input, bytes).unwrap();

        let watch = Watch { cancelled: &IDLE, progress: &|_| {} };
        let (_, listing) = list(&tool(), &input, "zip", None, watch).unwrap();
        let only = ["-spd".into(), format!("-i!{}", entries(&listing)[0].path).into()];
        assert!(run(&tool(), &input, "zip", "t", &only, Some("falsch"), watch).unwrap().ok, "die Falle gibt es");

        assert_eq!(opened_by(&input, &["falsch"]).unwrap_err(), PASSWORD);
        assert_eq!(opened_by(&input, &["falsch", "Richtig"]).unwrap().as_deref(), Some("Richtig"));

        // Ein Anfuehrungszeichen koennte 7-Zip fremde Schalter unterschieben
        let bytes: Vec<u8> = fs::read(&input).unwrap().iter().map(|b| if *b == b'\n' { b'"' } else { *b }).collect();
        fs::write(&input, bytes).unwrap();
        assert!(opened_by(&input, &["Richtig"]).unwrap_err().contains("unsicheren Pfad"));
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn ohne_schutz_kein_passwort_und_andere_fehler_kommen_durch() {
        let dir = tempfile::tempdir().unwrap();
        let first = film(dir.path(), &crate::rar5::sample::film());
        assert_eq!(opened_by(&first, &["falsch"]), Ok(None));
        fs::remove_file(dir.path().join("Film.part5.rar")).unwrap();
        let missing = "Ein Teil des Archivs fehlt: „Film.part5.rar“";
        assert_eq!(opened_by(&first, &["falsch"]).unwrap_err(), missing);
        assert_eq!(unpack(&first, None).unwrap_err(), missing);

        // Das Passwort stimmt, die Daten nicht
        let input = pack(dir.path(), "kaputt.zip", &["-mem=AES256", "-mx0"], &[("a.bin", &[7; 500])]);
        let mut bytes = fs::read(&input).unwrap();
        bytes[300] ^= 1;
        fs::write(&input, bytes).unwrap();
        assert_eq!(opened_by(&input, &["falsch", "Richtig"]).unwrap_err(), "Das Archiv ist beschädigt: „a.bin“");
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn passwortsuche_laesst_sich_abbrechen() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("b.zip");
        fs::write(&input, include_bytes!("../tests/fixtures/beispiel.zip")).unwrap();
        let cancelled = AtomicBool::new(true);
        let watch = Watch { cancelled: &cancelled, progress: &|_| {} };
        assert_eq!(unlock(&tool(), &input, &["Testkennwort".into()], watch).unwrap_err(), CANCELLED);
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn ohne_platz_wird_nichts_angelegt() {
        let dir = tempfile::tempdir().unwrap();
        let first = film(dir.path(), &crate::rar5::sample::film());
        let before = names(dir.path());
        let full = |bytes| if bytes == 8400 { Err("voll".to_string()) } else { panic!("{bytes}") };
        let staged = |_: &Path| panic!("kein Zwischenordner");
        let watch = Watch { cancelled: &IDLE, progress: &|_| {} };
        assert_eq!(extract(&tool(), &first, None, watch, &full, &staged).unwrap_err(), "voll");
        assert_eq!(names(dir.path()), before);
    }

    #[test]
    fn unterscheidet_falsches_passwort_und_schaden() {
        let locked = |n| (0..n).map(|i| Entry { path: i.to_string(), encrypted: true, ..Default::default() }).collect::<Vec<_>>();
        let crc = "ERROR: CRC Failed in encrypted file. Wrong password? : 0\n";
        assert!(faults("ERROR: Wrong password : 0", "Rar5", &locked(2)).password);
        assert!(faults("ERROR: C:\\a.7z\nCannot open encrypted archive. Wrong password?\n", "7z", &[]).password);
        assert!(faults(crc, "7z", &locked(1)).password, "keine Datei passt");
        for (format, n) in [("7z", 2), ("Rar5", 1), ("zip", 1)] {
            let f = faults(crc, format, &locked(n));
            assert!(!f.password && f.files == ["0"], "{format}");
        }
        // Alter Schutz von ZIP: erst wenn eine andere Datei aufgeht, ist es sicher ein Schaden
        let weak = |n| locked(n).into_iter().map(|e| Entry { weak: true, ..e }).collect::<Vec<_>>();
        let f = faults(crc, "zip", &weak(1));
        assert!(f.doubt && !f.password);
        assert_eq!(failure(&f, crc, Some("x")), DOUBT);
        assert_eq!(failure(&f, crc, None), PASSWORD, "ohne Eingabe ist die Ursache klar");
        let f = faults(crc, "zip", &weak(2));
        assert!(!f.doubt && !f.password && f.files == ["0"]);
        let f = faults(&format!("{crc}ERROR: Wrong password : 1\n"), "zip", &weak(2));
        assert!(f.password && !f.doubt && f.files.is_empty());
        let f = faults("ERRORS:\nMissing volume : Film.part3.rar\n\nERROR: Data Error : a.bin\nERROR: CRC Failed : a.bin\n", "Rar5", &[]);
        assert_eq!((f.missing, f.files, f.archive), (vec!["Film.part3.rar".to_string()], vec!["a.bin".to_string()], false));
        assert!(faults("ERRORS:\nHeaders Error\n", "zip", &[]).archive);
    }

    #[test]
    fn passwort_steht_in_keiner_meldung() {
        let text = failure(&Faults::default(), "ERROR: unbekannt Geheim-1 bei x", Some("Geheim-1"));
        assert_eq!(text, "7-Zip: ERROR: unbekannt *** bei x");
        assert_eq!(failure(&Faults::default(), " ", Some("")), "Das Archiv konnte nicht entpackt werden.");
    }

    #[test]
    fn das_protokoll_erfaehrt_keine_namen_aus_dem_archiv() {
        for stderr in [
            "ERROR: CRC Failed : Steuer geheim Muster/Auszug geheim Januar.heic",
            "Missing volume : Urlaub geheim auf Mallorca.part2.rar",
            "ERROR: Urlaub geheim auf Mallorca.heic",
        ] {
            let text = failure(&faults(stderr, "Rar5", &[]), stderr, None);
            assert!(text.contains("geheim"), "der Nutzer sieht den Namen: {text}");
            let log = crate::logbook::clean(&text);
            assert!(!["geheim", "Steuer", "Januar", "Urlaub", "Mallorca"].iter().any(|w| log.contains(w)), "{text} -> {log}");
        }
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn prueft_mehrteilige_archive_ohne_zu_entpacken() {
        let parts = crate::rar5::sample::film();
        let dir = tempfile::tempdir().unwrap();
        let first = film(dir.path(), &parts);
        assert_eq!(tested(&first, None).unwrap(), Tested { files: 2, ..Default::default() });
        assert_eq!(names(dir.path()).len(), 5, "nichts angelegt");

        // Schaden in Teil 4: betroffen ist die zweite Datei, sie beginnt in Teil 3
        let mut bad = parts[3].clone();
        bad[1000] ^= 1;
        fs::write(dir.path().join("Film.part4.rar"), bad).unwrap();
        let t = tested(&first, None).unwrap();
        assert_eq!((t.damaged, t.missing, t.ranges), (vec!["zwei.bin".to_string()], vec![], vec![(3, u32::MAX)]));
        assert_eq!(unpack(&first, None).unwrap_err(), "Das Archiv ist beschädigt: „zwei.bin“");

        fs::remove_file(dir.path().join("Film.part5.rar")).unwrap();
        assert_eq!(tested(&first, None).unwrap().missing, ["Film.part5.rar"]);
        assert_eq!(names(dir.path()).len(), 4, "auch nach Fehlern bleibt nichts liegen");
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn prueft_mit_passwort() {
        for (name, bytes) in [
            ("b.zip", &include_bytes!("../tests/fixtures/beispiel.zip")[..]),
            ("b.7z", include_bytes!("../tests/fixtures/beispiel.7z")),
            ("b.rar", include_bytes!("../tests/fixtures/beispiel.rar")),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let input = dir.path().join(name);
            fs::write(&input, bytes).unwrap();
            assert_eq!(tested(&input, Some("falsch")).unwrap_err(), PASSWORD, "{name}");
            assert_eq!(tested(&input, None).unwrap_err(), PASSWORD, "{name}");
            assert_eq!(tested(&input, Some("Testkennwort")).unwrap(), Tested { files: 1, ..Default::default() });
        }
    }

    /// Der alte Passwortschutz von ZIP prueft nur ein Byte, jedes 256. falsche Passwort kommt durch.
    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn altes_zip_nennt_zufaellig_passendes_falsches_passwort_nicht_schaden() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("alt.zip");
        fs::write(&input, include_bytes!("../tests/fixtures/zipcrypto.zip")).unwrap();
        assert_eq!(tested(&input, Some("falsch")).unwrap_err(), PASSWORD);
        let e = unpack(&input, Some("falsch127")).unwrap_err();
        assert_eq!(e, "Das Passwort ist falsch oder das Archiv ist beschädigt.");
        let t = tested(&input, Some("falsch127")).unwrap();
        assert!(t.doubt && t.damaged.is_empty() && !t.clean(), "{t:?}");
        assert_eq!(tested(&input, None).unwrap_err(), PASSWORD);
        assert_eq!(tested(&input, Some("Testkennwort")).unwrap(), Tested { files: 1, ..Default::default() });
    }

    /// Braucht zum Entpacken einige Sekunden, damit zum Abbrechen Zeit bleibt
    fn big(dir: &Path) -> PathBuf {
        let mut seed = 1u32;
        let noise = |_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8 & 63 // sonst speichert 7-Zip ohne Kompression, das ist zu schnell
        };
        fs::write(dir.join("gross.bin"), (0..40_000_000).map(noise).collect::<Vec<u8>>()).unwrap();
        let made = Command::new(tool()).current_dir(dir).args(["a", "-mx1", "-mm=LZMA", "gross.zip", "gross.bin"]).stdout(Stdio::null()).status();
        assert!(made.unwrap().success());
        fs::remove_file(dir.join("gross.bin")).unwrap();
        dir.join("gross.zip")
    }

    #[test]
    #[ignore = "benötigt VELO_7ZIP mit dem Pfad zu 7z.exe"]
    fn zeigt_fortschritt_und_raeumt_beim_abbrechen_nur_eigenes_weg() {
        let dir = tempfile::tempdir().unwrap();
        let input = big(dir.path());
        // Reste eines anderen Laufs und fremde Dateien bleiben
        fs::create_dir(dir.path().join(".velo-entpacken-fremd")).unwrap();
        fs::write(dir.path().join("fremd.txt"), "x").unwrap();
        let before = names(dir.path());

        let (cancelled, seen) = (AtomicBool::new(false), std::sync::Mutex::new(Vec::new()));
        let stop_early = |p| {
            seen.lock().unwrap().push(p);
            if p > 0 {
                cancelled.store(true, Ordering::Relaxed);
            }
        };
        let watch = Watch { cancelled: &cancelled, progress: &stop_early };
        let staging = std::sync::Mutex::new(Vec::new());
        let staged = |dir: &Path| {
            assert!(dir.is_dir() && dir.read_dir().unwrap().next().is_none(), "noch leer");
            staging.lock().unwrap().push(dir.to_path_buf());
        };
        assert_eq!(extract(&tool(), &input, None, watch, &|_| Ok(()), &staged).unwrap_err(), CANCELLED);
        let staging = staging.into_inner().unwrap();
        assert_eq!(staging.len(), 1, "der Zwischenordner ist bekannt");
        assert!(staging[0].starts_with(dir.path()) && !staging[0].exists());
        assert!(*seen.lock().unwrap().last().unwrap() < 100, "{seen:?}");
        assert_eq!(names(dir.path()), before);

        cancelled.store(false, Ordering::Relaxed);
        let all = std::sync::Mutex::new(Vec::new());
        let note = |p| all.lock().unwrap().push(p);
        extract(&tool(), &input, None, Watch { cancelled: &cancelled, progress: &note }, &|_| Ok(()), &|_| {}).unwrap();
        let all = all.into_inner().unwrap();
        assert!(all.len() > 2 && all.is_sorted(), "{all:?}");
        assert_eq!(names(dir.path()).len(), before.len() + 1);
    }
}
