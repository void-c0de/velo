use aes::Aes128;
use axum::extract::{DefaultBodyLimit, Form, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Router, middleware};
use base64::{Engine, engine::general_purpose::STANDARD};
use cbc::cipher::{BlockDecryptMut, KeyIvInit, block_padding::NoPadding};
use regex::Regex;
use serde::Deserialize;
use std::net::Ipv4Addr;
use std::sync::{Arc, LazyLock};

/// Bekommt die Links oder den Grund, warum Velo sie nicht annimmt.
type Empfaenger = Arc<dyn Fn(Result<String, String>) -> bool + Send + Sync>;

/// Grenzen gegen aufdringliche Seiten. Wird eine erreicht, sagt Velo das, statt zu kuerzen.
const MAX_LINKS: usize = 200;
const MAX_WAITING: usize = 8;
const MAX_KB: usize = 128;

/// Stellt ein Paket mit `links` Links an, bis der Nutzer es bestaetigt.
pub fn enqueue<T>(queue: &mut Vec<T>, links: usize, batch: T) -> Result<(), String> {
    if links == 0 {
        return Err("Click’n’Load: keine Links gefunden.".into());
    }
    if links > MAX_LINKS {
        return Err(format!("Click’n’Load: {links} Links auf einmal sind zu viele, erlaubt sind {MAX_LINKS}. Kopiere die Links und füge sie mit Strg+V in Velo ein."));
    }
    if queue.len() >= MAX_WAITING {
        return Err(format!("Click’n’Load: Es warten schon {MAX_WAITING} Pakete. Beantworte erst die offenen Fragen und versuche es dann noch einmal."));
    }
    queue.push(batch);
    Ok(())
}

#[derive(Deserialize)]
struct Links {
    urls: String,
}

#[derive(Deserialize)]
struct Container {
    jk: String,
    crypted: String,
}

fn parse_key(script: &str) -> Option<[u8; 16]> {
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\A\s*function\s+f\s*\(\s*\)\s*\{\s*return\s*("[0-9a-fA-F]{32}"|'[0-9a-fA-F]{32}')\s*;?\s*\}\s*;?\s*\z"#)
            .expect("statischer Click’n’Load-Ausdruck")
    });
    let text = KEY.captures(script)?.get(1)?.as_str();
    let mut key = [0; 16];
    for (index, byte) in key.iter_mut().enumerate() {
        let start = 1 + index * 2;
        *byte = u8::from_str_radix(&text[start..start + 2], 16).ok()?;
    }
    Some(key)
}

fn decode(container: Container) -> Option<String> {
    let key = parse_key(&container.jk)?;
    let mut bytes = STANDARD.decode(container.crypted.replace(' ', "+")).ok()?;
    let plain = cbc::Decryptor::<Aes128>::new(&key.into(), &key.into())
        .decrypt_padded_mut::<NoPadding>(&mut bytes)
        .ok()?;
    let plain = match plain.last().copied() {
        Some(0) => &plain[..=plain.iter().rposition(|b| *b != 0)?],
        Some(n @ 1..=16) if plain.ends_with(&vec![n; n as usize]) => {
            &plain[..plain.len() - n as usize]
        }
        _ => plain,
    };
    String::from_utf8(plain.to_vec()).ok()
}

fn uebergeben(empfaenger: &Empfaenger, links: String) -> Response {
    if links.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, "failed").into_response();
    }
    if empfaenger(Ok(links)) {
        "success".into_response()
    } else {
        (StatusCode::BAD_REQUEST, "failed").into_response()
    }
}

fn router(empfaenger: impl Fn(Result<String, String>) -> bool + Send + Sync + 'static) -> Router {
    let empfaenger: Empfaenger = Arc::new(empfaenger);
    let zu_gross = Arc::clone(&empfaenger);
    Router::new()
        .route("/flash", get(|| async { "JDownloader" }))
        .route("/flash/", get(|| async { "JDownloader" }))
        .route(
            "/jdcheck.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/javascript")],
                    "jdownloader=true;",
                )
            }),
        )
        .route(
            "/flash/add",
            post(
                |State(send): State<Empfaenger>, Form(form): Form<Links>| async move {
                    uebergeben(&send, form.urls)
                },
            ),
        )
        .route(
            "/flash/addcrypted2",
            post(
                |State(send): State<Empfaenger>, Form(form): Form<Container>| async move {
                    match decode(form) {
                        Some(links) => uebergeben(&send, links),
                        None => (StatusCode::BAD_REQUEST, "failed").into_response(),
                    }
                },
            ),
        )
        .layer(DefaultBodyLimit::max(MAX_KB * 1024))
        .layer(middleware::map_response(move |r: Response| {
            if r.status() == StatusCode::PAYLOAD_TOO_LARGE {
                zu_gross(Err(format!("Click’n’Load: Das Paket ist größer als {MAX_KB} KB. Kopiere die Links und füge sie mit Strg+V in Velo ein.")));
            }
            std::future::ready(r)
        }))
        .layer(middleware::from_fn(
            |req: axum::extract::Request, next: middleware::Next| async move {
                let headers: &HeaderMap = req.headers();
                if !matches!(
                    headers.get(header::HOST).and_then(|v| v.to_str().ok()),
                    Some("127.0.0.1:9666" | "localhost:9666")
                ) {
                    return StatusCode::FORBIDDEN.into_response();
                }
                next.run(req).await
            },
        ))
        .with_state(empfaenger)
}

