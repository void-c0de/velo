//! Link-Intelligenz: Links aus beliebigem markiertem Text oder HTML finden, saeubern und
//! einordnen (Direktdatei, Video, Torrent, Filehoster, Webseite).
//!
//! Ablauf: extrahieren -> normalisieren (Weiterleitungen aufloesen, Tracking weg) ->
//! Duplikate entfernen -> einordnen. Keine Netzwerkzugriffe: das macht die Online-Pruefung.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use percent_encoding::percent_decode_str;
use regex::Regex;
use serde::Serialize;
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Datei per HTTP/FTP
    Direct,
    /// Video-/Audioseite oder Stream (yt-dlp)
    Video,
    /// .torrent-Datei
    Torrent,
    Magnet,
    /// Filehoster (Plugin noetig)
    Hoster,
    /// Webseite ohne erkennbare Datei; die Online-Pruefung entscheidet
    Page,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Link {
    pub url: String,
    pub kind: Kind,
    pub host: String,
    /// Dateiname aus der Adresse (oder `dn` bei Magnets), falls erkennbar.
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Package {
    pub name: String,
    /// Indizes in die Link-Liste.
    pub members: Vec<usize>,
}

/// Findet alle Links in Text oder HTML (wird automatisch erkannt).
pub fn grab(input: &str) -> Vec<Link> {
    if looks_like_html(input) { grab_html(input, None) } else { finish(extract_text(input)) }
}

/// Links aus markiertem HTML. `base` loest relative Adressen auf (Seitenadresse).
pub fn grab_html(html: &str, base: Option<&str>) -> Vec<Link> {
    let base = base.and_then(|b| Url::parse(b).ok());
    let mut raw = Vec::new();
    let mut text = String::new();
    let mut in_link = false;
    // Tags und Text in Dokumentreihenfolge durchgehen
    let mut last = 0;
    for m in TAG.find_iter(html) {
        text.push_str(&html[last..m.start()]);
        last = m.end();
        let tag = m.as_str();
        let name = tag_name(tag);
        if name == "wbr" {
            continue; // nur eine erlaubte Umbruchstelle, die Adresse geht weiter
        }
        text_links(&std::mem::take(&mut text), in_link, &mut raw);
        if tag.starts_with("<!--") {
            continue;
        }
        let before = raw.len();
        for c in ATTR.captures_iter(tag) {
            let attr = c[1].to_ascii_lowercase();
            let val = decode_entities(c.get(2).or(c.get(3)).or(c.get(4)).map_or("", |v| v.as_str()));
            let parts = if attr.ends_with("srcset") { srcset(&val) } else { vec![val] };
            for p in parts {
                let p = p.trim();
                if p.is_empty() || p.starts_with('#') {
                    continue;
                }
                // Hier steht oft etwas anderes als eine Adresse ("width=device-width", "true")
                let relative_ok = match attr.as_str() {
                    "content" => false,
                    "data-file" | "data-download" => p.starts_with('/') || is_file_name(p.split(['?', '#']).next().unwrap_or("")),
                    _ => true,
                };
                let abs = match Url::parse(p) {
                    Ok(u) => Some(u),
                    Err(url::ParseError::RelativeUrlWithoutBase) if relative_ok => base.as_ref().and_then(|b| b.join(p).ok()),
                    Err(_) => None,
                };
                if let Some(u) = abs {
                    raw.push(u.to_string());
                }
            }
        }
        match name.as_str() {
            "a" => in_link = raw.len() > before,
            "/a" => in_link = false,
            _ => {}
        }
    }
    text.push_str(&html[last..]);
    text_links(&text, in_link, &mut raw);
    finish(raw)
}

/// Links im Text zwischen zwei Tags. Gekuerzter Linktext ("https://host/Fi...rar") zaehlt nicht,
/// die ganze Adresse steht schon im Link selbst.
fn text_links(text: &str, in_link: bool, raw: &mut Vec<String>) {
    let text = decode_entities(text);
    if !(in_link && (text.contains('…') || text.contains("..."))) {
        raw.extend(extract_text(&text));
    }
}

/// Name eines Tags, klein geschrieben; schliessende mit "/" davor.
fn tag_name(tag: &str) -> String {
    let t = &tag[1..];
    let end = t.char_indices().find(|&(i, c)| c.is_whitespace() || c == '>' || (c == '/' && i > 0)).map_or(t.len(), |(i, _)| i);
    t[..end].to_ascii_lowercase()
}

/// Adressen aus `srcset`. Getrennt wird an Komma mit Leerraum, denn in der Adresse duerfen
/// selbst Kommas stehen.
fn srcset(val: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = val.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
    while !rest.is_empty() {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let url = &rest[..end];
        out.push(url.trim_end_matches(',').to_string());
        rest = &rest[end..];
        if !url.ends_with(',') {
            rest = rest.find(',').map_or("", |i| &rest[i..]); // Groessenangabe ueberspringen
        }
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
    }
    out
}

/// Saeubert eine Adresse. `None` fuer alles, was kein ladbarer Link ist.
pub fn normalize(input: &str) -> Option<String> {
    let mut u = Url::parse(input.trim()).ok()?;
    // Weiterleitungs-Huellen aufloesen (auch verschachtelt)
    for _ in 0..4 {
        match unwrap_redirect(&u) {
            Some(inner) => u = inner,
            None => break,
        }
    }
    if u.scheme() == "magnet" {
        return Some(u.to_string());
    }
    if !matches!(u.scheme(), "http" | "https" | "ftp") || u.host_str().is_none_or(str::is_empty) {
        return None;
    }
    // Tracking-Parameter entfernen
    // Roh filtern statt neu kodieren: signierte Links (S3, CDN-Token) bleiben Byte fuer Byte gleich
    if let Some(q) = u.query() {
        let parts: Vec<&str> = q.split('&').filter(|p| !p.is_empty()).collect();
        let kept: Vec<&str> = parts
            .iter()
            .copied()
            .filter(|p| !is_tracking(&percent_decode_str(p.split('=').next().unwrap_or("")).decode_utf8_lossy()))
            .collect();
        if kept.len() != parts.len() || parts.is_empty() {
            let q = kept.join("&");
            u.set_query((!q.is_empty()).then_some(q.as_str()));
        }
    }
    let host = u.host_str().unwrap_or("").to_string();
    if !KEEP_FRAGMENT.iter().any(|h| host_is(&host, h)) {
        u.set_fragment(None);
    }
    Some(u.to_string())
}

/// Ordnet eine (normalisierte) Adresse ein.
pub fn classify(url: &str) -> Kind {
    let Ok(u) = Url::parse(url) else { return Kind::Page };
    if u.scheme() == "magnet" {
        return Kind::Magnet;
    }
    let host = u.host_str().unwrap_or("");
    let ext = extension(u.path());
    if ext.as_deref() == Some("torrent") {
        return Kind::Torrent;
    }
    if is_stream(u.path()) {
        return Kind::Video;
    }
    if HOSTERS.iter().any(|h| host_is(host, h)) {
        return Kind::Hoster;
    }
    if is_file_name(u.path()) {
        return Kind::Direct;
    }
    if VIDEO_SITES.iter().any(|h| host_is(host, h)) {
        return Kind::Video;
    }
    Kind::Page
}

/// Fasst Archiv-Teile (part1..N.rar, .7z.001, .r00 ...) zu Paketen zusammen.
/// Alles andere wird ein eigenes Paket. Reihenfolge wie das erste Vorkommen.
pub fn packages(links: &[Link]) -> Vec<Package> {
    let file = |l: &Link| l.name.clone().unwrap_or_else(|| l.url.clone());
    let key = |l: &Link, stem: &str| format!("{}\u{0}{}", l.host, stem.to_lowercase());
    // ".zip" gehoert nur dann zu einem Satz, wenn es dazu .z01, .z02 ... gibt
    let split_zips: HashSet<String> = links
        .iter()
        .filter_map(|l| ZIP_PART.captures(&file(l)).map(|c| key(l, &c[1])))
        .collect();
    let mut out: Vec<Package> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (i, l) in links.iter().enumerate() {
        let file = file(l);
        let stem = ARCHIVE_PART.captures(&file).map(|c| c[1].to_string()).or_else(|| {
            let (stem, ext) = file.rsplit_once('.')?;
            (ext.eq_ignore_ascii_case("zip") && split_zips.contains(&key(l, stem))).then(|| stem.to_string())
        });
        let Some(stem) = stem else {
            out.push(Package { name: file, members: vec![i] });
            continue;
        };
        match index.entry(key(l, &stem)) {
            std::collections::hash_map::Entry::Occupied(e) => out[*e.get()].members.push(i),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(out.len());
                out.push(Package { name: stem, members: vec![i] });
            }
        }
    }
    out
}

