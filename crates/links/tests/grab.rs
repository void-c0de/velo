//! Tabellengetriebene Tests: echter markierter Text/HTML -> erwartete Links.

use velo_links::{Kind, grab, grab_html, normalize, other_number, packages, part_number};

fn urls(input: &str) -> Vec<String> {
    grab(input).into_iter().map(|l| l.url).collect()
}

#[test]
fn klartext_faelle() {
    let cases: &[(&str, &str, &[&str])] = &[
        ("einzelner Link", "https://example.com/datei.zip", &["https://example.com/datei.zip"]),
        (
            "Satzzeichen am Ende",
            "Hier: https://example.com/a.zip, und https://example.com/b.zip. Fertig!",
            &["https://example.com/a.zip", "https://example.com/b.zip"],
        ),
        (
            "Klammern drumherum",
            "(siehe https://example.com/a.zip) und [https://example.com/b.zip]",
            &["https://example.com/a.zip", "https://example.com/b.zip"],
        ),
        (
            "Klammern in der URL (Wikipedia)",
            "https://de.wikipedia.org/wiki/Rust_(Programmiersprache)",
            &["https://de.wikipedia.org/wiki/Rust_(Programmiersprache)"],
        ),
        (
            "Markdown-Link",
            "Lade [das Paket](https://example.com/p.7z) jetzt",
            &["https://example.com/p.7z"],
        ),
        ("spitze Klammern", "<https://example.com/a.iso>", &["https://example.com/a.iso"]),
        (
            "Anfuehrungszeichen",
            r#"Link: "https://example.com/a.iso" oder 'https://example.com/b.iso'"#,
            &["https://example.com/a.iso", "https://example.com/b.iso"],
        ),
        ("ohne Schema mit www", "geh auf www.example.com/setup.exe", &["https://www.example.com/setup.exe"]),
        (
            "ohne Schema, Datei-Endung",
            "mirror: files.example.org/iso/debian-12.iso bitte",
            &["https://files.example.org/iso/debian-12.iso"],
        ),
        ("entschaerft (hxxp, [.])", "hxxps://example[.]com/x.zip", &["https://example.com/x.zip"]),
        (
            "mehrere pro Zeile, Duplikate",
            "https://a.com/1.zip https://a.com/1.zip\nhttps://a.com/2.zip",
            &["https://a.com/1.zip", "https://a.com/2.zip"],
        ),
        (
            "Magnet",
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=ubuntu.iso",
            &["magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=ubuntu.iso"],
        ),
        ("FTP", "ftp://ftp.example.org/pub/file.tar.gz", &["ftp://ftp.example.org/pub/file.tar.gz"]),
        ("kein Link", "Hallo Welt, keine Adresse hier. version 1.2.3", &[]),
        ("E-Mail ist kein Link", "schreib an max@example.com", &[]),
        (
            "Zeilenumbruch und Tabs",
            "\thttps://example.com/a.zip\r\n\r\n  https://example.com/b.zip\t",
            &["https://example.com/a.zip", "https://example.com/b.zip"],
        ),
        (
            "Markdown-Fett",
            "**https://example.com/a.zip**",
            &["https://example.com/a.zip"],
        ),
    ];
    for (name, input, want) in cases {
        let got = urls(input);
        assert_eq!(got, *want, "Fall: {name}");
    }
}

