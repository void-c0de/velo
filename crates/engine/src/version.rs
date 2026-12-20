//! Noch dieselbe Datei? Ein Download darf nie aus zwei Fassungen bestehen.
//!
//! Zuerst zaehlen die Kennungen des Servers (ETag, Datum). Manche nennen keine, und die Knoten
//! eines CDN nennen fuer dieselbe Datei oft verschiedene. Dann holt Velo ein kleines Stueck vom
//! schon Geladenen noch einmal und vergleicht den Inhalt.
//!
//! Stichproben koennen eine andere Fassung nur belegen, nie ausschliessen: In einem korrigierten
//! Abbild sind vielleicht nur ein paar Bloecke anders. Nennen alle Antworten einhellig eine neue
//! Kennung samt neuem Datum, ist die Datei darum neu, auch wenn die Stichproben passen.

use std::fs::File;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{self, HeaderMap};
use tokio_util::sync::CancellationToken;

use crate::download::{TRANSIENT_THROTTLES, backoff};
use crate::error::{Error, Result};
use crate::probe::ProbeInfo;

/// Groesse eines Vergleichsstuecks: passt in ein bis zwei Paketlaufzeiten.
const PIECE: u64 = 16 * 1024;
/// So viele Stuecke werden verglichen, wenn die Kennungen sich widersprechen.
const DOUBT: usize = 3;
/// Sind diese Stellen leer, sucht Velo auf der Platte an so vielen weiteren nach Inhalt.
const SEARCH: usize = 64;
/// So oft fragt Velo nach, ob noch ein anderer Knoten antwortet, bevor eine Fassung als neu gilt.
const ASKS: usize = 8;

/// Kennung der Fassung, wie sie der Server nennt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Version {
    etag: Option<String>,
    pub date: Option<String>,
}

impl From<&ProbeInfo> for Version {
    fn from(i: &ProbeInfo) -> Self {
        Self { etag: i.etag.clone(), date: i.last_modified.clone() }
    }
}

impl From<&HeaderMap> for Version {
    fn from(h: &HeaderMap) -> Self {
        let get = |k| h.get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
        Self { etag: get(header::ETAG), date: get(header::LAST_MODIFIED) }
    }
}

impl Version {
    /// Gleiche Fassung? `None`, wenn die Kennungen darueber nichts sagen. Schwache ETags (`W/`)
    /// versprechen keine gleichen Bytes und zaehlen nur, wenn sie sich widersprechen.
    pub fn agrees(&self, other: &Self) -> Option<bool> {
        let both = |a: &Option<String>, b: &Option<String>| a.clone().zip(b.clone());
        let etags = both(&self.etag, &other.etag);
        if let Some((a, b)) = &etags
            && !a.starts_with("W/")
            && !b.starts_with("W/")
        {
            return Some(a == b);
        }
        if let Some((a, b)) = both(&self.date, &other.date) {
            return Some(a == b);
        }
        etags.filter(|(a, b)| a.trim_start_matches("W/") != b.trim_start_matches("W/")).map(|_| false)
    }

    /// Sieht nach einer neuen Fassung aus: Auch das Datum ist neu, oder der Server nennt nie
    /// eines. Weicht nur der ETag ab, sind es meist zwei Knoten eines CDN. Nennt nur eine Seite
    /// ein Datum, sind es verschiedene Server, deren ETags sich nicht vergleichen lassen.
    fn replaced(&self, other: &Self) -> bool {
        self.agrees(other) == Some(false)
            && match (&self.date, &other.date) {
                (Some(a), Some(b)) => a != b,
                (a, b) => a.is_none() && b.is_none(),
            }
    }
}

/// `bytes 5-9/100` -> Anfang 5 und Gesamtgroesse 100. Fehlt eine Angabe oder steht dort `*`: `None`.
pub(crate) fn content_range(h: &HeaderMap) -> (Option<u64>, Option<u64>) {
    let Some(v) = h.get(header::CONTENT_RANGE).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("bytes ")) else {
        return (None, None);
    };
    let (range, total) = v.split_once('/').unwrap_or((v, ""));
    (range.split('-').next().and_then(|n| n.trim().parse().ok()), total.trim().parse().ok())
}

/// Was von `0..total` schon da ist. `missing` ist aufsteigend sortiert.
pub(crate) fn loaded(total: u64, missing: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    let mut pos = 0;
    for &(a, b) in missing.iter().filter(|(a, b)| a < b).chain([&(total, total)]) {
        if pos < a {
            out.push((pos, a));
        }
        pos = pos.max(b);
    }
    out
}