/// Nummer eines Archivteils: `Film.part061.rar` -> 61, `Film.r07` -> 7, `Film.7z.013` -> 13
pub fn part_number(name: &str) -> Option<u32> {
    let c = PART_NUMBER.captures_iter(name).last()?;
    c.iter().skip(1).flatten().next()?.as_str().parse().ok()
}

/// Gleicher Name bis auf die Zahlen, also zwei verschiedene Dateien einer Reihe.
/// Reine Nummern als Name sagen nichts aus.
pub fn other_number(a: &str, b: &str) -> bool {
    /// Name mit `#` statt Zahlen, dazu die Zahlen ohne fuehrende Nullen
    fn split(name: &str) -> (String, Vec<String>) {
        let (mut text, mut numbers, mut digits) = (String::new(), Vec::new(), false);
        for c in name.to_lowercase().chars() {
            if c.is_ascii_digit() {
                if !digits {
                    text.push('#');
                    numbers.push(String::new());
                }
                numbers.last_mut().unwrap().push(c);
            } else {
                text.push(c);
            }
            digits = c.is_ascii_digit();
        }
        (text, numbers.iter().map(|n| n.trim_start_matches('0').to_string()).collect())
    }
    // Bei Archivteilen zaehlt allein die Teilnummer, auch wenn der Hoster die Datei anders nennt
    if let (Some(a), Some(b)) = (part_number(a), part_number(b)) {
        return a != b;
    }
    let ((ta, na), (tb, nb)) = (split(a), split(b));
    let letters = ta.rsplit_once('.').map_or(ta.as_str(), |(stem, _)| stem).chars().filter(|c| c.is_alphabetic()).count();
    letters >= 4 && ta == tb && na != nb
}