#[test]
fn normalisieren() {
    let cases: &[(&str, Option<&str>)] = &[
        // Weiterleitungen aufloesen
        (
            "https://www.google.com/url?sa=t&url=https%3A%2F%2Fexample.com%2Fa.zip&usg=xyz",
            Some("https://example.com/a.zip"),
        ),
        ("https://www.google.com/url?q=https://example.com/b.zip", Some("https://example.com/b.zip")),
        ("https://l.facebook.com/l.php?u=https%3A%2F%2Fexample.com%2Fc.zip&h=AT0", Some("https://example.com/c.zip")),
        (
            "https://www.youtube.com/redirect?event=video_description&q=https%3A%2F%2Fexample.com%2Fd.zip",
            Some("https://example.com/d.zip"),
        ),
        (
            "https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fexample.com%2Fe.zip&data=05",
            Some("https://example.com/e.zip"),
        ),
        (
            "https://steamcommunity.com/linkfilter/?url=https://example.com/f.zip",
            Some("https://example.com/f.zip"),
        ),
        // Tracking entfernen, Rest behalten
        (
            "https://example.com/a.zip?utm_source=x&utm_medium=y&id=5&fbclid=abc&gclid=1",
            Some("https://example.com/a.zip?id=5"),
        ),
        ("https://example.com/a.zip?utm_source=x", Some("https://example.com/a.zip")),
        // signierte Links unveraendert (Reihenfolge, Kodierung, Sonderzeichen)
        (
            "https://bucket.s3.amazonaws.com/f.zip?X-Amz-Signature=ab%2Fcd&X-Amz-Date=20261218T000000Z&x=a+b",
            Some("https://bucket.s3.amazonaws.com/f.zip?X-Amz-Signature=ab%2Fcd&X-Amz-Date=20261218T000000Z&x=a+b"),
        ),
        (
            "https://cdn.example.com/f.zip?token=a%2Bb&utm_source=x&exp=1",
            Some("https://cdn.example.com/f.zip?token=a%2Bb&exp=1"),
        ),
        // Fragment weg, ausser bei MEGA (dort steckt der Schluessel drin)
        ("https://example.com/a.zip#start", Some("https://example.com/a.zip")),
        ("https://mega.nz/file/AbC#KeY123", Some("https://mega.nz/file/AbC#KeY123")),
        // Host klein, Standard-Port weg
        ("HTTPS://Example.COM:443/A.zip", Some("https://example.com/A.zip")),
        // Unsinn
        ("javascript:alert(1)", None),
        ("mailto:a@b.de", None),
        ("http://", None),
    ];
    for (input, want) in cases {
        assert_eq!(normalize(input).as_deref(), *want, "Eingabe: {input}");
    }
}

#[test]
fn einordnen() {
    let cases: &[(&str, Kind)] = &[
        ("https://example.com/a.zip", Kind::Direct),
        ("https://example.com/dl/Setup%20v2.EXE", Kind::Direct),
        ("https://github.com/o/r/releases/download/v1/app.msi", Kind::Direct),
        ("https://example.com/x.torrent", Kind::Torrent),
        ("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567", Kind::Magnet),
        ("https://www.youtube.com/watch?v=dQw4w9WgXcQ", Kind::Video),
        ("https://youtu.be/dQw4w9WgXcQ", Kind::Video),
        ("https://vimeo.com/123456", Kind::Video),
        ("https://www.twitch.tv/videos/123", Kind::Video),
        ("https://x.com/user/status/123", Kind::Video),
        ("https://www.tiktok.com/@a/video/1", Kind::Video),
        ("https://cdn.example.com/live/master.m3u8", Kind::Video),
        ("https://mega.nz/file/AbC#KeY", Kind::Hoster),
        ("https://www.mediafire.com/file/abc/a.zip/file", Kind::Hoster),
        ("https://drive.google.com/file/d/1abc/view", Kind::Hoster),
        ("https://www.dropbox.com/s/abc/a.zip?dl=0", Kind::Hoster),
        ("https://gofile.io/d/AbC", Kind::Hoster),
        ("https://pixeldrain.com/u/abc", Kind::Hoster),
        ("https://example.com/blog/artikel", Kind::Page),
        ("https://example.com/", Kind::Page),
    ];
    for (u, want) in cases {
        let got = grab(u);
        assert_eq!(got.len(), 1, "nicht erkannt: {u}");
        assert_eq!(got[0].kind, *want, "{u}");
    }
}

/// Viele Seiten haengen den Dateinamen hinter "#" an, weil die Adresse selbst nur eine Nummer ist.
#[test]
fn dateiname_hinter_der_raute() {
    let l = velo_links::grab(
        "https://host.example/ab12#Mein_Film.part01.rar https://host.example/cd34#Mein_Film.part02.rar \
         https://docs.example/hilfe#abschnitt-2 https://docs.example/a.zip#b.rar",
    );
    let names: Vec<_> = l.iter().map(|l| l.name.as_deref().unwrap()).collect();
    assert_eq!(names, ["Mein_Film.part01.rar", "Mein_Film.part02.rar", "hilfe", "a.zip"]);
    assert_eq!(l[0].url, "https://host.example/ab12");
    let p = velo_links::packages(&l[..2]);
    assert_eq!((p.len(), p[0].name.as_str(), p[0].members.len()), (1, "Mein_Film", 2));
}

