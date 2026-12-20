use velo_hosters::{Error, Hosters, supports};
use velo_testserver::{Page, spawn_pages};

fn client() -> velo_engine::reqwest::Client {
    velo_engine::reqwest::Client::new()
}

#[test]
fn erkennt_unterstuetzte_hoster() {
    for u in [
        "https://pixeldrain.com/u/abc123",
        "https://pixeldrain.com/l/list99",
        "https://www.mediafire.com/file/k3y/Setup.zip/file",
        "https://drive.google.com/file/d/1AbC_dEf/view?usp=sharing",
        "https://drive.google.com/open?id=1AbC",
        "https://drive.google.com/uc?id=1AbC&export=download",
        "https://www.dropbox.com/scl/fi/xyz/a.zip?rlkey=k&dl=0",
        "https://1drv.ms/u/s!AbCdEf",
    ] {
        assert!(supports(u), "{u}");
    }
    for u in ["https://example.com/a.zip", "https://gofile.io/d/abc", "https://drive.google.com/drive/folders/x"] {
        assert!(!supports(u), "{u}");
    }
}

#[tokio::test]
async fn dropbox_und_onedrive_ohne_netz() {
    let h = Hosters::new(client());
    let r = h.resolve("https://www.dropbox.com/scl/fi/xyz/a%20b.zip?rlkey=k&dl=0").await.unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].url, "https://www.dropbox.com/scl/fi/xyz/a%20b.zip?rlkey=k&dl=1");
    assert_eq!(r[0].filename.as_deref(), Some("a b.zip"));
    let r = h.resolve("https://www.dropbox.com/s/abc/x.iso").await.unwrap();
    assert_eq!(r[0].url, "https://www.dropbox.com/s/abc/x.iso?dl=1");

    let r = h.resolve("https://1drv.ms/u/s!AbCdEf").await.unwrap();
    // base64url von "https://1drv.ms/u/s!AbCdEf", ohne "="
    assert_eq!(r[0].url, "https://api.onedrive.com/v1.0/shares/u!aHR0cHM6Ly8xZHJ2Lm1zL3UvcyFBYkNkRWY/root/content");
}

#[tokio::test]
async fn pixeldrain_datei_liste_und_geloescht() {
    let srv = spawn_pages(vec![
        Page::json("/api/file/abc123/info", r#"{"id":"abc123","name":"Film 2024.mkv","size":1234567,"mime_type":"video/x-matroska"}"#),
        Page::json("/api/file/weg/info", r#"{"success":false,"value":"not_found","message":"The entity you requested could not be found"}"#).status(404),
        Page::json(
            "/api/list/L1",
            r#"{"success":true,"id":"L1","title":"Paket","files":[{"id":"f1","name":"a.part1.rar","size":10},{"id":"f2","name":"a.part2.rar","size":20}]}"#,
        ),
    ])
    .await;
    let h = Hosters::new(client()).with_override("https://pixeldrain.com", &srv.url(""));

    let r = h.resolve("https://pixeldrain.com/u/abc123").await.unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].url, srv.url("/api/file/abc123?download"));
    assert_eq!(r[0].filename.as_deref(), Some("Film 2024.mkv"));
    assert_eq!(r[0].size, Some(1234567));

    let r = h.resolve("https://pixeldrain.com/l/L1").await.unwrap();
    let names: Vec<_> = r.iter().map(|x| x.filename.clone().unwrap()).collect();
    assert_eq!(names, ["a.part1.rar", "a.part2.rar"]);
    assert_eq!(r[1].url, srv.url("/api/file/f2?download"));
    assert_eq!(r[0].package.as_deref(), Some("Paket"));

    assert!(matches!(h.resolve("https://pixeldrain.com/u/weg").await, Err(Error::Offline(_))));
}

const MF_PAGE: &str = r#"<html><head><title>Setup v2.zip - MediaFire</title></head><body>
<div class="dl-btn-label" title="Setup v2.zip">Setup v2.zip</div>
<div class="filename">Setup v2.zip</div>
<ul class="details"><li>File size: <span>12.5MB</span></li></ul>
<a class="input popsok" aria-label="Download file" href="https://download2390.mediafire.com/abc/k3y/Setup+v2.zip" id="downloadButton" rel="nofollow">Download (12.5MB)</a>
</body></html>"#;