// --- intern ---

fn finish(raw: Vec<String>) -> Vec<Link> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in raw {
        let Some(url) = normalize(&r) else { continue };
        if !seen.insert(url.clone()) {
            continue;
        }
        let kind = classify(&url);
        let (host, name) = describe(&url);
        let name = fragment_name(&r).or(name);
        out.push(Link { url, kind, host, name });
    }
    out
}

/// Dateiname hinter "#" ("https://host/ab12#Film.part01.rar"), wenn der Pfad selbst keinen hat.
fn fragment_name(raw: &str) -> Option<String> {
    let u = Url::parse(raw.trim()).ok()?;
    let name = percent_decode_str(u.fragment()?).decode_utf8_lossy().trim().to_string();
    (is_file_name(&name) && !is_file_name(u.path()) && !name.contains(['/', '\\', '='])).then_some(name)
}

fn describe(url: &str) -> (String, Option<String>) {
    let Ok(u) = Url::parse(url) else { return (String::new(), None) };
    if u.scheme() == "magnet" {
        let dn = u.query_pairs().find(|(k, _)| k == "dn").map(|(_, v)| v.into_owned());
        return ("magnet".into(), dn);
    }
    let host = u.host_str().unwrap_or("").to_string();
    (host, name_in_url(&u))
}

/// Letzter Pfadteil, oder die Datei, die eine Hoster-Adresse an anderer Stelle nennt.
fn name_in_url(u: &Url) -> Option<String> {
    let decode = |s: &str| percent_decode_str(s).decode_utf8_lossy().trim().to_string();
    let mut parts = u.path_segments()?.rev();
    let last = decode(parts.next()?);
    if is_file_name(&last) {
        return Some(last);
    }
    // ".../Film.part1.rar.html"
    if let Some((stem, ext)) = last.rsplit_once('.')
        && matches!(ext.to_ascii_lowercase().as_str(), "htm" | "html")
    {
        return Some(if is_file_name(stem) { stem.to_string() } else { last });
    }
    // ".../Setup.zip/file"
    if matches!(last.to_ascii_lowercase().as_str(), "" | "file" | "download" | "view" | "get" | "dl")
        && let Some(dir) = parts.next().map(decode)
        && is_file_name(&dir)
    {
        return Some(dir);
    }
    // "download.php?file=Film.rar"
    let query = u.query_pairs().find_map(|(_, v)| {
        let v = v.rsplit(['/', '\\']).next().unwrap_or("").trim();
        (is_file_name(v) && !v.starts_with('.')).then(|| v.to_string())
    });
    query.or_else(|| (!last.is_empty()).then_some(last))
}