#[test]
fn dateiname_und_host() {
    let l = &grab("https://cdn.example.com/files/Mein%20Spiel%20v1.2.zip?token=1")[0];
    assert_eq!(l.name.as_deref(), Some("Mein Spiel v1.2.zip"));
    assert_eq!(l.host, "cdn.example.com");
    let m = &grab("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Ubuntu+24.04+ISO")[0];
    assert_eq!(m.name.as_deref(), Some("Ubuntu 24.04 ISO"));
}

#[test]
fn html_auswahl() {
    // So sieht markierter Inhalt aus dem Browser aus: Links, Bilder, srcset, data-Attribute,
    // relative Adressen, HTML-Entities.
    let html = r##"
      <p>Downloads:</p>
      <ul>
        <li><a href="/files/a.zip">Datei A</a></li>
        <li><a href="https://mirror.example.org/b.iso?x=1&amp;y=2">B</a></li>
        <li><a href="files/c.7z">C</a> und https://plain.example.com/d.rar im Text</li>
        <li><a href="javascript:void(0)">nix</a> <a href="#oben">Anker</a></li>
        <li><a href="mailto:a@b.de">Mail</a></li>
      </ul>
      <img src="/img/e.jpg" srcset="/img/e-2x.jpg 2x, /img/e-3x.jpg 3x">
      <video data-src="https://cdn.example.com/v/f.mp4"></video>
      <a href='https://example.com/files/a.zip'>Duplikat zu A</a>
    "##;
    let got: Vec<String> = grab_html(html, Some("https://example.com/seite/index.html")).into_iter().map(|l| l.url).collect();
    assert_eq!(
        got,
        vec![
            "https://example.com/files/a.zip",
            "https://mirror.example.org/b.iso?x=1&y=2",
            "https://example.com/seite/files/c.7z",
            "https://plain.example.com/d.rar",
            "https://example.com/img/e.jpg",
            "https://example.com/img/e-2x.jpg",
            "https://example.com/img/e-3x.jpg",
            "https://cdn.example.com/v/f.mp4",
        ]
    );
}

