//! Allgemeiner Aufloeser: kein Test haengt an einem Hoster-Namen, alles laeuft auf 127.0.0.1.

use std::time::Duration;

use velo_engine::{Engine, EngineConfig};
use velo_hosters::generic::{Found, Options, discover};
use velo_hosters::{Error, Resolved};
use velo_testserver::{Page, PageServer, spawn_pages};

async fn run(srv: &PageServer, path: &str) -> Result<Found, Error> {
    run_with(srv, path, Options::default()).await
}

async fn run_with(srv: &PageServer, path: &str, o: Options) -> Result<Found, Error> {
    let client = Engine::new(EngineConfig::default()).unwrap().page_client().unwrap();
    discover(&client, &srv.url(path), &[], o).await
}

fn file(f: Result<Found, Error>) -> Resolved {
    match f {
        Ok(Found::File(r)) => r,
        other => panic!("Datei erwartet, bekommen: {other:?}"),
    }
}

fn header<'a>(r: &'a Resolved, name: &str) -> Option<&'a str> {
    r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

#[tokio::test]
async fn cookie_mit_weiterleitung_und_download_knopf() {
    // Welche Datei gemeint ist, steht nur im Cookie
    let srv = spawn_pages(vec![
        Page::redirect("/abc123/Spiel.part1.rar", "/download").header("Set-Cookie", "file_code=abc123; path=/"),
        Page::html("/download", r#"<h1>Spiel.part1.rar</h1><p>1.2 GB</p><a class="btn" href="/get">Free Download</a>"#)
            .needs_cookie("file_code=abc123"),
        Page::file("/get", "Spiel.part1.rar", b"inhalt").needs_cookie("file_code=abc123"),
    ])
    .await;
    let r = file(run(&srv, "/abc123/Spiel.part1.rar").await);
    assert_eq!(r.url, srv.url("/get"));
    assert_eq!(r.filename.as_deref(), Some("Spiel.part1.rar"));
    assert_eq!(header(&r, "Cookie"), Some("file_code=abc123"));
    assert_eq!(header(&r, "Referer"), Some(srv.url("/download").as_str()));
}

#[tokio::test]
async fn zweistufiges_formular_mit_wartezeit() {
    let srv = spawn_pages(vec![
        Page::html("/k9x/Film.mkv", r#"<h2>Film.mkv</h2><span id="countdown">Wait <b>1</b> seconds</span>
            <form method="post"><input type="hidden" name="op" value="download2"><input type="hidden" name="id" value="k9x">
            <input type="hidden" name="rand" value="zufall&amp;1"><button type="submit">Create download link</button></form>"#)
            .post(&["op=download1", "id=k9x", "method_free=Free+Download"]),
        Page::html("/k9x/Film.mkv", r#"<a href="/d/token99/Film.mkv">Film.mkv</a>"#)
            .post(&["op=download2", "rand=zufall%261"]).not_before(Duration::from_millis(900)),
        Page::html("/k9x/Film.mkv", r#"<h2>Film.mkv</h2> 700 MB
            <form method="POST" action=""><input type="hidden" name="op" value="download1"><input type="hidden" name="id" value="k9x">
            <input type="hidden" name="fname" value="Film.mkv">
            <input type="submit" name="method_premium" value="Premium Download"><input type="submit" name="method_free" value="Free Download"></form>"#),
        Page::file("/d/token99/Film.mkv", "Film.mkv", b"film"),
    ])
    .await;
    // spezifischere POST-Antwort zuerst, GET nur fuer die Startseite
    let r = file(run(&srv, "/k9x/Film.mkv").await);
    assert_eq!(r.url, srv.url("/d/token99/Film.mkv"));
    let posts: Vec<_> = srv.hits().into_iter().filter(|h| h.method == "POST").collect();
    assert_eq!(posts.len(), 2, "{posts:#?}");
    assert!(!posts[0].body.contains("method_premium"), "Premium-Knopf nicht mitschicken");
}

#[tokio::test]
async fn lange_wartezeit_geht_an_den_browser() {
    let srv = spawn_pages(vec![Page::html("/f/a.zip", r#"<h1>a.zip</h1><div id="timer">90</div>
        <form method="post"><input type="hidden" name="op" value="download2"><button>Download</button></form>"#)])
    .await;
    let f = run(&srv, "/f/a.zip").await;
    assert!(matches!(&f, Ok(Found::Browser { filename: Some(n), captcha: false }) if n == "a.zip"), "{f:?}");
    assert_eq!(srv.hits().len(), 1);
}

#[tokio::test]
async fn link_steht_im_skript_oder_als_datenattribut() {
    for body in [
        r#"<title>Setup.exe - Dateien</title><button onclick="go()">Download</button><script>function go(){ window.location.href = "\/dl\/77?sig=a\u0026x=1"; }</script>"#,
        r#"<title>Setup.exe - Dateien</title><button class="download" data-url="/dl/77?sig=a&amp;x=1">Download</button>"#,
        r#"<title>Setup.exe - Dateien</title><button class="download" data-x-link="L2RsLzc3P3NpZz1hJng9MQ==">Download</button>"#,
        r#"<title>Setup.exe - Dateien</title><meta http-equiv="refresh" content="3; url='/dl/77?sig=a&amp;x=1'">"#,
    ] {
        let srv = spawn_pages(vec![Page::html("/x", body), Page::file("/dl/77?sig=a&x=1", "Setup.exe", b"MZ")]).await;
        let r = file(run(&srv, "/x").await);
        assert_eq!(r.url, srv.url("/dl/77?sig=a&x=1"), "{body}");
    }
}

#[tokio::test]
async fn json_antwort_enthaelt_den_link() {
    let srv = spawn_pages(vec![Page::html("/x", r#"<h1>a.7z</h1><form method="post" action="/api/go"><input type="hidden" name="id" value="5"><button>Download file</button></form>"#)]).await;
    let enc = srv.url("/cdn/a.7z").replace(':', "%3A").replace('/', "%2F");
    srv.set(vec![
        Page::html("/x", r#"<h1>a.7z</h1><form method="post" action="/api/go"><input type="hidden" name="id" value="5"><button>Download file</button></form>"#),
        Page::json("/api/go", &format!(r#"{{"ok":true,"data":{{"url":"{enc}"}}}}"#)).post(&["id=5"]),
        Page::file("/cdn/a.7z", "a.7z", b"7z"),
    ]);
    assert_eq!(file(run(&srv, "/x").await).url, srv.url("/cdn/a.7z"));
}

#[tokio::test]
async fn zwischenseite_wird_verfolgt() {
    let srv = spawn_pages(vec![
        Page::html("/f/1", r#"<h1>Archiv.zip</h1> 30 MB <a href="/f/1/start">Download</a>"#),
        Page::html("/f/1/start", r#"<h1>Archiv.zip</h1><a id="dl" href="/cdn/Archiv.zip">click here to download</a>"#),
        Page::file("/cdn/Archiv.zip", "Archiv.zip", b"PK"),
    ])
    .await;
    assert_eq!(file(run(&srv, "/f/1").await).url, srv.url("/cdn/Archiv.zip"));
}

#[tokio::test]
async fn mehrere_dateien_werden_aufgelistet() {
    let srv = spawn_pages(vec![
        Page::html("/liste/", r#"<title>Index of /liste</title><a href="../">Parent</a><a href="a.zip">a.zip</a><a href="b.iso">b.iso</a><a href="weg.rar">weg.rar</a>"#),
        Page::file("/liste/a.zip", "a.zip", b"a"),
        Page::file("/liste/b.iso", "b.iso", b"bb"),
    ])
    .await;
    match run(&srv, "/liste/").await {
        Ok(Found::Files(f)) => {
            let mut n: Vec<_> = f.iter().map(|r| (r.filename.clone().unwrap(), r.size)).collect();
            n.sort();
            assert_eq!(n, [("a.zip".into(), Some(1)), ("b.iso".into(), Some(2))]);
        }
        o => panic!("{o:?}"),
    }
}

/// Ordner mit "Neueste Version"-Kasten: Liste zeigen, nicht irgendeine Datei auswaehlen.
#[tokio::test]
async fn ordner_mit_hervorgehobener_datei_bleibt_eine_liste() {
    let srv = spawn_pages(vec![
        Page::html("/ordner", r#"<title>Projekt - Dateien</title><h2>Neu: neu-9.zip</h2> 4 MB
            <a class="button" href="/d/neu-9.zip">Download neu-9.zip</a>
            <a href="/d/alt-1.zip">alt-1.zip</a><a href="/d/alt-2.zip">alt-2.zip</a><a href="/d/alt-3.zip">alt-3.zip</a>"#),
        Page::file("/d/neu-9.zip", "neu-9.zip", b"9"),
        Page::file("/d/alt-1.zip", "alt-1.zip", b"1"),
        Page::file("/d/alt-2.zip", "alt-2.zip", b"2"),
        Page::file("/d/alt-3.zip", "alt-3.zip", b"3"),
    ])
    .await;
    let f = run(&srv, "/ordner").await;
    assert!(matches!(&f, Ok(Found::Files(v)) if v.len() == 4), "{f:?}");
}

/// Ordner, dessen Eintraege erst auf eine eigene Download-Seite fuehren.
#[tokio::test]
async fn ordner_mit_download_seiten_je_datei() {
    let srv = spawn_pages(vec![
        Page::html("/o", r#"<title>Dateien</title> 4 MB <a href="/d/neu">Download latest</a>
            <a href="/s/a" title="Download a.zip">a.zip</a><a href="/s/b" title="Download b.zip">b.zip</a><a href="/s/c" title="Download c.zip">c.zip</a>"#),
        Page::file("/d/neu", "neu.zip", b"9"),
        Page::html("/s/a", "<h1>a.zip</h1>"),
        Page::html("/s/b", "<h1>b.zip</h1>"),
        Page::html("/s/c", "<h1>c.zip</h1>"),
    ])
    .await;
    match run(&srv, "/o").await {
        Ok(Found::Files(f)) => {
            let mut n: Vec<_> = f.iter().map(|r| (r.filename.as_deref().unwrap(), r.url.clone())).collect();
            n.sort();
            assert_eq!(n.len(), 4);
            assert_eq!(n[0], ("a.zip", srv.url("/s/a")));
        }
        o => panic!("{o:?}"),
    }
}

#[tokio::test]
async fn werbe_koeder_wird_nicht_genommen() {
    let srv = spawn_pages(vec![
        Page::html("/f/2", r#"<h1>Urlaub.rar</h1> 55 MB
            <a class="download-button big" href="/ads/DownloadManagerSetup.exe">DOWNLOAD NOW</a>
            <a href="/premium">Premium Download</a>
            <a href="/real/8">Download</a>"#),
        Page::file("/ads/DownloadManagerSetup.exe", "DownloadManagerSetup.exe", b"MZ"),
        Page::html("/premium", "<h1>Kaufen</h1>"),
        Page::file("/real/8", "Urlaub.rar", b"Rar!"),
    ])
    .await;
    let r = file(run(&srv, "/f/2").await);
    assert_eq!(r.url, srv.url("/real/8"));
    assert!(!srv.hits().iter().any(|h| h.path == "/premium"));
}

#[tokio::test]
async fn captcha_wird_nie_abgeschickt() {
    for widget in [
        r#"<div class="cf-turnstile" data-sitekey="x"></div>"#,
        r#"<div class="g-recaptcha"></div>"#,
        r#"<div class="h-captcha"></div>"#,
        r#"<img src="/captcha.png"><input type="text" name="captcha_code">"#,
        r#"<div data-sitekey="abc"></div>"#,
    ] {
        let body = format!(r#"<h1>x.zip</h1><form method="post"><input type="hidden" name="op" value="download2">{widget}<button>Download</button></form>"#);
        let srv = spawn_pages(vec![Page::html("/c", &body)]).await;
        let f = run(&srv, "/c").await;
        assert!(matches!(f, Ok(Found::Browser { captcha: true, .. })), "{widget}: {f:?}");
        assert_eq!(srv.hits().len(), 1, "{widget}");
    }
    // Schutzseite vor dem Hoster
    let srv = spawn_pages(vec![Page::html("/c", "<title>Just a moment...</title>").status(403).header("cf-mitigated", "challenge")]).await;
    assert!(matches!(run(&srv, "/c").await, Ok(Found::Browser { captcha: true, .. })));
}

#[tokio::test]
async fn javascript_hoster_geht_an_den_browser() {
    let srv = spawn_pages(vec![Page::html("/d/1", r#"<h1>x.zip</h1> 5 MB <button id="b">Download</button><script src="/app.js"></script>"#)]).await;
    assert!(matches!(run(&srv, "/d/1").await, Ok(Found::Browser { captcha: false, .. })));
    // leere App-Huelle: nur mit Hinweis "ist ein Hoster"
    let srv = spawn_pages(vec![Page::html("/d/1", r#"<div id="app"></div><script src="/app.js"></script>"#)]).await;
    assert!(matches!(run(&srv, "/d/1").await, Ok(Found::Page)));
    let f = run_with(&srv, "/d/1", Options { hoster: true, ..Default::default() }).await;
    assert!(matches!(f, Ok(Found::Browser { .. })), "{f:?}");
}

#[tokio::test]
async fn geloescht_und_begrenzt() {
    let srv = spawn_pages(vec![
        Page::html("/a", "<title>File not found</title>").status(404),
        Page::html("/b", "<h1>File Not Found</h1><p>The file was deleted</p>"),
        Page::html("/c", "<h1>x.zip</h1> You have to wait 1 hour, 20 minutes till next download"),
        Page::html("/d", "").status(429).header("Retry-After", "90"),
    ])
    .await;
    for p in ["/a", "/b"] {
        let r = run(&srv, p).await;
        assert!(matches!(r, Err(Error::Offline(_))), "{p}: {r:?}");
    }
    let r = run(&srv, "/c").await;
    assert!(matches!(r, Err(Error::Limited { retry_after: Some(4800) })), "{r:?}");
    let r = run(&srv, "/d").await;
    assert!(matches!(r, Err(Error::Limited { retry_after: Some(90) })), "{r:?}");
}

#[tokio::test]
async fn normale_webseite_bleibt_webseite() {
    let srv = spawn_pages(vec![
        Page::html("/artikel", r#"<title>Nachrichten</title><p>Text</p><a href="/mehr">Mehr</a><a href="/bericht.pdf">Bericht</a>
            <form action="/suche"><input name="q"><button>Suchen</button></form>"#),
        Page::html("/login", r#"<form method="post"><input name="user"><input type="password" name="pw"><button>Login to download</button></form>"#),
    ])
    .await;
    assert!(matches!(run(&srv, "/artikel").await, Ok(Found::Page)));
    assert!(matches!(run(&srv, "/login").await, Ok(Found::Page)));
    assert_eq!(srv.hits().len(), 2, "keine weiteren Anfragen auf normalen Seiten");
}

#[tokio::test]
async fn datei_wird_direkt_erkannt() {
    let srv = spawn_pages(vec![Page::file("/get/5", "a.bin", b"12345")]).await;
    let r = file(run(&srv, "/get/5").await);
    assert_eq!((r.filename.as_deref(), r.size), (Some("a.bin"), Some(5)));
}

#[tokio::test]
async fn cookies_bleiben_bei_ihrer_seite() {
    // "localhost" und "127.0.0.1" sind fuer Cookies zwei verschiedene Seiten
    let cdn = spawn_pages(vec![Page::file("/a.zip", "a.zip", b"PK")]).await;
    let other = cdn.url("/a.zip").replace("127.0.0.1", "localhost");
    let srv = spawn_pages(vec![
        Page::html("/s", &format!(r#"<h1>a.zip</h1><a href="{other}">Download</a>"#)).header("Set-Cookie", "sid=geheim; path=/"),
    ])
    .await;
    let r = file(run(&srv, "/s").await);
    assert_eq!(r.url, other);
    assert_eq!(header(&r, "Cookie"), None);
    assert!(cdn.hits().iter().all(|h| h.cookie.is_empty()));
    // fremde Seite bekommt nur die Herkunft, nicht die volle Adresse
    assert_eq!(header(&r, "Referer"), Some(srv.url("/").as_str()));
}

#[test]
fn private_adressen_werden_erkannt() {
    use velo_hosters::generic::is_private_host;
    for h in ["localhost", "x.localhost", "127.0.0.1", "10.1.2.3", "192.168.178.1", "172.16.0.1", "169.254.1.1", "0.0.0.0", "[::1]", "[fe80::1]", "[fd00::1]", "[::ffff:192.168.1.1]", "fritz.box", "nas.local", "router"] {
        assert!(is_private_host(h), "{h}");
    }
    for h in ["example.com", "8.8.8.8", "[2606:4700::1111]"] {
        assert!(!is_private_host(h), "{h}");
    }
}

/// Nimmt Verbindungen an und antwortet nie. Zaehlt die Verbindungen.
async fn haenger() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let n = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = n.clone();
    tokio::spawn(async move {
        let mut offen = Vec::new();
        while let Ok((s, _)) = l.accept().await {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            offen.push(s);
        }
    });
    (url, n)
}

/// Antwortet ein Link nicht, ist die Seite trotzdem als Hoster erkannt: im Browser weiter.
#[tokio::test]
async fn haengender_link_endet_puenktlich_im_browser() {
    let (tot, n) = haenger().await;
    let srv = spawn_pages(vec![Page::html(
        "/f",
        &format!(r#"<h1>a.zip</h1><a href="{tot}/1.zip">Download</a><a href="{tot}/2.zip">Download 2</a>"#),
    )])
    .await;
    let o = Options { timeout: Duration::from_secs(1), ..Default::default() };
    let t = std::time::Instant::now();
    let f = run_with(&srv, "/f", o.clone()).await;
    assert!(matches!(&f, Ok(Found::Browser { filename: Some(n), captcha: false }) if n == "a.zip"), "{f:?}");
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());

    // Seite selbst antwortet nicht: Fehler
    let client = Engine::new(EngineConfig::default()).unwrap().page_client().unwrap();
    let r = discover(&client, &tot, &[], o).await;
    assert!(matches!(r, Err(Error::Network(_))), "{r:?}");

    // Fallenlassen bricht ab: danach geht nichts mehr hinaus
    assert!(tokio::time::timeout(Duration::from_millis(300), run(&srv, "/f")).await.is_err());
    let before = n.load(std::sync::atomic::Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(n.load(std::sync::atomic::Ordering::SeqCst), before);
}

#[tokio::test]
async fn riesige_seite_blockiert_nicht() {
    let links: String = (0..25_000).map(|i| format!(r#"<a class="download" href="/d/{i}">Download {i}</a>"#)).collect();
    let tief = format!("{}x{}", r#"<div data-url="/q">"#.repeat(3000), "</div>".repeat(3000));
    let srv = spawn_pages(vec![Page::html("/g", &format!("<h1>a.zip</h1>{links}")), Page::html("/t", &format!("<h1>a.zip</h1><button>Download</button>{tief}"))]).await;
    for p in ["/g", "/t"] {
        let t = std::time::Instant::now();
        let f = run(&srv, p).await;
        assert!(matches!(f, Ok(Found::Browser { .. })), "{p}: {f:?}");
        assert!(t.elapsed() < Duration::from_secs(8), "{p}: {:?}", t.elapsed());
    }
}

/// Werbung mit gleicher Endung: das Formular der Seite fuehrt zur echten Datei.
#[tokio::test]
async fn fremdes_programm_verdraengt_die_echte_datei_nicht() {
    let ad = r#"<a class="download" href="/ads/DownloadManagerSetup.exe">DOWNLOAD NOW</a>"#;
    let exe = Page::file("/ads/DownloadManagerSetup.exe", "DownloadManagerSetup.exe", b"MZ");
    let srv = spawn_pages(vec![
        Page::html("/f", &format!(r#"<h1>Setup.exe</h1>{ad}<form method="post" action="/go"><input type="hidden" name="op" value="download1"><button>Free Download</button></form>"#)),
        exe.clone(),
        Page::redirect("/go", "/cdn/1").post(&["op=download1"]),
        Page::file("/cdn/1", "Setup.exe", b"echt"),
    ])
    .await;
    assert_eq!(file(run(&srv, "/f").await).url, srv.url("/cdn/1"));

    // Echte Datei nur mit Captcha: nicht ersatzweise die Werbung laden
    let srv = spawn_pages(vec![
        Page::html("/f", &format!(r#"<h1>Setup.exe</h1>{ad}<form method="post"><div class="h-captcha"></div><button>Download</button></form>"#)),
        exe,
    ])
    .await;
    let f = run(&srv, "/f").await;
    assert!(matches!(f, Ok(Found::Browser { captcha: true, .. })), "{f:?}");
}

#[tokio::test]
async fn andere_teile_und_folgen_sind_nicht_die_datei() {
    let srv = spawn_pages(vec![
        Page::html("/f", r#"<h1>Film.part1.rar</h1> 1 GB <button>Download</button>
            <a href="/d/2">Download Film.part2.rar</a>"#),
        Page::file("/d/2", "Film.part2.rar", b"2"),
        Page::html("/g", r#"<h1>Serie.E01.mkv</h1> 1 GB <button>Download</button>
            <a href="/d/e2">Serie.E02.mkv</a> <a href="/d/Serie.E03.mkv">Serie.E03.mkv</a> <a href="/i/Serie.E01.mkv.jpg">Download</a>"#),
        Page::file("/d/e2", "Serie.E02.mkv", b"2"),
        Page::file("/d/Serie.E03.mkv", "Serie.E03.mkv", b"3"),
        Page::file("/i/Serie.E01.mkv.jpg", "Serie.E01.mkv.jpg", b"bild"),
    ])
    .await;
    for p in ["/f", "/g"] {
        let f = run(&srv, p).await;
        assert!(matches!(f, Ok(Found::Browser { .. })), "{p}: {f:?}");
    }
}

/// Auf dem Server umbenannt: gilt, wenn es auf der Seite nichts Besseres gibt.
#[tokio::test]
async fn umbenannte_datei_hinter_dem_knopf_zaehlt() {
    let srv = spawn_pages(vec![
        Page::html("/f", r#"<h1>Film.mkv</h1><a href="/d/1">Download</a>"#),
        Page::file("/d/1", "a8f3e2.mkv", b"film"),
    ])
    .await;
    assert_eq!(file(run(&srv, "/f").await).url, srv.url("/d/1"));
}

#[tokio::test]
async fn name_der_seite_gilt_wenn_der_server_keinen_schickt() {
    let mut ohne = Page::file("/get/77", "x", b"MZ");
    ohne.headers.clear();
    let srv = spawn_pages(vec![Page::html("/f", r#"<h1>Setup.exe</h1><a href="/get/77">Download</a>"#), ohne]).await;
    assert_eq!(file(run(&srv, "/f").await).filename.as_deref(), Some("Setup.exe"));
}

/// Woerter wie "Report" oder "Premium" im Dateinamen machen den Knopf nicht zur Werbung.
#[tokio::test]
async fn dateiname_mit_sperrwort() {
    let srv = spawn_pages(vec![
        Page::html("/f", r#"<h1>Annual-Report.zip</h1><a href="/d/Annual-Report.zip">Download</a>"#),
        Page::file("/d/Annual-Report.zip", "Annual-Report.zip", b"PK"),
        Page::redirect("/x/Premium.zip.html", "/d/9").post(&["op=download1"]),
        Page::file("/d/9", "Premium.zip", b"PK"),
        Page::html("/x/Premium.zip.html", r#"<h1>Premium.zip</h1><form method="post"><input type="hidden" name="op" value="download1">
            <button title="Download Premium.zip">Download</button></form>"#),
    ])
    .await;
    assert_eq!(file(run(&srv, "/f").await).url, srv.url("/d/Annual-Report.zip"));
    assert_eq!(file(run(&srv, "/x/Premium.zip.html").await).url, srv.url("/d/9"));
}

/// Wie im Browser: die Felder eines GET-Formulars ersetzen die Parameter der Zieladresse.
#[tokio::test]
async fn get_formular_ersetzt_alte_parameter() {
    let srv = spawn_pages(vec![
        Page::html("/f", r#"<h1>a.zip</h1><form action="/get?id=alt"><input type="hidden" name="id" value="5"><button>Download</button></form>"#),
        Page::file("/get?id=5", "a.zip", b"PK"),
    ])
    .await;
    assert_eq!(file(run(&srv, "/f").await).url, srv.url("/get?id=5"));
}

#[tokio::test]
async fn fehler_hinter_dem_formular() {
    let seite = r#"<h1>a.zip</h1><form method="post" action="/go"><button>Download</button></form>"#;
    // Die Datei gibt es, nur der Weg klappt nicht ohne JavaScript
    for st in [404, 405, 500] {
        let srv = spawn_pages(vec![Page::html("/f", seite), Page::html("/go", "Fehler").status(st)]).await;
        let f = run(&srv, "/f").await;
        assert!(matches!(f, Ok(Found::Browser { captcha: false, .. })), "{st}: {f:?}");
    }
    let srv = spawn_pages(vec![Page::html("/f", seite), Page::html("/go", "").status(429).header("Retry-After", "60")]).await;
    let r = run(&srv, "/f").await;
    assert!(matches!(r, Err(Error::Limited { retry_after: Some(60) })), "{r:?}");
    // Sperre erst hinter dem Download-Knopf
    let srv = spawn_pages(vec![
        Page::html("/f", r#"<h1>a.zip</h1><a href="/go">Download</a>"#),
        Page::html("/go", "").status(503).header("Retry-After", "30"),
    ])
    .await;
    let r = run(&srv, "/f").await;
    assert!(matches!(r, Err(Error::Limited { retry_after: Some(30) })), "{r:?}");
}

/// "Gratis-Nutzer warten 60 Minuten" ist nur ein Hinweis, wenn der Download schon da ist.
#[tokio::test]
async fn hinweis_auf_wartezeit_sperrt_keinen_vorhandenen_link() {
    let srv = spawn_pages(vec![
        Page::html("/f", r#"<h1>a.zip</h1><a href="/get">Download</a><p>Free users wait 60 minutes between downloads.</p>"#),
        Page::file("/get", "a.zip", b"PK"),
    ])
    .await;
    assert_eq!(file(run(&srv, "/f").await).url, srv.url("/get"));
}

#[tokio::test]
async fn symbole_und_hauseigene_app_sind_nicht_der_download() {
    let mut bild = Page::file("/i/dl.png", "x", b"png");
    bild.content_type = "image/png".into();
    bild.headers.clear();
    let app = Page::file("/HosterApp.exe", "HosterApp.exe", b"MZ");
    // Dateiname unbekannt, Download nur per JavaScript
    let srv = spawn_pages(vec![
        Page::html("/f", r#"<p>5 MB</p><div class="download" data-src="/i/dl.png"></div><button>Download</button><a href="/HosterApp.exe">Unsere App</a>"#),
        bild.clone(),
        app,
        Page::html("/j", r#"<p>5 MB</p><form method="post" action="/api"><button>Download</button></form>"#),
        Page::json("/api", r#"{"icon":"/i/dl.png","url":"/get"}"#).post(&[]),
        Page::file("/get", "echt.zip", b"PK"),
    ])
    .await;
    let f = run(&srv, "/f").await;
    assert!(matches!(f, Ok(Found::Browser { .. })), "{f:?}");
    assert_eq!(file(run(&srv, "/j").await).url, srv.url("/get"));
}

#[tokio::test]
async fn mehrere_server_fuer_eine_datei_sind_ein_download() {
    let srv = spawn_pages(vec![
        Page::html("/f", r#"<p>5 MB</p><a href="/s1">Download Server 1</a><a href="/s2">Download Server 2</a>"#),
        Page::file("/s1", "a.zip", b"PK"),
        Page::file("/s2", "a.zip", b"PK"),
    ])
    .await;
    assert_eq!(file(run(&srv, "/f").await).url, srv.url("/s1"));
}

#[tokio::test]
async fn loesch_und_abmelde_links_werden_nie_aufgerufen() {
    let srv = spawn_pages(vec![Page::html(
        "/f",
        r#"<h1>a.zip</h1><button>Download</button><a href="/f/delete">Delete download</a><a href="/weg" class="download">Datei löschen</a>
           <a href="/logout" class="download">Logout</a>"#,
    )])
    .await;
    assert!(matches!(run(&srv, "/f").await, Ok(Found::Browser { .. })));
    assert_eq!(srv.hits().len(), 1, "{:?}", srv.hits());
}

/// Alte Seiten ohne UTF-8: Umlaute im Dateinamen bleiben erhalten.
#[tokio::test]
async fn umlaute_in_alten_zeichensaetzen() {
    let latin1 = |s: &str| s.chars().map(|c| c as u8).collect::<Vec<u8>>();
    for (ct, kopf) in [
        ("text/html; charset=ISO-8859-1", ""),
        ("text/html", r#"<meta charset="windows-1252">"#),
        ("text/html", ""),
    ] {
        let mut p = Page::html("/f", "");
        p.content_type = ct.into();
        p.body = latin1(&format!("{kopf}<h1>Übungsblätter.zip</h1><button>Download</button>"));
        let srv = spawn_pages(vec![p]).await;
        let f = run(&srv, "/f").await;
        assert!(matches!(&f, Ok(Found::Browser { filename: Some(n), .. }) if n == "Übungsblätter.zip"), "{ct} {kopf}: {f:?}");
    }
}

#[tokio::test]
async fn countdown_in_minuten_und_sekunden() {
    let srv = spawn_pages(vec![Page::html("/f", r#"<h1>a.zip</h1><div id="countdown">01:30</div>
        <form method="post"><input type="hidden" name="op" value="download2"><button>Download</button></form>"#)])
    .await;
    let f = run(&srv, "/f").await;
    assert!(matches!(f, Ok(Found::Browser { captcha: false, .. })), "{f:?}");
    assert_eq!(srv.hits().len(), 1, "nicht zu frueh abschicken");
}

/// Grosser Ordner: kein Eintrag verschwindet, auch nicht der dritte Teil eines Archivs.
#[tokio::test]
async fn grosser_ordner_bleibt_vollstaendig() {
    let mut pages = vec![];
    let mut links = String::new();
    for i in 1..=75 {
        links += &format!(r#"<a href="Spiel.7z.{i:03}">Spiel.7z.{i:03}</a>"#);
        pages.push(Page::file(&format!("/o/Spiel.7z.{i:03}"), &format!("Spiel.7z.{i:03}"), b"x"));
    }
    pages.push(Page::html("/o/", &format!("<title>Index of /o</title>{links}")));
    let srv = spawn_pages(pages).await;
    match run(&srv, "/o/").await {
        Ok(Found::Files(f)) => {
            let names: std::collections::BTreeSet<_> = f.iter().map(|r| r.filename.clone().unwrap()).collect();
            assert_eq!((f.len(), names.len()), (75, 75));
            assert!(names.contains("Spiel.7z.075"));
        }
        o => panic!("{o:?}"),
    }
}

#[tokio::test]
async fn geloeschte_datei_mit_namen_im_titel() {
    let srv = spawn_pages(vec![Page::html("/f", "<title>Film.mkv</title><h2>File Not Found</h2>")]).await;
    let r = run(&srv, "/f").await;
    assert!(matches!(r, Err(Error::Offline(_))), "{r:?}");
}

#[tokio::test]
async fn langer_dateiname_wird_erkannt() {
    let name = format!("{}.mkv", "Langer.Name.".repeat(13) + "Ende");
    let srv = spawn_pages(vec![Page::html("/f", &format!("<h1>{name}</h1><button>Download</button>"))]).await;
    let f = run(&srv, "/f").await;
    assert!(matches!(&f, Ok(Found::Browser { filename: Some(n), .. }) if *n == name), "{f:?}");
}

#[tokio::test]
async fn schutzseite_mit_429_ist_ein_captcha() {
    let srv = spawn_pages(vec![Page::html("/c", "<title>Just a moment...</title>").status(429).header("cf-mitigated", "challenge")]).await;
    let f = run(&srv, "/c").await;
    assert!(matches!(f, Ok(Found::Browser { captcha: true, .. })), "{f:?}");
}

/// Ein schlichtes „Service Unavailable“ ist Ueberlastung, auch bei bekannten Hostern. Eine
/// Schutzseite braucht dagegen Skript, Formular oder Weiterleitung und gehoert in den Browser.
#[tokio::test]
async fn ueberlastet_ist_keine_schutzseite() {
    let hoster = || Options { hoster: true, ..Default::default() };
    let plain = r#"<html><head><meta http-equiv="Content-Type" content="text/html"><title>503</title></head>
        <body><h1>Service Unavailable</h1><p>Please try again later. <a href="/">Home</a></p></body></html>"#;
    let srv = spawn_pages(vec![Page::html("/f", plain).status(503)]).await;
    let r = run_with(&srv, "/f", hoster()).await;
    assert!(matches!(r, Err(Error::Limited { retry_after: None })), "{r:?}");
    for guard in [
        r#"<title>Just a moment</title><script src="/check.js"></script>"#,
        r#"<form action="/check" method="post"><input name="t" value="1"></form>"#,
        r#"<meta http-equiv="Refresh" content="5;url=/f?ok=1">"#,
        r#"<iframe src="/check"></iframe>"#,
        r#"<div class="cf-turnstile"></div>"#,
    ] {
        let srv = spawn_pages(vec![Page::html("/f", guard).status(503)]).await;
        let r = run_with(&srv, "/f", hoster()).await;
        assert!(matches!(r, Ok(Found::Browser { .. })), "{guard}: {r:?}");
    }
}