/// Links aus Klartext, inkl. "www."-Adressen, nackten Domains mit Datei-Endung und
/// entschaerften Adressen (hxxp, [.]).
fn extract_text(text: &str) -> Vec<String> {
    let text = text.replace("[.]", ".").replace("(.)", ".").replace(is_invisible, "");
    let mut out = Vec::new();
    let mut pieces: Vec<&str> = Vec::new();
    let mut at = 0;
    while let Some(m) = URL_TEXT.find_at(&text, at) {
        let (before, end) = (&text[..m.start()], url_end(&text, m.start(), m.end()));
        at = end;
        // Mitten in der Adresse gekuerzt ("https://host/Fi…/a.rar"): nicht ladbar
        if text[end..].strip_prefix('…').is_some_and(|r| r.starts_with(|c: char| c.is_alphanumeric() || "/._-%".contains(c))) {
            continue;
        }
        // "sftp://host/a.zip", "name@host/a.zip"
        if (before.ends_with("://") || before.ends_with('@')) && !has_scheme(m.as_str()) {
            continue;
        }
        let mut rest = &text[m.start()..end];
        let mut from = 0;
        while let Some(g) = GLUED.find_at(rest, from) {
            let i = g.start();
            let separator = matches!(rest.as_bytes()[i], b',' | b';' | b'|');
            if !separator && i >= 2 && rest.as_bytes()[i - 2] == b'%' {
                from = i + 1; // "%3Dhttp://": gehoert zur Adresse
                continue;
            }
            pieces.push(&rest[..if separator { i } else { i + 1 }]);
            rest = &rest[i + 1..];
            from = 0;
        }
        // "_Adresse_" ist Markdown, sonst gehoert der Unterstrich zur Kennung
        while before.ends_with('_')
            && let Some(r) = trim_url(rest).strip_suffix('_')
        {
            rest = r;
        }
        pieces.push(rest);
    }
    for piece in pieces {
        let mut s = trim_url(piece).to_string();
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("hxxp") {
            s = format!("http{}", &s[4..]);
        } else if lower.starts_with("www.") {
            s = format!("https://{s}");
        } else if !has_scheme(&lower) {
            // nackte Domain: nur mit Datei-Endung, sonst zu viele Fehltreffer (z. B. "version 1.2.3")
            let path = s.split(['?', '#']).next().unwrap_or("");
            if !path.contains('/') || !is_file_name(path) {
                continue;
            }
            s = format!("https://{s}");
        }
        out.push(s);
    }
    out
}

fn has_scheme(s: &str) -> bool {
    s.contains("://") || s.get(..7).is_some_and(|m| m.eq_ignore_ascii_case("magnet:"))
}

/// Unsichtbare Zeichen, die beim Kopieren aus Chats und Webseiten in Adressen landen.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// Eckige Klammern und Apostrophe beenden eine Adresse, ausser der Name geht danach weiter
/// ("[Gruppe]Film[1080p].mkv", "Don't.mp3").
fn url_end(text: &str, start: usize, mut end: usize) -> usize {
    let quoted = text[..start].ends_with('\'');
    for _ in 0..20 {
        let rest = &text[end..];
        let skip = if rest.starts_with('\'') && !quoted {
            1
        } else if let Some(m) = BRACKETS.find(rest)
            && !m.as_str().split(['[', ']']).any(|t| BBCODE.contains(&t.to_ascii_lowercase().as_str()))
        {
            m.end()
        } else {
            return end;
        };
        let after = &rest[skip..];
        // Hinter einer fertigen Datei ist es eine Fussnote oder das naechste Wort
        if is_file_name(&text[start..end]) || !NAME_GOES_ON.is_match(after) || URL_START.is_match(after) {
            return end;
        }
        end += skip + URL_REST.find(after).map_or(0, |m| m.end());
    }
    end
}