/// `n` Vergleichsstuecke, gleichmaessig verteilt: zuerst das Ende des Geladenen. Bei dreien
/// folgen die Stellen auf zwei und auf einem Drittel davon.
fn pieces(loaded: &[(u64, u64)], n: usize) -> Vec<(u64, u64)> {
    let sum: u64 = loaded.iter().map(|(a, b)| b - a).sum();
    let mut out: Vec<(u64, u64)> = Vec::new();
    let n = n as u64;
    for k in (1..=n).rev() {
        // Das Geladene hintereinander gedacht: Wo liegt die Stelle in der Datei?
        let mut left = sum / n * k + if k == n { sum % n } else { 0 };
        for &(a, b) in loaded {
            if left <= b - a {
                let end = (a + left).max(a + PIECE).min(b);
                let piece = (end.saturating_sub(PIECE).max(a), end);
                if left > 0 && !out.contains(&piece) {
                    out.push(piece);
                }
                break;
            }
            left -= b - a;
        }
    }
    out
}

/// Holt Stuecke vom Server und vergleicht sie mit der Datei auf der Platte.
pub(crate) struct Compare<'a> {
    pub client: &'a reqwest::Client,
    pub url: &'a str,
    pub headers: &'a HeaderMap,
    pub file: Arc<File>,
    pub total: u64,
    pub timeout: Duration,
    pub cancel: &'a CancellationToken,
}

/// Was der Vergleich ergeben hat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Content {
    /// Es ist noch nichts geladen, was sich vergleichen liesse
    Nothing,
    /// Passt, aber ueberall steht immer dasselbe Byte (Nullen). Das beweist nichts.
    Blank,
    Same,
    Other,
}

impl Compare<'_> {
    /// Gehoert eine Antwort mit der Kennung `new` zur geladenen Fassung, die bisher `known` hiess?
    /// `seen`: Kennungen, unter denen der Inhalt gepasst hat.
    pub async fn run(&self, loaded: &[(u64, u64)], known: &[Version], new: &Version, seen: &mut Vec<Version>) -> Result<Content> {
        let doubt = known.iter().all(|k| k.agrees(new) == Some(false));
        let mut spots = pieces(loaded, DOUBT);
        let first = spots.len();
        spots.extend(pieces(loaded, SEARCH));
        let mut telling = 0;
        for (n, &(from, to)) in spots.iter().enumerate() {
            let file = self.file.clone();
            let mine = tokio::task::spawn_blocking(move || read_at(&file, from, (to - from) as usize))
                .await
                .map_err(std::io::Error::other)??;
            let blank = mine.iter().all(|b| *b == mine[0]);
            if n >= first && (blank || spots[..first].contains(&(from, to))) {
                continue;
            }
            let (theirs, version) = self.piece(from, to, doubt).await?;
            if theirs != mine {
                return Ok(Content::Other);
            }
            seen.push(version);
            telling += usize::from(!blank);
            if telling >= if doubt { DOUBT } else { 1 } {
                break;
            }
        }
        if seen.is_empty() {
            return Ok(Content::Nothing);
        }
        if doubt && known.iter().all(|k| k.replaced(new)) && !self.wavers(new, seen).await? {
            return Ok(Content::Other);
        }
        Ok(if telling > 0 { Content::Same } else { Content::Blank })
    }

    /// Nennt der Server abwechselnd verschiedene Fassungen? Dann antworten mehrere Knoten, und
    /// ihre Kennungen sagen nichts ueber den Inhalt.
    async fn wavers(&self, new: &Version, seen: &[Version]) -> Result<bool> {
        if seen.iter().any(|v| v.replaced(new)) {
            return Ok(true);
        }
        for _ in 0..ASKS {
            if self.piece(0, 1, true).await?.1.replaced(new) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `apart`: ueber eine eigene Verbindung, damit auch ein anderer Knoten antworten kann.
    async fn piece(&self, from: u64, to: u64, apart: bool) -> Result<(Vec<u8>, Version)> {
        let mut fails = 0;
        loop {
            match self.fetch(from, to, apart).await {
                // Mancher Server zaehlt die eben beendete Abfrage noch kurz mit
                Err(e) if e.is_throttle() && fails < TRANSIENT_THROTTLES => {
                    fails += 1;
                    tokio::select! {
                        biased;
                        _ = self.cancel.cancelled() => return Err(Error::Cancelled),
                        _ = tokio::time::sleep(backoff(fails)) => {}
                    }
                }
                r => return r,
            }
        }
    }

    async fn fetch(&self, from: u64, to: u64, apart: bool) -> Result<(Vec<u8>, Version)> {
        let mut rq = self.client.get(self.url).headers(self.headers.clone()).header(header::RANGE, format!("bytes={from}-{}", to - 1));
        if apart {
            rq = rq.header(header::CONNECTION, "close");
        }
        let want = (to - from) as usize;
        let work = async {
            let resp = rq.send().await?;
            match resp.status().as_u16() {
                206 => {}
                200 => return Err(Error::RangeMismatch),
                s @ (429 | 503) => return Err(Error::Throttled(s)),
                s => return Err(Error::Status(s)),
            }
            let (start, total) = content_range(resp.headers());
            if total.is_some_and(|t| t != self.total) {
                return Err(Error::Changed);
            }
            let version = Version::from(resp.headers());
            let (mut got, mut body) = (Vec::with_capacity(want), resp.bytes_stream());
            while got.len() <= want
                && let Some(chunk) = body.next().await
            {
                got.extend_from_slice(&chunk?);
            }
            if start != Some(from) || got.len() < want {
                return Err(Error::RangeMismatch);
            }
            got.truncate(want);
            Ok((got, version))
        };
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(Error::Cancelled),
            r = tokio::time::timeout(self.timeout, work) => r.map_err(|_| Error::Timeout)?,
        }
    }
}

