//! Erste Anfrage an den Server: Groesse, Range-Support, Version, Dateiname.

use reqwest::header::{self, HeaderMap};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::filename;
use crate::version::{Version, content_range};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeInfo {
    /// URL nach allen Redirects.
    pub final_url: String,
    pub size: Option<u64>,
    /// Server kann Teilbereiche liefern (Voraussetzung fuer Segmente und Resume).
    pub ranges: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub filename: String,
    pub content_type: Option<String>,
}

impl ProbeInfo {
    /// Wert fuer `If-Range`: nur starke ETags oder Last-Modified.
    pub fn validator(&self) -> Option<String> {
        match &self.etag {
            Some(e) if !e.starts_with("W/") => Some(e.clone()),
            _ => self.last_modified.clone(),
        }
    }

    /// Nennt der Server fuer die ganze Datei sicher dieselbe Fassung wie beim letzten Mal?
    /// `false` heisst nicht "andere Datei", das klaert [`Engine::same_file`](crate::Engine::same_file).
    pub fn same_file_as(&self, old: &ProbeInfo) -> bool {
        self.size == old.size && self.ranges && Version::from(self).agrees(&old.into()) == Some(true)
    }
}

pub(crate) fn is_page(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|t| {
        let t = t.to_ascii_lowercase();
        t.starts_with("text/html") || t.starts_with("application/xhtml")
    })
}

/// Fragt Byte 0 an. 206 => Range-Support und Gesamtgroesse aus `Content-Range`.
pub async fn probe(client: &reqwest::Client, url: &str, headers: &HeaderMap) -> Result<ProbeInfo> {
    url::Url::parse(url).map_err(|e| Error::BadUrl(format!("{url}: {e}")))?;
    let resp = client
        .get(url)
        .headers(headers.clone())
        .header(header::RANGE, "bytes=0-0")
        .send()
        .await?;
    let st = resp.status().as_u16();
    if st == 429 || st == 503 {
        return Err(Error::Throttled(st));
    }
    if !resp.status().is_success() {
        return Err(Error::Status(st));
    }
    let h = resp.headers();
    let get = |k: header::HeaderName| h.get(k).and_then(|v| v.to_str().ok()).map(str::to_string);

    let (size, ranges) = if st == 206 {
        let total = content_range(h).1;
        (total, total.is_some())
    } else {
        (resp.content_length(), false)
    };

    let final_url = resp.url().to_string();
    let name = h
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
        .and_then(filename::from_content_disposition)
        .or_else(|| filename::from_url(&final_url))
        .unwrap_or_else(|| "download".into());

    Ok(ProbeInfo {
        final_url,
        size,
        ranges,
        etag: get(header::ETAG),
        last_modified: get(header::LAST_MODIFIED),
        filename: name,
        content_type: get(header::CONTENT_TYPE),
    })
}