/// Satzzeichen am Ende weg; schliessende Klammern nur, wenn sie nicht zur URL gehoeren.
fn trim_url(s: &str) -> &str {
    // Ueberzaehlige schliessende Klammern je Art
    let extra = |open: char, close: char| s.matches(close).count().saturating_sub(s.matches(open).count());
    let (mut round, mut square, mut curly) = (extra('(', ')'), extra('[', ']'), extra('{', '}'));
    let mut s = s;
    while let Some(c) = s.chars().last() {
        let left = match c {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '*' | '>' => {
                s = &s[..s.len() - 1];
                continue;
            }
            ')' => &mut round,
            ']' => &mut square,
            '}' => &mut curly,
            _ => return s,
        };
        if *left == 0 {
            return s;
        }
        *left -= 1;
        s = &s[..s.len() - 1];
    }
    s
}

fn unwrap_redirect(u: &Url) -> Option<Url> {
    let host = u.host_str()?;
    let path = u.path();
    let param: &[&str] = if is_google(host) && path == "/url" {
        &["url", "q"]
    } else if host_is(host, "facebook.com") && path == "/l.php" {
        &["u"]
    } else if host_is(host, "youtube.com") && path == "/redirect" {
        &["q"]
    } else if host.ends_with("safelinks.protection.outlook.com") {
        &["url"]
    } else if host_is(host, "steamcommunity.com") && path.starts_with("/linkfilter") {
        &["url", "u"]
    } else if host_is(host, "href.li") || host_is(host, "anonym.to") {
        // Adresse steht direkt nach dem "?"
        let q = u.query()?;
        // Nur dekodieren, wenn sie kodiert ist, sonst gehen Signaturen kaputt
        return Url::parse(q).ok().or_else(|| Url::parse(&percent_decode_str(q).decode_utf8_lossy()).ok());
    } else {
        return None;
    };
    let v = u.query_pairs().find(|(k, _)| param.contains(&k.as_ref()))?.1.into_owned();
    Url::parse(&v).ok()
}

/// google.com, www.google.de, google.co.uk ...
fn is_google(host: &str) -> bool {
    host.strip_prefix("www.").unwrap_or(host).strip_prefix("google.").is_some_and(|tld| {
        tld.split('.').count() <= 2 && tld.split('.').all(|l| (2..=3).contains(&l.len()))
    })
}

fn is_tracking(k: &str) -> bool {
    k.starts_with("utm_")
        || matches!(
            k,
            "fbclid" | "gclid" | "dclid" | "gbraid" | "wbraid" | "msclkid" | "igshid" | "mc_cid" | "mc_eid" | "yclid"
                | "_hsenc" | "_hsmi" | "ref_src"
        )
}

fn extension(path: &str) -> Option<String> {
    let last = path.rsplit('/').next()?;
    let last = percent_decode_str(last).decode_utf8_lossy();
    let (_, ext) = last.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    (!ext.is_empty() && ext.len() <= 12 && ext.chars().all(|c| c.is_ascii_alphanumeric())).then_some(ext)
}

/// Endung des letzten Pfadteils (klein geschrieben), z. B. `rar`.
pub fn file_extension(path: &str) -> Option<String> {
    extension(path)
}

/// Stream-Liste (HLS, DASH): verweist nur auf Stuecke, ist selbst kein Video.
pub fn is_stream(path: &str) -> bool {
    matches!(extension(path).as_deref(), Some("m3u8" | "mpd"))
}