// Neuere Seiten: echter Link nur Base64-kodiert im Attribut
const MF_PAGE_SCRAMBLED: &str = r#"<html><body><div class="filename">Neu.7z</div>
<a class="input popsok" aria-label="Download file" href="javascript:void(0)" data-scrambled-url="aHR0cHM6Ly9kb3dubG9hZDEubWVkaWFmaXJlLmNvbS94L05ldS43eg==" id="downloadButton">Download</a></body></html>"#;

const MF_GONE: &str = r#"<html><head><title>MediaFire</title></head><body><div class="errorView"><h3>File Removed for Violation</h3>
<p>The key you provided for file access was invalid. This is usually caused because the file is no longer stored on MediaFire.</p></div></body></html>"#;

#[tokio::test]
async fn mediafire_seiten() {
    let srv = spawn_pages(vec![
        Page::html("/file/k3y/Setup_v2.zip/file", MF_PAGE),
        Page::html("/file/neu/Neu.7z/file", MF_PAGE_SCRAMBLED),
        Page::html("/file/weg/x.zip/file", MF_GONE),
    ])
    .await;
    let h = Hosters::new(client()).with_override("https://www.mediafire.com", &srv.url(""));
    let r = h.resolve("https://www.mediafire.com/file/k3y/Setup_v2.zip/file").await.unwrap();
    assert_eq!(r[0].url, "https://download2390.mediafire.com/abc/k3y/Setup+v2.zip");
    assert_eq!(r[0].filename.as_deref(), Some("Setup v2.zip"));

    let r = h.resolve("https://www.mediafire.com/file/neu/Neu.7z/file").await.unwrap();
    assert_eq!(r[0].url, "https://download1.mediafire.com/x/Neu.7z");
    assert_eq!(r[0].filename.as_deref(), Some("Neu.7z"));

    assert!(matches!(h.resolve("https://www.mediafire.com/file/weg/x.zip/file").await, Err(Error::Offline(_))));
}

// Grosse Dateien: Google zeigt erst eine Virenscan-Warnung mit Formular
const GD_WARN: &str = r#"<!DOCTYPE html><html><head><title>Google Drive - Virus scan warning</title></head><body>
<div class="uc-main"><p class="uc-warning-subcaption">Google Drive can't scan this file for viruses.</p>
<p><span class="uc-name-size"><a href="/open?id=BIG">gross.iso</a> (4.2G)</span></p>
<form id="download-form" action="https://drive.usercontent.google.com/download" method="get">
<input type="submit" id="uc-download-link" class="goog-inline-block jfk-button jfk-button-action" value="Download anyway"/>
<input type="hidden" name="id" value="BIG"><input type="hidden" name="export" value="download">
<input type="hidden" name="confirm" value="t"><input type="hidden" name="uuid" value="u-123-456"></form></div></body></html>"#;