#[cfg(windows)]
fn read_at(f: &File, mut off: u64, len: usize) -> std::io::Result<Vec<u8>> {
    use std::os::windows::fs::FileExt;
    let mut buf = vec![0; len];
    let mut rest = &mut buf[..];
    while !rest.is_empty() {
        let n = f.seek_read(rest, off)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        rest = &mut rest[n..];
        off += n as u64;
    }
    Ok(buf)
}

#[cfg(unix)]
fn read_at(f: &File, off: u64, len: usize) -> std::io::Result<Vec<u8>> {
    use std::os::unix::fs::FileExt;
    let mut buf = vec![0; len];
    f.read_exact_at(&mut buf, off)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(etag: &str, date: &str) -> Version {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        Version { etag: some(etag), date: some(date) }
    }

    #[test]
    fn starker_etag_vor_datum_schwacher_nur_als_widerspruch() {
        for (a, b, erwartet) in [
            (v("\"1\"", "Mo"), v("\"1\"", "Di"), Some(true)),
            (v("\"1\"", "Mo"), v("\"2\"", "Mo"), Some(false)),
            (v("W/\"1\"", "Mo"), v("W/\"2\"", "Mo"), Some(true)),
            (v("W/\"1\"", ""), v("W/\"1\"", ""), None),
            (v("W/\"1\"", ""), v("\"2\"", ""), Some(false)),
            (v("", "Mo"), v("\"1\"", "Di"), Some(false)),
            (v("\"1\"", ""), v("", "Mo"), None),
            (v("", ""), v("", ""), None),
        ] {
            assert_eq!(a.agrees(&b), erwartet, "{a:?} / {b:?}");
            assert_eq!(b.agrees(&a), erwartet, "{b:?} / {a:?}");
        }
    }

    #[test]
    fn neue_fassung_heisst_auch_neues_datum() {
        for (a, b, erwartet) in [
            (v("\"1\"", "Mo"), v("\"2\"", "Di"), true),
            (v("W/\"1\"", "Mo"), v("W/\"2\"", "Di"), true),
            (v("", "Mo"), v("", "Di"), true),
            (v("\"1\"", ""), v("\"2\"", ""), true),
            // CDN: gleiches Datum, oder gar nicht vergleichbar
            (v("\"1\"", "Mo"), v("\"2\"", "Mo"), false),
            (v("\"1\"", "Mo"), v("\"2\"", ""), false),
            (v("\"1\"", "Mo"), v("\"1\"", "Di"), false),
            (v("", ""), v("", ""), false),
        ] {
            assert_eq!(a.replaced(&b), erwartet, "{a:?} / {b:?}");
            assert_eq!(b.replaced(&a), erwartet, "{b:?} / {a:?}");
        }
    }

    #[test]
    fn content_range_lesen() {
        let h = |v: &str| HeaderMap::from_iter([(header::CONTENT_RANGE, v.parse().unwrap())]);
        assert_eq!(content_range(&h("bytes 5-9/100")), (Some(5), Some(100)));
        assert_eq!(content_range(&h("bytes 5-9/*")), (Some(5), None));
        assert_eq!(content_range(&h("bytes */100")), (None, Some(100)));
        assert_eq!(content_range(&h("unsinn")), (None, None));
        assert_eq!(content_range(&HeaderMap::new()), (None, None));
    }

    #[test]
    fn verglichen_wird_am_ende_und_verteilt() {
        const P: u64 = PIECE;
        assert_eq!(loaded(100, &[(10, 20), (30, 100)]), [(0, 10), (20, 30)]);
        assert_eq!(loaded(100, &[]), [(0, 100)]);
        assert!(loaded(100, &[(0, 100)]).is_empty() && pieces(&[], 3).is_empty());
        assert_eq!(pieces(&[(0, 30 * P)], 3), [(29 * P, 30 * P), (19 * P, 20 * P), (9 * P, 10 * P)]);
        // drei gleich grosse Stuecke an verschiedenen Stellen
        let areas = [(0, 4 * P), (100 * P, 104 * P), (200 * P, 204 * P)];
        assert_eq!(pieces(&areas, 3), [(203 * P, 204 * P), (103 * P, 104 * P), (3 * P, 4 * P)]);
        // weniger als ein Stueck: alles
        assert_eq!(pieces(&[(50, 57)], 3), [(50, 57)]);
        assert_eq!(pieces(&[(50, 57)], 64), [(50, 57)]);
        assert_eq!(pieces(&[(0, 640 * P)], 64).len(), 64);
    }
}