pub async fn serve(
    empfaenger: impl Fn(Result<String, String>) -> bool + Send + Sync + 'static,
) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 9666)).await?;
    axum::serve(listener, router(empfaenger)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::{Arc, Mutex};
    use tower::ServiceExt;

    #[test]
    fn akzeptiert_nur_einen_statischen_schluessel() {
        let key = "31323334353637383930393837363534";
        assert!(parse_key(&format!("function f() {{ return '{key}'; }}")).is_some());
        assert!(parse_key(&format!("function f() {{ return '{key}'; }} f();")).is_none());
    }

    #[test]
    fn grenzen_werden_gemeldet_statt_still_abgelehnt() {
        let mut queue = Vec::new();
        assert!(enqueue(&mut queue, 0, ()).is_err());
        let e = enqueue(&mut queue, MAX_LINKS + 1, ()).unwrap_err();
        assert!(e.contains("201") && e.contains("200"), "{e}");
        assert!(queue.is_empty());
        for _ in 0..MAX_WAITING {
            enqueue(&mut queue, MAX_LINKS, ()).unwrap();
        }
        let e = enqueue(&mut queue, 1, ()).unwrap_err();
        assert!(e.contains("8 Pakete"), "{e}");
        assert_eq!(queue.len(), MAX_WAITING);
    }

    #[tokio::test]
    async fn zu_grosses_paket_wird_gemeldet() {
        let gemeldet = Arc::new(Mutex::new(Vec::new()));
        let recorder = Arc::clone(&gemeldet);
        let app = router(move |links| {
            recorder.lock().unwrap().push(links);
            false
        });
        let anfrage = |uri: &str, host: &str| {
            Request::post(uri)
                .header("host", host)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(format!("jk=x&crypted=x&urls={}", "a".repeat(MAX_KB * 1024))))
                .unwrap()
        };
        for uri in ["/flash/add", "/flash/addcrypted2"] {
            let antwort = app.clone().oneshot(anfrage(uri, "127.0.0.1:9666")).await.unwrap();
            assert_eq!(antwort.status(), StatusCode::PAYLOAD_TOO_LARGE);
            let links = gemeldet.lock().unwrap().pop().expect("keine Meldung");
            assert!(links.unwrap_err().contains("128 KB"));
        }
        app.oneshot(anfrage("/flash/add", "boese.example")).await.unwrap();
        assert!(gemeldet.lock().unwrap().is_empty(), "fremder Host bekommt keine Meldung");
    }

    #[test]
    fn liest_einen_standardcontainer() {
        let payload = Container {
            jk: "function f(){ return '31323334353637383930393837363534'; }".into(),
            crypted: "e3MdrHehm+i4qo4co7LDdvlz/9xmbkXIslfmp1l2wRc=".into(),
        };
        assert_eq!(
            decode(payload).as_deref(),
            Some("https://example.org/datei.zip\r\n")
        );
    }

    #[tokio::test]
    #[ignore = "benötigt einen freien lokalen Port 9666"]
    async fn empfaengt_das_offizielle_beispiel_auf_port_9666() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpStream;
        use tokio::time::{Duration, sleep, timeout};

        let empfangen = Arc::new(Mutex::new(Vec::new()));
        let recorder = Arc::clone(&empfangen);
        let server = tokio::spawn(serve(move |links| {
            recorder.lock().unwrap().push(links.unwrap());
            true
        }));
        let mut client = timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(stream) = TcpStream::connect((Ipv4Addr::LOCALHOST, 9666)).await {
                    break stream;
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        // Formular aus der offiziellen Click’n’Load-2-Dokumentation.
        let body = concat!(
            "jk=function+f%28%29%7B+return+%2731323334353637383930393837363534%27%3B%7D",
            "&crypted=DRurBGEf2ntP7Z0WDkMP8e1ZeK7PswJGeBHCg4zEYXZSE3Qqxsbi5EF1KosgkKQ9SL8qOOUAI%2BeDPFypAtQS9A%3D%3D"
        );
        let request = format!(
            "POST /flash/addcrypted2 HTTP/1.1\r\nHost: 127.0.0.1:9666\r\nConnection: close\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        client.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        timeout(Duration::from_secs(3), client.read_to_string(&mut response))
            .await
            .unwrap()
            .unwrap();
        server.abort();
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.ends_with("success"), "{response}");
        let links = empfangen.lock().unwrap();
        assert_eq!(
            *links,
            ["http://rapidshare.com/files/285626259/jDownloader.dmg"]
        );
    }

    #[tokio::test]
    async fn browser_erkennt_velo_und_uebergibt_links() {
        let empfangen = Arc::new(Mutex::new(Vec::new()));
        let recorder = Arc::clone(&empfangen);
        let app = router(move |links| {
            recorder.lock().unwrap().push(links.unwrap());
            true
        });
        let antwort = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/flash/")
                    .header("host", "127.0.0.1:9666")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(antwort.status(), StatusCode::OK);
        let antwort = app
            .oneshot(
                Request::post("/flash/add")
                    .header("host", "127.0.0.1:9666")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from("urls=https%3A%2F%2Fexample.org%2Fdatei.zip"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(antwort.status(), StatusCode::OK);
        assert_eq!(
            *empfangen.lock().unwrap(),
            ["https://example.org/datei.zip"]
        );
    }
}