#[tokio::test]
async fn google_drive_klein_gross_und_weg() {
    let srv = spawn_pages(vec![
        // kleine Datei: kommt direkt
        Page { path: "/download?id=SMALL&export=download&confirm=t".into(), status: 200, content_type: "application/zip".into(), body: b"PK".to_vec(), headers: vec![], ..Page::html("", "") }
            .header("Content-Disposition", r#"attachment; filename="klein.zip""#),
        Page::html("/download?id=BIG&export=download&confirm=t", GD_WARN),
        Page::html("/download?id=WEG&export=download&confirm=t", "<html><title>Google Drive - 404</title></html>").status(404),
    ])
    .await;
    let h = Hosters::new(client()).with_override("https://drive.usercontent.google.com", &srv.url(""));

    let r = h.resolve("https://drive.google.com/file/d/SMALL/view?usp=sharing").await.unwrap();
    assert_eq!(r[0].url, srv.url("/download?id=SMALL&export=download&confirm=t"));
    assert_eq!(r[0].filename.as_deref(), Some("klein.zip"));

    let r = h.resolve("https://drive.google.com/open?id=BIG").await.unwrap();
    assert_eq!(r[0].url, "https://drive.usercontent.google.com/download?id=BIG&export=download&confirm=t&uuid=u-123-456");
    assert_eq!(r[0].filename.as_deref(), Some("gross.iso"));

    assert!(matches!(h.resolve("https://drive.google.com/uc?id=WEG").await, Err(Error::Offline(_))));
}

#[tokio::test]
async fn meldet_hoster_limits_mit_und_ohne_wartezeit() {
    let srv = spawn_pages(vec![
        Page::json("/api/file/limit/info", "{}").status(429).header("Retry-After", "90"),
        Page::html("/file/warten", "Bitte warten").status(503)
            .header("Date", "Wed, 21 Oct 2015 07:27:00 GMT")
            .header("Retry-After", "Wed, 21 Oct 2015 07:28:00 GMT"),
        Page::html("/download?id=limit&export=download&confirm=t", "Bitte warten").status(429),
    ]).await;
    let h = Hosters::new(client())
        .with_override("https://pixeldrain.com", &srv.url(""))
        .with_override("https://www.mediafire.com", &srv.url(""))
        .with_override("https://drive.usercontent.google.com", &srv.url(""));
    for (url, seconds) in [
        ("https://pixeldrain.com/u/limit", Some(90)),
        ("https://www.mediafire.com/file/warten", Some(60)),
        ("https://drive.google.com/open?id=limit", None),
    ] {
        let error = h.resolve(url).await.unwrap_err();
        assert!(matches!(error, Error::Limited { retry_after } if retry_after == seconds), "{error}");
    }
}

#[tokio::test]
async fn pixeldrain_konto_erfordert_eine_bestaetigte_anmeldung() {
    let srv = spawn_pages(vec![Page::json("/api/user", r#"{"username":"velo-test"}"#)]).await;
    let h = Hosters::new(client()).with_override("https://pixeldrain.com", &srv.url(""));
    let auth = velo_hosters::pixeldrain_token("velo-test-key").unwrap();
    assert!(auth.is_sensitive());
    assert!(h.verify_pixeldrain_key(auth.clone()).await.is_ok());

    srv.set(vec![Page::html("/api/user", "Keine Kontoantwort")]);
    assert!(h.verify_pixeldrain_key(auth.clone()).await.is_err());
    srv.set(vec![Page::json("/api/user", "{}").status(401)]);
    assert!(h.verify_pixeldrain_key(auth).await.is_err());
    assert!(velo_hosters::pixeldrain_token("ungültiger schlüssel").is_err());
}

#[tokio::test]
async fn captcha_skript_ohne_widget_blockiert_keinen_download() {
    let html = format!("<script>var markup = '<div class=g-recaptcha>';</script>{MF_PAGE}");
    let srv = spawn_pages(vec![Page::html("/file/k/test.zip", &html)]).await;
    let hosters = Hosters::new(client()).with_override("https://www.mediafire.com", &srv.url(""));
    assert_eq!(hosters.resolve("https://www.mediafire.com/file/k/test.zip").await.unwrap().len(), 1);
}

/// Antwortet der Hoster nie, darf die Pruefung nicht ewig dauern.
#[tokio::test]
async fn haengender_hoster_endet_mit_fehler() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tot = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        let mut offen = Vec::new();
        while let Ok((s, _)) = l.accept().await {
            offen.push(s);
        }
    });
    let h = Hosters::new(client())
        .with_timeout(std::time::Duration::from_millis(500))
        .with_override("https://pixeldrain.com", &tot)
        .with_override("https://www.mediafire.com", &tot)
        .with_override("https://drive.usercontent.google.com", &tot);
    for url in ["https://pixeldrain.com/u/a", "https://www.mediafire.com/file/a", "https://drive.google.com/open?id=ab"] {
        let r = tokio::time::timeout(std::time::Duration::from_secs(5), h.resolve(url)).await.expect("haengt");
        assert!(matches!(r, Err(Error::Network(_))), "{url}: {r:?}");
    }
}

/// Leitet der Hoster gleich auf die Datei um, darf sie nicht in den Speicher gelesen werden.
#[tokio::test]
async fn mediafire_liefert_die_datei_direkt() {
    let srv = spawn_pages(vec![Page::file("/file/k/a.zip/file", "a.zip", b"PK")]).await;
    let h = Hosters::new(client()).with_override("https://www.mediafire.com", &srv.url(""));
    let r = h.resolve("https://www.mediafire.com/file/k/a.zip/file").await.unwrap();
    assert_eq!((r[0].url.as_str(), r[0].filename.as_deref()), (srv.url("/file/k/a.zip/file").as_str(), Some("a.zip")));
}

#[tokio::test]
async fn serverfehler_ist_weder_datei_noch_geloescht() {
    let mut leer = Page::html("/download?id=kaputt&export=download&confirm=t", "").status(500);
    leer.content_type = "text/plain".into();
    let srv = spawn_pages(vec![leer, Page::html("/api/file/kaputt/info", "<h1>Bad Gateway</h1>").status(502), Page::html("/file/kaputt", "").status(503)]).await;
    let h = Hosters::new(client())
        .with_override("https://pixeldrain.com", &srv.url(""))
        .with_override("https://www.mediafire.com", &srv.url(""))
        .with_override("https://drive.usercontent.google.com", &srv.url(""));
    for url in ["https://drive.google.com/open?id=kaputt", "https://pixeldrain.com/u/kaputt", "https://www.mediafire.com/file/kaputt"] {
        let r = h.resolve(url).await;
        assert!(matches!(r, Err(Error::Network(_))), "{url}: {r:?}");
    }
}

#[tokio::test]
async fn pixeldrain_sperren_und_geloeschte_listen() {
    let srv = spawn_pages(vec![
        Page::json("/api/file/cap/info", r#"{"success":true,"name":"a.zip","size":1,"availability":"file_rate_limited_captcha_required"}"#),
        Page::json("/api/file/cap2/info", r#"{"success":false,"value":"virus_detected_captcha_required","message":"x"}"#).status(403),
        Page::json("/api/list/weg", r#"{"success":false,"value":"not_found"}"#),
    ])
    .await;
    let h = Hosters::new(client()).with_override("https://pixeldrain.com", &srv.url(""));
    for u in ["https://pixeldrain.com/u/cap", "https://pixeldrain.com/u/cap2"] {
        let r = h.resolve(u).await;
        assert!(matches!(r, Err(Error::Captcha)), "{u}: {r:?}");
    }
    let r = h.resolve("https://pixeldrain.com/l/weg").await;
    assert!(matches!(r, Err(Error::Offline(_))), "{r:?}");
}

#[tokio::test]
async fn google_drive_formular_kontingent_und_adressformen() {
    let srv = spawn_pages(vec![
        // Attribute in anderer Reihenfolge, Zieladresse mit altem Parameter
        Page::html("/download?id=F1&export=download&confirm=t", r#"<span class="uc-name-size"><a href="/open?id=F1">a &amp; b.iso</a> (4G)</span>
            <form method="get" action="/download?id=alt" id="download-form"><input name="id" value="F1" type="hidden">
            <input value="u-1" name="uuid" type="hidden"><input type="submit" value="Download anyway"></form>"#),
        Page::html("/download?id=voll&export=download&confirm=t", r#"<title>Google Drive - Quota exceeded</title>
            <p class="uc-error-caption">Sorry, you can't view or download this file at this time.</p>"#),
    ])
    .await;
    let h = Hosters::new(client()).with_override("https://drive.usercontent.google.com", &srv.url(""));
    for u in ["https://drive.google.com/file/d/F1/view", "https://drive.google.com/file/u/1/d/F1/view", "https://drive.google.com/u/0/uc?id=F1"] {
        assert!(supports(u), "{u}");
        let r = h.resolve(u).await.unwrap();
        assert_eq!(r[0].url, "https://drive.usercontent.google.com/download?id=F1&uuid=u-1", "{u}");
        assert_eq!(r[0].filename.as_deref(), Some("a & b.iso"));
    }
    let r = h.resolve("https://drive.google.com/open?id=voll").await;
    assert!(matches!(r, Err(Error::Limited { retry_after: None })), "{r:?}");
    assert!(!supports("https://drive.google.com/open?id="));
    assert!(!supports("https://drive.google.com/open?id=a%26b%3Dc"));
}

/// Ordner kommen als ZIP: der Name steht erst in der Antwort, nicht in der Adresse.
#[tokio::test]
async fn dropbox_ordner_ohne_falschen_namen() {
    let h = Hosters::new(client());
    for u in ["https://www.dropbox.com/scl/fo/abc/AAdef?rlkey=k&dl=0", "https://www.dropbox.com/sh/abc/AAdef?dl=0", "https://www.dropbox.com/s/abc"] {
        let r = h.resolve(u).await.unwrap();
        assert_eq!(r[0].filename, None, "{u}");
        assert!(r[0].url.ends_with("dl=1"), "{}", r[0].url);
    }
}