/// Gehoert die Endung zu einer Datei, die man herunterlaedt?
pub fn is_file_extension(ext: &str) -> bool {
    // .r00, .r17, .z01: Teile eines Archivs
    let part = |p: char, max: usize| {
        ext.strip_prefix(p).is_some_and(|n| (2..=max).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
    };
    FILE_EXT.contains(&ext) || part('r', 3) || part('z', 2)
}

/// Sieht der letzte Pfadteil nach einer Datei aus? Zahlen gelten nur als Archivteil
/// (".001" oder hinter einer echten Endung wie ".7z.013"), nicht als Version ("v1.234").
pub fn is_file_name(path: &str) -> bool {
    let Some(ext) = extension(path) else { return false };
    if is_file_extension(&ext) {
        return true;
    }
    ext.len() == 3
        && ext.bytes().all(|b| b.is_ascii_digit())
        && (ext.starts_with("00")
            || path.rsplit_once('.').and_then(|(stem, _)| extension(stem)).is_some_and(|e| is_file_extension(&e)))
}

fn host_is(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

fn looks_like_html(s: &str) -> bool {
    HTML_HINT.is_match(s)
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    ENTITY
        .replace_all(s, |c: &regex::Captures| {
            let e = &c[1];
            let ch = match e {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" | "ensp" | "emsp" | "thinsp" => Some(' '),
                "shy" => Some('\u{ad}'),
                "hellip" => Some('…'),
                "laquo" => Some('«'),
                "raquo" => Some('»'),
                "bdquo" => Some('„'),
                "ldquo" => Some('“'),
                "rdquo" => Some('”'),
                _ if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
                _ if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
                // Umlaute und Akzente: À (0xC0) bis ÿ (0xFF)
                _ => LATIN1.iter().position(|n| *n == e).and_then(|i| char::from_u32(0xC0 + i as u32)),
            };
            ch.map_or_else(|| c[0].to_string(), |c| c.to_string())
        })
        .into_owned()
}

/// Zeichen, die eine URL im Text beenden: Leerraum, Steuerzeichen, Anfuehrungen,
/// typografische und CJK-Satzzeichen.
const STOP: &str = r#"\s<>"'`\x00-\x1f\[\]。，、；：！？（）「」『』【】“”‘’«»„‚…"#;

static URL_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    let s = STOP;
    let l = "a-z0-9ß-öø-ž"; // Domains mit Umlauten
    Regex::new(&format!(
        r#"(?xi)
        (?:https?|hxxps?|\bftp)://[^{s}]+
      | magnet:\?[^{s}]+
      | \bwww\.[{l}-]+(?:\.[{l}-]+)+[^{s}]*
      | \b[{l}](?:[{l}-]*[{l}])?(?:\.[{l}-]+)*\.[a-z]{{2,24}}/[^{s}]+
    "#
    ))
    .unwrap()
});

/// Neuer Link direkt nach `,` `;` `|` oder ganz ohne Trennzeichen.
static GLUED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[,;|](?:https?|ftp)://|[,;|]magnet:\?|[0-9a-z](?:https?|hxxps?)://").unwrap());

/// "[Gruppe]" oder "[720p][x264]" mitten im Namen
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^(?:\[[^{STOP}/=]{{1,80}}\])+")).unwrap());
static NAME_GOES_ON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[._%+-]*\w").unwrap());
static URL_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:https?|hxxps?|ftp)://").unwrap());
static URL_REST: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^[^{STOP}]+")).unwrap());

const BBCODE: &[&str] =
    &["b", "i", "u", "s", "br", "hr", "url", "img", "code", "quote", "size", "color", "center", "list", "spoiler", "hide", "*"];

/// Kommentare am Stueck; ">" in Anfuehrungszeichen beendet ein Tag nicht.
static TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<!--.*?-->|<[a-zA-Z!/](?:=\s*"[^"]*"|=\s*'[^']*'|[^>])*?>"#).unwrap()
});

static ATTR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b(href|src|srcset|data-src|data-srcset|data-href|data-url|data-file|data-download|poster|content)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>"']+))"#,
    )
    .unwrap()
});

static HTML_HINT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)<(a|img|video|source|audio|div|p|span|li|ul|table|body|html)\b[^>]*>"#).unwrap());

static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(#[xX][0-9a-fA-F]+|#\d+|[a-zA-Z]+);").unwrap());

static ARCHIVE_PART: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(.+?)(?:\.part\d+\.(?:rar|exe|zip|7z)|\.r\d{2,3}|\.rar|\.7z\.\d{3}|\.zip\.\d{3}|\.z\d{2}|\.\d{3})$").unwrap()
});

