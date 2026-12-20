//! Liest aus einem RAR5-Teil, der wievielte er ist und ob seine Daten unversehrt sind.
//! So laesst sich der defekte unter vielen Teilen finden, 7-Zip nennt nur die Datei darin.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

const SIGNATURE: &[u8] = b"Rar!\x1a\x07\x01\x00";

struct Block {
    kind: u64,
    flags: u64,
    /// Rest des Kopfs ohne Extrabereich
    body: Vec<u8>,
    extra: Vec<u8>,
    /// Laenge der Daten dahinter
    data: u64,
}

/// Zahl mit 7 Bit je Byte
fn vint(b: &mut &[u8]) -> Option<u64> {
    let mut v = 0;
    for shift in (0..64).step_by(7) {
        let (&x, rest) = b.split_first()?;
        *b = rest;
        v |= u64::from(x & 0x7f) << shift;
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

fn u32_le(b: &mut &[u8]) -> Option<u32> {
    let (v, rest) = b.split_first_chunk()?;
    *b = rest;
    Some(u32::from_le_bytes(*v))
}

fn parse(head: &[u8]) -> Option<Block> {
    let mut b = head;
    let (kind, flags) = (vint(&mut b)?, vint(&mut b)?);
    let extra = if flags & 1 != 0 { vint(&mut b)? } else { 0 };
    let data = if flags & 2 != 0 { vint(&mut b)? } else { 0 };
    let (body, extra) = b.split_at_checked(b.len().checked_sub(extra as usize)?)?;
    Some(Block { kind, flags, body: body.into(), extra: extra.into(), data })
}

/// Naechster Kopf. `None`: unbrauchbar oder die Pruefsumme stimmt nicht.
fn next(r: &mut impl Read) -> io::Result<Option<Block>> {
    let mut crc = [0; 4];
    r.read_exact(&mut crc)?;
    // Ein Kopf ist hoechstens 2 MB gross, seine Laenge also hoechstens drei Byte lang
    let mut size = Vec::new();
    while size.len() < 3 && size.last().is_none_or(|b| b & 0x80 != 0) {
        let mut b = [0];
        r.read_exact(&mut b)?;
        size.push(b[0]);
    }
    let Some(len) = vint(&mut &size[..]) else { return Ok(None) };
    let mut head = vec![0; len as usize];
    r.read_exact(&mut head)?;
    let mut sum = crc32fast::Hasher::new();
    sum.update(&size);
    sum.update(&head);
    Ok(if sum.finalize().to_le_bytes() == crc { parse(&head) } else { None })
}

fn open(path: &Path) -> Option<BufReader<File>> {
    let mut r = BufReader::with_capacity(256 * 1024, File::open(path).ok()?);
    let mut start = [0; SIGNATURE.len()];
    r.read_exact(&mut start).ok()?;
    (start == SIGNATURE).then_some(r)
}

/// Der wievielte Teil das laut Inhalt ist, ab 1. `None`: kein lesbarer RAR5-Teil.
pub fn volume(path: &Path) -> Option<u32> {
    let head = next(&mut open(path)?).ok()??;
    let mut b = &head.body[..];
    let flags = vint(&mut b)?;
    if head.kind != 1 || flags & 1 == 0 {
        return None;
    }
    // Im ersten Teil steht keine Nummer
    let n = if flags & 2 != 0 { vint(&mut b)? } else { 0 };
    u32::try_from(n).ok()?.checked_add(1)
}

/// Pruefsumme der Daten in diesem Teil. Sie steht nur bei Dateien, die im naechsten weitergehen.
/// Bei verschluesselten haengt sie vom Passwort ab.
fn expected(b: &Block) -> Option<u32> {
    let mut body = &b.body[..];
    let file_flags = vint(&mut body)?;
    let _size = vint(&mut body)?;
    let _attributes = vint(&mut body)?;
    if file_flags & 2 != 0 {
        u32_le(&mut body)?;
    }
    let mut extra = &b.extra[..];
    while !extra.is_empty() {
        let len = vint(&mut extra)? as usize;
        let (mut record, rest) = extra.split_at_checked(len)?;
        if vint(&mut record)? == 1 {
            return None;
        }
        extra = rest;
    }
    if b.flags & 0x10 == 0 || file_flags & 4 == 0 { None } else { u32_le(&mut body) }
}

/// `Some(false)`: sicher beschaedigt oder abgeschnitten. `None`: laesst sich von aussen nicht sagen.
/// `read` bekommt die Laenge jedes gelesenen Stuecks und bricht mit `false` ab.
pub fn intact(path: &Path, mut read: impl FnMut(u64) -> bool) -> Option<bool> {
    let mut r = open(path)?;
    let mut sure = true;
    loop {
        let Ok(Some(b)) = next(&mut r) else { return Some(false) };
        match b.kind {
            5 => return sure.then_some(true),
            // Auch die Koepfe sind verschluesselt
            4 => return None,
            _ => {}
        }
        let wanted = if b.kind == 2 { expected(&b) } else { None };
        let Some(wanted) = wanted else {
            sure &= b.data == 0;
            r.seek_relative(i64::try_from(b.data).ok()?).ok()?;
            continue;
        };
        let (mut sum, mut left, mut buf) = (crc32fast::Hasher::new(), b.data, vec![0; 256 * 1024]);
        while left > 0 {
            let n = left.min(buf.len() as u64) as usize;
            if r.read_exact(&mut buf[..n]).is_err() {
                return Some(false);
            }
            sum.update(&buf[..n]);
            left -= n as u64;
            if !read(n as u64) {
                return None;
            }
        }
        if sum.finalize() != wanted {
            return Some(false);
        }
    }
}

/// Baut kleine RAR5-Archive in gleich grossen Teilen (ohne Kompression).
#[cfg(test)]
pub mod sample {
    /// Immer drei Byte, damit alle Koepfe gleich lang sind
    fn v3(n: usize) -> [u8; 3] {
        [(n & 0x7f) as u8 | 0x80, (n >> 7 & 0x7f) as u8 | 0x80, (n >> 14) as u8]
    }

    fn block(body: &[u8], data: &[u8]) -> Vec<u8> {
        let mut head = v3(body.len()).to_vec();
        head.extend(body);
        let mut out = crc32fast::hash(&head).to_le_bytes().to_vec();
        out.extend(head);
        out.extend(data);
        out
    }

    fn file(name: &str, data: &[u8], from: usize, len: usize) -> Vec<u8> {
        let (before, after) = (from > 0, from + len < data.len());
        let piece = &data[from..from + len];
        let mut b = vec![2, 2 | u8::from(before) << 3 | u8::from(after) << 4];
        b.extend(v3(len));
        b.push(4);
        b.extend(v3(data.len()));
        b.push(0x20);
        b.extend(crc32fast::hash(if after { piece } else { data }).to_le_bytes());
        b.extend([0, 0, name.len() as u8]);
        b.extend(name.as_bytes());
        block(&b, piece)
    }

    fn end(more: bool) -> Vec<u8> {
        block(&[5, 0, u8::from(more)], &[])
    }

    fn start(n: usize) -> Vec<u8> {
        let mut v = super::SIGNATURE.to_vec();
        let number: &[u8] = if n == 0 { &[1, 0, 1] } else { &[1, 0, 3, n as u8] };
        v.extend(block(number, &[]));
        v
    }

    /// Alle Teile ausser dem letzten sind genau `size` Byte gross.
    pub fn volumes(files: &[(&str, &[u8])], size: usize) -> Vec<Vec<u8>> {
        let (mut done, mut cur) = (Vec::new(), start(0));
        for (name, data) in files {
            let mut from = 0;
            loop {
                let room = size.checked_sub(cur.len() + file(name, data, from, 0).len() + end(true).len()).expect("Teil zu klein");
                let len = room.min(data.len() - from);
                cur.extend(file(name, data, from, len));
                from += len;
                if from == data.len() {
                    break;
                }
                cur.extend(end(true));
                assert_eq!(cur.len(), size);
                done.push(std::mem::take(&mut cur));
                cur = start(done.len());
            }
        }
        cur.extend(end(false));
        done.push(cur);
        done
    }

    /// Zwei Dateien in fuenf Teilen: `eins.bin` in 1 bis 3, `zwei.bin` in 3 bis 5
    pub fn film() -> Vec<Vec<u8>> {
        let data = |n: usize, f: usize| (0..n).map(|i| (i * f % 251) as u8).collect::<Vec<u8>>();
        volumes(&[("eins.bin", &data(4800, 7)), ("zwei.bin", &data(3600, 3))], 2000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(content: &[u8]) -> tempfile::TempPath {
        let f = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        std::fs::write(&f, content).unwrap();
        f
    }

    #[test]
    fn nennt_die_nummer_aus_dem_inhalt() {
        let film = sample::film();
        assert_eq!(film.len(), 5);
        for (i, part) in film.iter().enumerate() {
            assert_eq!(volume(&written(part)), Some(i as u32 + 1));
        }
        for other in [&b""[..], b"Rar!\x1a\x07\x00abcdefghijk", b"PK\x03\x04", &film[1][..14]] {
            assert_eq!(volume(&written(other)), None);
        }
    }

    #[test]
    fn findet_den_beschaedigten_teil() {
        let film = sample::film();
        let check = |content: &[u8]| intact(&written(content), |_| true);
        for (i, part) in film.iter().enumerate() {
            // In 3 und 5 endet eine Datei: Deren Summe gilt fuer alle Teile zusammen
            assert_eq!(check(part), if [2, 4].contains(&i) { None } else { Some(true) }, "Teil {}", i + 1);
        }
        let mut bad = film[1].clone();
        bad[1000] ^= 1;
        assert_eq!(check(&bad), Some(false), "Daten");
        assert_eq!(check(&film[1][..1500]), Some(false), "abgeschnitten");
        let mut bad = film[3].clone();
        bad[30] ^= 1;
        assert_eq!(check(&bad), Some(false), "Kopf");
        assert_eq!(check(b"kein Archiv"), None);
        assert_eq!(intact(&written(&film[1]), |_| false), None, "abgebrochen");
    }
}