#[test]
fn html_wird_automatisch_erkannt() {
    // grab() auf HTML (z. B. aus der Zwischenablage) nutzt den HTML-Weg
    let got = urls(r#"<a href="https://example.com/a.zip">A</a> <a href="https://example.com/b.zip">B</a>"#);
    assert_eq!(got, vec!["https://example.com/a.zip", "https://example.com/b.zip"]);
}

#[test]
fn archiv_pakete() {
    let input = "\
https://h.com/Film.2024.part1.rar
https://h.com/Film.2024.part2.rar
https://h.com/Film.2024.part3.rar
https://h.com/Spiel.7z.001
https://h.com/Spiel.7z.002
https://h.com/alt.r00
https://h.com/alt.r01
https://h.com/alt.rar
https://h.com/einzeln.zip
";
    let links = grab(input);
    let p = packages(&links);
    let names: Vec<(&str, usize)> = p.iter().map(|p| (p.name.as_str(), p.members.len())).collect();
    assert_eq!(names, vec![("Film.2024", 3), ("Spiel", 2), ("alt", 3), ("einzeln.zip", 1)]);
    // Jeder Link steckt in genau einem Paket
    let total: usize = p.iter().map(|p| p.members.len()).sum();
    assert_eq!(total, links.len());
}

#[test]
fn schwierige_faelle() {
    let cases: &[(&str, &str, &[&str])] = &[
        ("Auslassungspunkte", "Lade https://example.com/a.zip...", &["https://example.com/a.zip"]),
        ("Unicode-Punkt (CJK)", "下载：https://example.com/x.zip。谢谢", &["https://example.com/x.zip"]),
        ("deutsche Anfuehrung", "„https://example.com/x.zip“ hier", &["https://example.com/x.zip"]),
        ("Guillemets", "»https://example.com/x.zip«", &["https://example.com/x.zip"]),
        ("Umlaut-Domain", "https://bücher.de/a.zip", &["https://xn--bcher-kva.de/a.zip"]),
        ("Leerzeichen kodiert", "https://example.com/Mein%20Film.mkv", &["https://example.com/Mein%20Film.mkv"]),
        (
            "Komma-Liste ohne Leerzeichen",
            "https://example.com/a.zip,https://example.com/b.zip",
            &["https://example.com/a.zip", "https://example.com/b.zip"],
        ),
        ("Klammern im Query", "https://example.com/a.zip?x=(1)", &["https://example.com/a.zip?x=(1)"]),
        ("Port bleibt", "http://192.168.1.10:8080/share/a.iso", &["http://192.168.1.10:8080/share/a.iso"]),
        (
            "Forum-BBCode",
            "[url=https://example.com/a.zip]Download[/url]",
            &["https://example.com/a.zip"],
        ),
    ];
    for (name, input, want) in cases {
        assert_eq!(urls(input), *want, "Fall: {name}");
    }
}

fn html_urls(html: &str) -> Vec<String> {
    grab_html(html, Some("https://example.com/seite/")).into_iter().map(|l| l.url).collect()
}

#[test]
fn umlaute_klammern_und_unsichtbare_zeichen() {
    let cases: &[(&str, &str, &[&str])] = &[
        ("Umlaut im Pfad", "https://example.com/Übung.zip", &["https://example.com/%C3%9Cbung.zip"]),
        ("www mit Umlaut", "www.bücher.de/a.zip", &["https://www.xn--bcher-kva.de/a.zip"]),
        ("nackte Umlaut-Domain", "unter bücher.de/a.zip liegt es", &["https://xn--bcher-kva.de/a.zip"]),
        (
            "eckige Klammern im Namen",
            "https://example.com/dl/[Gruppe]Film[1080p].mkv",
            &["https://example.com/dl/[Gruppe]Film[1080p].mkv"],
        ),
        ("Fussnote", "https://example.com/a.zip[1] und mehr", &["https://example.com/a.zip"]),
        ("BBCode fett", "[b]https://example.com/a.zip[/b]", &["https://example.com/a.zip"]),
        (
            "BBCode Umbruch",
            "https://example.com/a.zip[br]https://example.com/b.zip",
            &["https://example.com/a.zip", "https://example.com/b.zip"],
        ),
        (
            "Markdown-Links direkt hintereinander",
            "[a](https://example.com/a.zip)[Teil2](https://example.com/b.zip)",
            &["https://example.com/a.zip", "https://example.com/b.zip"],
        ),
        ("Apostroph im Namen", "https://example.com/Don't%20Stop.mp3", &["https://example.com/Don't%20Stop.mp3"]),
        (
            "Liste in einfachen Anfuehrungszeichen",
            "['https://example.com/a.zip','https://example.com/b.zip']",
            &["https://example.com/a.zip", "https://example.com/b.zip"],
        ),
        (
            "unsichtbares Leerzeichen am Ende und mittendrin",
            "https://example.com/a.zip\u{200b} https://example.com/la\u{200b}ng/b.zip\u{feff}",
            &["https://example.com/a.zip", "https://example.com/lang/b.zip"],
        ),
        (
            "ohne Trennzeichen aneinander",
            "https://example.com/a.ziphttps://example.com/b.zip",
            &["https://example.com/a.zip", "https://example.com/b.zip"],
        ),
        (
            "Adresse in der Adresse bleibt ganz",
            "https://archiv.example/web/2020/https://example.com/b.zip",
            &["https://archiv.example/web/2020/https://example.com/b.zip"],
        ),
        ("Unterstrich gehoert zur Kennung", "https://example.com/d/AbC_", &["https://example.com/d/AbC_"]),
        ("Unterstriche als Markdown", "_https://example.com/a.zip_", &["https://example.com/a.zip"]),
        ("SFTP ist kein FTP", "sftp://example.com/a.zip", &[]),
    ];
    for (name, input, want) in cases {
        assert_eq!(urls(input), *want, "Fall: {name}");
    }
}

/// Foren kuerzen lange Adressen im Text. Nur die ganze Adresse im Link zaehlt.
#[test]
fn abgeschnittene_links_werden_nicht_geladen() {
    assert_eq!(
        html_urls(r#"<a href="https://h.example/files/123456/Film.part1.rar">https://h.example/files/1...part1.rar</a>"#),
        ["https://h.example/files/123456/Film.part1.rar"]
    );
    assert_eq!(
        html_urls(r#"<a href="https://h.example/files/123456/Film.rar"><b>https://h.example/fil…</b></a>"#),
        ["https://h.example/files/123456/Film.rar"]
    );
    assert_eq!(urls("https://h.example/fil…/Film.rar"), Vec::<String>::new());
    // Auslassungspunkte als Satzzeichen
    assert_eq!(urls("Lade https://h.example/a.zip… jetzt"), ["https://h.example/a.zip"]);
    // Vergleichs-Adressen enthalten echte Punkte
    assert_eq!(urls("https://h.example/compare/v1...v2"), ["https://h.example/compare/v1...v2"]);
}

#[test]
fn html_sonderfaelle() {
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "groesser-Zeichen im Attribut",
            r#"<a title="a > b" href="/x/a.zip">A</a>"#,
            &["https://example.com/x/a.zip"],
        ),
        ("Apostroph im Text stoert nicht", r#"<p>it's</p><a href="/a.zip">A</a> don't"#, &["https://example.com/a.zip"]),
        ("Kommentar", r#"<!-- <a href="/alt.zip">alt</a> --><a href="/neu.zip">neu</a>"#, &["https://example.com/neu.zip"]),
        ("Umlaut als Entity", r#"<a href="/&Uuml;bung.zip">x</a>"#, &["https://example.com/%C3%9Cbung.zip"]),
        ("wbr trennt nicht", "<p>https://h.example/la<wbr>ng/a.zip</p>", &["https://h.example/lang/a.zip"]),
        (
            "Seitenangaben sind keine Links",
            r#"<meta name="viewport" content="width=device-width"><a data-download="true" href="/a.zip">A</a>"#,
            &["https://example.com/a.zip"],
        ),
        (
            "Komma in srcset-Adresse",
            r#"<img srcset="https://b.example/w_300,h_200/a.jpg 2x, /b.jpg 3x">"#,
            &["https://b.example/w_300,h_200/a.jpg", "https://example.com/b.jpg"],
        ),
    ];
    for (name, input, want) in cases {
        assert_eq!(html_urls(input), *want, "Fall: {name}");
    }
}

#[test]
fn weiterleitungen_mit_landesdomain_und_kodierung() {
    for (input, want) in [
        ("https://www.google.de/url?sa=t&url=https%3A%2F%2Fexample.com%2Fa.zip", "https://example.com/a.zip"),
        ("https://www.google.co.uk/url?q=https://example.com/b.zip", "https://example.com/b.zip"),
        // Inhalt unveraendert, sonst passt die Signatur nicht mehr
        ("https://href.li/?https://example.com/c.zip?sig=a%2Fb", "https://example.com/c.zip?sig=a%2Fb"),
        ("https://anonym.to/?https%3A%2F%2Fexample.com%2Fd.zip", "https://example.com/d.zip"),
        ("https://www.google.com/url?q=magnet:?xt=urn:btih:0123456789abcdef", "magnet:?xt=urn:btih:0123456789abcdef"),
        ("https://google.example.com/url?q=https://example.com/b.zip", "https://google.example.com/url?q=https://example.com/b.zip"),
    ] {
        assert_eq!(normalize(input).as_deref(), Some(want), "{input}");
    }
}

#[test]
fn dateiart_haengt_nicht_an_laenge_oder_teilnummer() {
    for u in [
        "https://example.com/modell.safetensors",
        "https://example.com/App.msixbundle",
        "https://example.com/Spiel.7z.003",
        "https://example.com/Spiel.r17",
        "https://example.com/Spiel.z02",
        "https://example.com/Film.avi.012",
        // Datei auf einer Videoseite laesst sich direkt laden
        "https://i.imgur.com/abc.png",
        "https://podcast.br.de/folge.mp3",
    ] {
        assert_eq!(velo_links::classify(u), Kind::Direct, "{u}");
    }
    for u in ["https://example.com/v1.234", "https://example.com/Serie.S01", "https://example.com/artikel.2024"] {
        assert_eq!(velo_links::classify(u), Kind::Page, "{u}");
    }
}

/// Name aus Adressen, bei denen die Datei nicht der letzte Pfadteil ist.
#[test]
fn dateiname_in_hoster_adressen() {
    for (u, want) in [
        ("https://h.example/file/k3y/Setup.zip/file", "Setup.zip"),
        ("https://h.example/projekt/a.tar.gz/download", "a.tar.gz"),
        ("https://h.example/file/k3y/Film.part01.rar.html", "Film.part01.rar"),
        ("https://h.example/download.php?id=5&file=Film.part2.rar", "Film.part2.rar"),
        ("https://h.example/dl.php?f=ordner%2FB%C3%BCcher.zip", "Bücher.zip"),
        ("https://h.example/hilfe/index.html", "index.html"),
        ("https://h.example/a.zip?mirror=b.zip", "a.zip"),
    ] {
        assert_eq!(grab(u)[0].name.as_deref(), Some(want), "{u}");
    }
}

#[test]
fn mehrteilige_archive_aller_arten() {
    let p = |input: &str| -> Vec<(String, usize)> {
        packages(&grab(input)).into_iter().map(|p| (p.name, p.members.len())).collect()
    };
    let e = |n: &str, z: usize| (n.to_string(), z);
    assert_eq!(p("https://h.com/a.z01 https://h.com/a.z02 https://h.com/a.zip"), [e("a", 3)]);
    assert_eq!(p("https://h.com/a.zip https://h.com/a.z01"), [e("a", 2)]);
    assert_eq!(p("https://h.com/a.zip https://h.com/a.rar"), [e("a.zip", 1), e("a", 1)]);
    assert_eq!(p("https://h.com/S.part01.exe https://h.com/S.part02.rar"), [e("S", 2)]);
    assert_eq!(p("https://h.com/Film.part1.rar https://h.com/film.PART2.RAR"), [e("Film", 2)]);
    assert_eq!(p("https://h.com/S.7z.001 https://h.com/S.7z.010 https://h.com/S.7z.123"), [e("S", 3)]);
    assert_eq!(p("https://h.com/f/1/F.part1.rar.html https://h.com/f/2/F.part2.rar.html"), [e("F", 2)]);
    // gleicher Name auf zwei Seiten: zwei Pakete
    assert_eq!(p("https://h.com/F.part1.rar https://i.com/F.part1.rar"), [e("F", 1), e("F", 1)]);
}

#[test]
fn nummer_des_archivteils() {
    for (name, n) in [
        ("Film.part61.rar", Some(61)),
        ("film.PART061.RAR", Some(61)),
        ("Film.part61 (1).rar", Some(61)),
        ("Film.part61.rar.html", Some(61)),
        ("a.part1.b.part2.rar", Some(2)),
        ("Film.r07", Some(7)),
        ("Film.z13", Some(13)),
        ("Film.7z.013", Some(13)),
        ("Film.rar", None),
        ("Film.part.rar", None),
        ("Urlaub 2024.zip", None),
        ("v1.234.zip", None),
        ("download", None),
    ] {
        assert_eq!(part_number(name), n, "{name}");
    }
    assert!(other_number("Film.part61.rar", "Anders.part60.rar") && other_number("Folge 3.mkv", "Folge 4.mkv"));
    assert!(!other_number("Film.part1.rar", "Film.part01.rar") && !other_number("123.zip", "987.zip"));
}

/// Grosse Texte duerfen die Oberflaeche nicht blockieren.
#[test]
fn viele_links_bleiben_schnell() {
    let text: String = (0..40_000).map(|i| format!("https://h.com/d{i}/Datei{i}.zip\n")).collect();
    let t = std::time::Instant::now();
    let links = grab(&text);
    assert_eq!(packages(&links).len(), 40_000);
    let klammern = format!("https://h.com/a.zip{}", ")".repeat(200_000));
    assert_eq!(urls(&klammern), ["https://h.com/a.zip"]);
    assert!(t.elapsed() < std::time::Duration::from_secs(10), "{:?}", t.elapsed());
}
