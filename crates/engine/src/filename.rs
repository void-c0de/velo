//! Dateinamen aus `Content-Disposition` (RFC 6266 / RFC 5987) oder der URL,
//! bereinigt fuer Windows.

use percent_encoding::percent_decode_str;

/// Liest den Dateinamen aus einem `Content-Disposition`-Header.
/// `filename*` (prozentkodiert, mit Zeichensatz) hat Vorrang vor `filename`.
pub fn from_content_disposition(v: &str) -> Option<String> {
    let mut plain = None;
    let mut ext = None;
    for part in split_params(v) {
        let Some((k, val)) = part.split_once('=') else { continue };
        let k = k.trim().to_ascii_lowercase();
        let val = val.trim();
        if k == "filename*" {
            // charset'lang'wert
            let mut it = val.splitn(3, '\'');
            let charset = it.next().unwrap_or("").to_ascii_lowercase();
            let _lang = it.next();
            if let Some(enc) = it.next() {
                let bytes: Vec<u8> = percent_decode_str(enc.trim_matches('"')).collect();
                let s = if charset == "utf-8" || charset.is_empty() {
                    String::from_utf8_lossy(&bytes).into_owned()
                } else {
                    // ISO-8859-1: jedes Byte ist ein Codepoint
                    bytes.iter().map(|&b| b as char).collect()
                };
                ext = Some(s);
            }
        } else if k == "filename" {
            let s = unquote(val);
            // viele Server schicken UTF-8 prozentkodiert auch im einfachen Parameter
            plain = Some(percent_decode_str(&s).decode_utf8_lossy().into_owned());
        }
    }
    ext.or(plain).map(|s| sanitize(&s)).filter(|s| !s.is_empty())
}

/// Teilt an `;`, aber nicht innerhalb von Anfuehrungszeichen.
fn split_params(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut esc = false;
    for c in v.chars() {
        if esc {
            cur.push(c);
            esc = false;
            continue;
        }
        match c {
            '\\' if quoted => {
                cur.push(c);
                esc = true;
            }
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            ';' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let mut out = String::new();
        let mut esc = false;
        for c in s[1..s.len() - 1].chars() {
            if esc {
                out.push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else {
                out.push(c);
            }
        }
        out
    } else {
        s.to_string()
    }
}

/// Letztes Pfadsegment der URL, prozentdekodiert.
pub fn from_url(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let last = u.path_segments()?.rev().find(|s| !s.is_empty())?;
    let s = sanitize(&percent_decode_str(last).decode_utf8_lossy());
    (!s.is_empty()).then_some(s)
}

/// Kehrt die Leserichtung um oder ist unsichtbar: Damit sieht „Rechnung.exe“ aus wie ein PDF. Die
/// Verbinder U+200C und U+200D fehlen hier, Emojis und manche Sprachen brauchen sie.
fn is_disguise(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// Macht einen Namen fuer Windows gueltig und entfernt tarnende Zeichen.
pub fn sanitize(name: &str) -> String {
    windows_name(&name.replace(is_disguise, ""))
}

/// Macht einen Namen fuer Windows gueltig, tarnende Zeichen bleiben.
pub fn windows_name(name: &str) -> String {
    // nur der letzte Pfadteil (Schutz gegen "../../evil.exe")
    let name = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut s: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    while s.ends_with(['.', ' ']) {
        s.pop();
    }
    s = s.trim_start().to_string();
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
        "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        s.insert(0, '_');
    }
    // unter dem NTFS-Limit bleiben, Endung erhalten
    if s.chars().count() > 200 {
        let (stem, ext) = match s.rfind('.') {
            Some(i) if s.len() - i <= 12 => (s[..i].to_string(), s[i..].to_string()),
            _ => (s.clone(), String::new()),
        };
        let stem: String = stem.chars().take(200 - ext.chars().count()).collect();
        s = stem + &ext;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_disposition_varianten() {
        let cases = [
            ("attachment; filename=\"report.pdf\"", Some("report.pdf")),
            ("attachment; filename=report.pdf", Some("report.pdf")),
            ("attachment; filename*=UTF-8''%E2%82%AC%20rates.pdf", Some("€ rates.pdf")),
            ("attachment; filename=\"fallback.bin\"; filename*=UTF-8''echt%20%C3%BC.zip", Some("echt ü.zip")),
            ("attachment; filename*=utf-8''a.zip; filename=\"b.zip\"", Some("a.zip")),
            ("attachment; filename*=iso-8859-1'de'%FCber.txt", Some("über.txt")),
            ("attachment; filename=\"a;b.txt\"", Some("a;b.txt")),
            ("attachment; filename=\"Stra%C3%9Fe.mp4\"", Some("Straße.mp4")),
            ("attachment; filename=\"..\\\\..\\\\evil.exe\"", Some("evil.exe")),
            ("inline", None),
        ];
        for (input, want) in cases {
            assert_eq!(from_content_disposition(input).as_deref(), want, "Eingabe: {input}");
        }
    }

    #[test]
    fn name_aus_url() {
        assert_eq!(from_url("https://x.org/dl/Datei%20Eins.zip?token=1").as_deref(), Some("Datei Eins.zip"));
        assert_eq!(from_url("https://x.org/a/b/").as_deref(), Some("b"));
        assert_eq!(from_url("https://x.org/"), None);
    }

    /// „Rechnung\u{202e}fdp.exe“ sieht im Explorer aus wie „Rechnungexe.pdf“.
    #[test]
    fn tarnende_zeichen_verschwinden() {
        assert_eq!(sanitize("Rechnung\u{202e}fdp.exe"), "Rechnungfdp.exe");
        for c in "\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}\u{200e}\u{200f}\u{61c}\u{200b}\u{feff}".chars() {
            assert_eq!(sanitize(&format!("{c}a{c}.pdf{c}")), "a.pdf", "{:x}", c as u32);
            assert_eq!(sanitize(&format!("C{c}ON.txt")), "_CON.txt");
            assert_eq!(sanitize(&format!("a.exe.{c} {c}")), "a.exe");
            assert_eq!(sanitize(&c.to_string()), "");
        }
        assert_eq!(from_content_disposition("attachment; filename*=UTF-8''a%E2%80%AEgpj.exe").as_deref(), Some("agpj.exe"));
        assert_eq!(from_url("https://x.org/a%E2%80%AEgpj.exe").as_deref(), Some("agpj.exe"));
        // Emojis und manche Sprachen brauchen die Verbinder
        for name in ["👨\u{200d}👩\u{200d}👧.jpg", "می\u{200c}خواهم.txt", "שלום.pdf"] {
            assert_eq!(sanitize(name), name);
        }
    }

    #[test]
    fn windows_bereinigung() {
        assert_eq!(sanitize("a:b*c?.txt"), "a_b_c_.txt");
        assert_eq!(sanitize("CON.txt"), "_CON.txt");
        assert_eq!(sanitize("name. . "), "name");
        let s = sanitize(&format!("{}.mkv", "x".repeat(300)));
        assert!(s.ends_with(".mkv") && s.chars().count() == 200);
    }
}