/// Auch mit Velos Zusatz fuer doppelte Namen: `Film.part61 (1).rar`
static PART_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.part(\d+)(?: \(\d+\))?\.|\.(?:[rz](\d{2,3})|(\d{3}))$").unwrap());

static ZIP_PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(.+)\.z\d{2}$").unwrap());

/// HTML-Namen der Zeichen 0xC0 bis 0xFF, der Reihe nach.
const LATIN1: &[&str] = &[
    "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute", "Ecirc", "Euml",
    "Igrave", "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute", "Ocirc", "Otilde", "Ouml", "times",
    "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute", "THORN", "szlig", "agrave", "aacute", "acirc", "atilde",
    "auml", "aring", "aelig", "ccedil", "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml",
    "eth", "ntilde", "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc",
    "uuml", "yacute", "thorn", "yuml",
];

/// Diese Hoster speichern den Schluessel im Fragment (#...).
const KEEP_FRAGMENT: &[&str] = &["mega.nz", "mega.io", "mega.co.nz"];

const HOSTERS: &[&str] = &[
    "mega.nz", "mega.io", "mega.co.nz", "mediafire.com", "drive.google.com", "drive.usercontent.google.com",
    "dropbox.com", "dropboxusercontent.com", "1drv.ms", "onedrive.live.com", "gofile.io", "pixeldrain.com",
    "1fichier.com", "rapidgator.net", "rg.to", "nitroflare.com", "turbobit.net", "katfile.com", "ddownload.com",
    "krakenfiles.com", "workupload.com", "sendspace.com", "wetransfer.com", "we.tl", "uptobox.com", "uploaded.net",
    "filefactory.com", "hexload.com", "send.cm", "buzzheavier.com", "qiwi.gg", "datanodes.to", "fikper.com",
];

const VIDEO_SITES: &[&str] = &[
    "youtube.com", "youtu.be", "youtube-nocookie.com", "vimeo.com", "twitch.tv", "tiktok.com", "instagram.com",
    "x.com", "twitter.com", "reddit.com", "v.redd.it", "dailymotion.com", "dai.ly", "soundcloud.com",
    "bilibili.com", "b23.tv", "fb.watch", "streamable.com", "rumble.com", "kick.com", "bandcamp.com",
    "mixcloud.com", "vk.com", "ok.ru", "odysee.com", "bitchute.com", "nicovideo.jp", "ted.com", "9gag.com",
    "imgur.com", "threads.net", "bsky.app", "arte.tv", "ardmediathek.de", "zdf.de", "3sat.de", "br.de",
];

const FILE_EXT: &[&str] = &[
    // Archive
    "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "lz", "lzma", "cab", "r00", "r01", "001", "002",
    // Programme/Abbilder
    "exe", "msi", "msix", "appx", "appxbundle", "msixbundle", "apk", "xapk", "aab", "dmg", "pkg", "deb", "rpm",
    "appimage", "iso", "img", "bin", "vhd", "vhdx", "jar", "run", "sh", "bat",
    // Video
    "mp4", "mkv", "avi", "mov", "wmv", "webm", "flv", "m4v", "mpg", "mpeg", "ts", "m2ts", "3gp", "ogv",
    // Audio
    "mp3", "flac", "wav", "aac", "m4a", "ogg", "opus", "wma", "aiff", "alac", "mka",
    // Dokumente
    "pdf", "epub", "mobi", "azw3", "cbz", "cbr", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods",
    "csv", "txt", "rtf", "json", "xml",
    // Bilder
    "jpg", "jpeg", "png", "gif", "webp", "avif", "bmp", "tif", "tiff", "svg", "heic", "psd", "raw", "dng",
    // Sonstiges
    "torrent", "srt", "ass", "vtt", "ttf", "otf", "woff2", "dll", "sys", "pak", "zipx", "nsp", "xci", "wad",
    "gguf", "safetensors", "ckpt", "pt", "onnx", "part",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn klammern_am_ende() {
        assert_eq!(trim_url("https://a.de/x)"), "https://a.de/x");
        assert_eq!(trim_url("https://a.de/x_(y)"), "https://a.de/x_(y)");
        assert_eq!(trim_url("https://a.de/x.zip)."), "https://a.de/x.zip");
    }
}
