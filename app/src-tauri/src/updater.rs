use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use tauri_plugin_updater::UpdaterExt;
use tokio::sync::Mutex;
use velo_core::{Access, Manager};
use velo_engine::reqwest::{
    Client, IntoUrl, RequestBuilder, Response, StatusCode, Url, header,
};

use crate::waiting::adapters;
use crate::{AppState, Res, err};

const RELEASES: &str = "https://api.github.com/repos/void-c0de/velo/releases";
const METADATA_LIMIT: usize = 1024 * 1024;
const SIGNATURE_LIMIT: usize = 8 * 1024;
const INSTALLER_LIMIT: usize = 128 * 1024 * 1024;
const JSON: &str = "application/vnd.github+json";
const UNAVAILABLE: &str =
    "Zurzeit sind keine Updates abrufbar. Velo versucht es später noch einmal.";
const OFFLINE: &str =
    "Die gewählte Netzwerkschnittstelle ist nicht verbunden. Updates sind so lange gesperrt.";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    state: String,
}

struct Assets {
    version: Version,
    installer: u64,
    signature: u64,
}

impl Release {
    fn newer_than(&self, current: &Version, architecture: &str) -> Res<Option<Assets>> {
        let version = Version::parse(self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name))
            .map_err(|_| "Der GitHub-Release hat keine gültige Versionsnummer.")?;
        if !version.pre.is_empty() || !version.build.is_empty() || &version <= current {
            return Ok(None);
        }
        let name = format!("Velo_{version}_{architecture}-setup.exe");
        let uploaded = |name| {
            self.assets
                .iter()
                .find(|asset| asset.name == name && asset.state == "uploaded" && asset.id > 0)
                .map(|asset| asset.id)
        };
        let installer =
            uploaded(name.as_str()).ok_or("Im GitHub-Release fehlt der Velo-Installer.")?;
        let signature = uploaded(format!("{name}.sig").as_str())
            .ok_or("Im GitHub-Release fehlt die Update-Signatur.")?;
        Ok(Some(Assets {
            version,
            installer,
            signature,
        }))
    }
}

fn asset_url(id: u64) -> String {
    format!("{RELEASES}/assets/{id}")
}

fn allowed_asset_redirect(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-production-release-asset-2e65be.s3.amazonaws.com"
            )
        )
}

/// Zugangstoken der GitHub CLI. Nur noetig, solange das Repo privat ist.
enum Login {
    /// `offline`: Auch `gh` darf nicht ins Netz, denn es laesst sich nicht an das VPN binden.
    Gh { offline: bool },
    #[cfg(test)]
    Fixed(Option<&'static str>),
}

impl Login {
    /// `None`: `gh` fehlt, ist nicht angemeldet oder antwortet nicht.
    async fn token(self) -> Option<header::HeaderValue> {
        let token = match self {
            Self::Gh { offline } => gh_token(offline).await?,
            #[cfg(test)]
            Self::Fixed(token) => token?.to_string(),
        };
        let mut value = header::HeaderValue::from_str(&format!("Bearer {token}")).ok()?;
        value.set_sensitive(true);
        Some(value)
    }
}

async fn gh_token(offline: bool) -> Option<String> {
    let gh = PathBuf::from(std::env::var_os("ProgramFiles")?)
        .join("GitHub CLI")
        .join("gh.exe");
    if !gh.is_absolute() || !gh.is_file() {
        return None;
    }
    let output = tokio::time::timeout(Duration::from_secs(8), gh_command(&gh, offline).output())
        .await
        .ok()?
        .ok()?;
    let token = std::str::from_utf8(&output.stdout).ok()?.trim();
    (output.status.success() && !token.is_empty()).then(|| token.to_string())
}

/// `gh auth token` liest nur den gespeicherten Token. Nebenbei will `gh` aber Nutzungsdaten
/// senden, nach eigenen Updates suchen und nach einem Versionssprung das Konto abfragen.
fn gh_command(gh: &Path, offline: bool) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(gh);
    command
        .args(["auth", "token", "--hostname", "github.com"])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_TELEMETRY", "false")
        .env("DO_NOT_TRACK", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1")
        .kill_on_drop(true);
    if offline {
        // Ein Proxy, den es nicht gibt: keine Verbindung und keine Namensabfrage
        for name in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
            command.env(name, "http://127.0.0.1:9");
        }
        command.env("NO_PROXY", "");
    }
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

/// Zugang ueber die gewaehlte Schnittstelle. Fehlt sie, geht nichts hinaus.
async fn network(mgr: &Manager) -> Res<Access> {
    let mgr = mgr.clone();
    adapters(move || mgr.access())
        .await?
        .map_err(|error| match error {
            velo_core::Error::Network(_) => OFFLINE.into(),
            error => err(error),
        })
}

struct Github {
    client: Client,
    releases: String,
    /// Dorthin darf GitHub fuer die Dateien weiterleiten
    storage: fn(&Url) -> bool,
    /// Noch nicht gefragt
    login: Option<Login>,
    authorization: Option<header::HeaderValue>,
}

impl Github {
    fn new(net: &Access) -> Self {
        Self {
            client: net.client().clone(),
            releases: RELEASES.into(),
            storage: allowed_asset_redirect,
            login: Some(Login::Gh {
                offline: net.bound(),
            }),
            authorization: None,
        }
    }

    /// Zuerst ohne Anmeldung. Erst wenn GitHub ablehnt, mit dem Token der GitHub CLI.
    async fn request(&mut self, path: &str, accept: &'static str) -> Res<Response> {
        let response = self.send(path, accept).await?;
        let denied = matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        );
        if !denied {
            return Ok(response);
        }
        // Nur einmal fragen
        let Some(login) = self.login.take() else {
            return Ok(response);
        };
        self.authorization = login.token().await;
        if self.authorization.is_none() {
            return Ok(response);
        }
        let retried = self.send(path, accept).await?;
        if retried.status() == StatusCode::UNAUTHORIZED {
            // Token abgelaufen: Er sagt weniger als die Antwort ohne ihn
            self.authorization = None;
            return Ok(response);
        }
        Ok(retried)
    }

    async fn send(&self, path: &str, accept: &'static str) -> Res<Response> {
        let mut request = get(&self.client, format!("{}{path}", self.releases));
        if let Some(authorization) = &self.authorization {
            request = request.header(header::AUTHORIZATION, authorization.clone());
        }
        request
            .header(header::ACCEPT, accept)
            .send()
            .await
            .map_err(|_| "GitHub konnte nicht erreicht werden.".into())
    }

    async fn latest(&mut self) -> Res<Option<Release>> {
        let response = self.request("/latest", JSON).await?;
        if response.status() == StatusCode::NOT_FOUND {
            // Auch fehlende Rechte meldet GitHub mit 404. Ist die Liste lesbar, gibt es nur
            // noch keinen Release.
            let list = self.request("?per_page=1", JSON).await?;
            check_status(&list)?;
            return Ok(None);
        }
        let bytes = read_response(response, METADATA_LIMIT).await?;
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| "Die GitHub-Release-Daten sind ungültig.".into())
    }

    async fn asset(&mut self, id: u64, limit: usize) -> Res<Vec<u8>> {
        let response = self
            .request(&format!("/assets/{id}"), "application/octet-stream")
            .await?;
        if response.status().is_redirection() {
            let url = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| Url::parse(value).ok())
                .filter(self.storage)
                .ok_or("GitHub hat keine gültige Download-Adresse geliefert.")?;
            // Die signierte Objekt-URL braucht keinen GitHub-Token.
            let payload = get(&self.client, url)
                .send()
                .await
                .map_err(|_| "Die Update-Datei konnte nicht von GitHub geladen werden.")?;
            return read_response(payload, limit).await;
        }
        read_response(response, limit).await
    }
}

/// Der Client folgt keinen Weiterleitungen: Der Token bleibt bei GitHub.
fn get(client: &Client, url: impl IntoUrl) -> RequestBuilder {
    client
        .get(url)
        .header(header::USER_AGENT, "Velo-Updater")
        .timeout(Duration::from_secs(90))
}

fn check_status(response: &Response) -> Res<()> {
    if response.status() == StatusCode::OK {
        return Ok(());
    }
    if let Some(message) = rate_limit(response) {
        return Err(message);
    }
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
            Err(UNAVAILABLE.into())
        }
        status => Err(format!("GitHub antwortet mit HTTP {status}.")),
    }
}

/// Zu viele Anfragen? Ueber ein VPN teilen sich viele Nutzer das Limit einer Adresse.
fn rate_limit(response: &Response) -> Option<String> {
    let number = |name: &str| -> Option<u64> {
        response.headers().get(name)?.to_str().ok()?.trim().parse().ok()
    };
    let used_up = || {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let reset = number("x-ratelimit-reset")?;
        (number("x-ratelimit-remaining")? == 0).then(|| reset.saturating_sub(now))
    };
    let wait = number("retry-after").or_else(used_up);
    match (response.status(), wait) {
        (StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS, Some(seconds)) => {
            let minutes = seconds.div_ceil(60).max(1);
            Some(format!("GitHub begrenzt gerade die Anfragen. Bitte in etwa {minutes} min noch einmal versuchen."))
        }
        (StatusCode::TOO_MANY_REQUESTS, None) => {
            Some("GitHub begrenzt gerade die Anfragen. Bitte später noch einmal versuchen.".into())
        }
        _ => None,
    }
}

async fn read_response(mut response: Response, limit: usize) -> Res<Vec<u8>> {
    check_status(&response)?;
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err("Die Update-Datei überschreitet das Größenlimit.".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Der Update-Download wurde unterbrochen.")?
    {
        if chunk.len() > limit - bytes.len() {
            return Err("Die Update-Datei überschreitet das Größenlimit.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[derive(Default)]
pub struct UpdateState(Mutex<Option<Assets>>);

#[derive(Serialize)]
pub struct UpdateStatus {
    current: String,
    available: Option<String>,
}

/// Sucht eine neuere Version, samt Namensaufloesung nur ueber die gewaehlte Schnittstelle.
async fn find(
    mgr: &Manager,
    open: impl FnOnce(&Access) -> Github,
    current: &Version,
    architecture: &str,
) -> Res<Option<Assets>> {
    let net = network(mgr).await?;
    let mut github = open(&net);
    match net.run(github.latest()).await.map_err(err)?? {
        Some(release) => release.newer_than(current, architecture),
        None => Ok(None),
    }
}

/// Laedt Signatur und Installer, ebenfalls nur ueber die gewaehlte Schnittstelle.
async fn fetch(
    mgr: &Manager,
    open: impl FnOnce(&Access) -> Github,
    assets: &Assets,
) -> Res<(Vec<u8>, Vec<u8>)> {
    let net = network(mgr).await?;
    let mut github = open(&net);
    let work = async {
        let signature = github.asset(assets.signature, SIGNATURE_LIMIT).await?;
        let installer = github.asset(assets.installer, INSTALLER_LIMIT).await?;
        Ok((signature, installer))
    };
    net.run(work).await.map_err(err)?
}

#[tauri::command]
pub async fn check_for_update(
    app: AppHandle,
    state: State<'_, UpdateState>,
    downloads: State<'_, AppState>,
) -> Res<UpdateStatus> {
    let mut pending = state
        .0
        .try_lock()
        .map_err(|_| "Ein Update-Vorgang läuft bereits.")?;
    let current = &app.package_info().version;
    let architecture = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => return Err("Für diese Architektur gibt es keine Velo-Updates.".into()),
    };
    // Scheitert die Suche, bleibt ein schon gefundenes Update installierbar
    *pending = find(&downloads.mgr, Github::new, current, architecture).await?;
    Ok(UpdateStatus {
        current: current.to_string(),
        available: pending.as_ref().map(|assets| assets.version.to_string()),
    })
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, UpdateState>,
    downloads: State<'_, AppState>,
    archives: State<'_, crate::archive_queue::Queue>,
    version: String,
) -> Res<()> {
    let pending = state
        .0
        .try_lock()
        .map_err(|_| "Ein Update-Vorgang läuft bereits.")?;
    let assets = pending
        .as_ref()
        .filter(|assets| assets.version.to_string() == version)
        .ok_or("Bitte zuerst erneut nach Updates suchen.")?;
    let (signature, bytes) = fetch(&downloads.mgr, Github::new, assets).await?;
    let signature =
        std::str::from_utf8(&signature).map_err(|_| "Die Update-Signatur ist ungültig.")?;
    let handle = app.clone();
    let update = app
        .updater_builder()
        .restart_after_install(true)
        // Ersetzt die Vorgabe des Updaters. Er beendet Velo danach hart, ohne `RunEvent::Exit`.
        .on_before_exit(move || {
            handle.cleanup_before_exit();
            crate::logbook::finish();
        })
        .build()
        .map_err(err)?
        .restore_update(serde_json::json!({
            "version": version,
            "url": asset_url(assets.installer),
            "signature": signature.trim(),
        }))
        .map_err(err)?
        .ok_or("Die angebotene Velo-Version ist nicht neuer als die installierte Version.")?;
    update
        .verify(&bytes)
        .map_err(|_| "Die Update-Signatur oder die signierte Version ist ungültig.")?;
    // 7-Zip liefe sonst weiter und sperrte 7z.exe, die der Installer ersetzt. Scheitert er, geht es weiter.
    let _held = archives.halt(&downloads.mgr, Duration::from_secs(10)).await;
    downloads.mgr.checkpoint_all().await;
    update.install(bytes).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Der Updater beendet Velo selbst, ohne `RunEvent::Exit`. Ausfuehren laesst sich das im Test nicht.
    #[test]
    fn beendet_vor_dem_installieren_das_protokoll() {
        let code = include_str!("updater.rs").split("mod tests {").next().unwrap();
        let hook = code.split(".on_before_exit(").nth(1).expect("Aktion vor dem Beenden");
        let hook = &hook[..hook.find(".build()").unwrap()];
        assert!(hook.contains("cleanup_before_exit()") && hook.contains("logbook::finish()"), "{hook}");
    }

    /// Sonst liefe 7-Zip beim Installieren weiter. Der Waechter muss bis nach `install` leben.
    #[test]
    fn haelt_vor_dem_installieren_das_entpacken_an() {
        let code = include_str!("updater.rs").split("mod tests {").next().unwrap();
        let (before, _) = code.split_once("update.install(").expect("Installieren");
        let steps = before.split_once(".verify(").expect("Pruefen der Signatur").1;
        let held = steps.find("let _held = archives.halt(").expect("Entpacken anhalten");
        assert!(held < steps.find("checkpoint_all()").unwrap());
    }

    fn release(tag: &str, assets: serde_json::Value) -> Release {
        serde_json::from_value(json!({"tag_name": tag, "assets": assets})).unwrap()
    }

    #[test]
    fn waehlt_nur_passende_installationsdatei_und_signatur() {
        let r = release(
            "v0.2.0",
            json!([
                {"id": 41, "name": "Velo_0.2.0_x64-setup.exe", "state": "uploaded"},
                {"id": 42, "name": "Velo_0.2.0_x64-setup.exe.sig", "state": "uploaded"},
                {"id": 43, "name": "Velo_0.2.0_arm64-setup.exe", "state": "uploaded"},
            ]),
        );
        let assets = r
            .newer_than(&"0.1.0".parse().unwrap(), "x64")
            .unwrap()
            .unwrap();
        assert_eq!(assets.installer, 41);
        assert_eq!(assets.signature, 42);
        assert_eq!(assets.version.to_string(), "0.2.0");
        assert!(
            r.newer_than(&"0.2.0".parse().unwrap(), "x64")
                .unwrap()
                .is_none()
        );
        assert!(
            r.newer_than(&"0.3.0".parse().unwrap(), "x64")
                .unwrap()
                .is_none()
        );
        assert!(r.newer_than(&"0.1.0".parse().unwrap(), "arm64").is_err());
    }

    #[test]
    fn ignoriert_vorabversionen_und_ungueltige_releases() {
        assert!(
            release("v0.2.0-beta.1", json!([]))
                .newer_than(&"0.1.0".parse().unwrap(), "x64")
                .unwrap()
                .is_none()
        );
        assert!(
            release("install", json!([]))
                .newer_than(&"0.1.0".parse().unwrap(), "x64")
                .is_err()
        );
    }

    #[test]
    fn signatur_und_gebundene_version_werden_vor_installation_geprueft() {
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        context.config_mut().plugins.0.insert("updater".into(), json!({
            "pubkey": "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEFCQkIxNjUzMkQ4MkZGMEYKUldRUC80SXRVeGE3cXdxZWhXYWFxVDRKQ1NNNStEQ1FvSW1NVnl5MzVnQ1BjM04weURyMDBENGsK",
            "endpoints": ["https://api.github.com/repos/void-c0de/velo/releases/latest"],
            "requireSignedVersion": true,
        }));
        let app = tauri::test::mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(context)
            .unwrap();
        let updater = app.updater().unwrap();
        let update = |version| {
            updater.restore_update(json!({
            "url": asset_url(42),
            "version": version,
            "signature": "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVRUC80SXRVeGE3cS9aWEE2b040QjNuODlHMU5MRGVVaWFuVy82T2p5QnV0QUU4algyMkQySEMxNVhsQmRiNmdvc3hGUFJRWUVpMFdLM0xRVWVzYVNGTVBSaWpudXJkVFFZPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk3NjQxMjAzCWZpbGU6dXBkYXRlLmZpeHR1cmUJdmVyc2lvbjo5LjAuMApKSzk5RXk1OXgyUlVNZTZoLy9WN2Q3VURWcnJFc0M5SXY4NnZVa0pwOVlPZWREV0M4MFp2WTc3VWtyNG5QSjdiRStGK25OUkFjcHZTVXY3S2diblRCZz09Cg==",
        })).unwrap().unwrap()
        };
        assert!(update("9.0.0").verify(b"Velo Signaturtest").is_ok());
        assert!(update("9.0.0").verify(b"Manipulierte Datei").is_err());
        assert!(update("9.0.1").verify(b"Velo Signaturtest").is_err());
    }

    #[tokio::test]
    #[ignore = "benötigt Netz und bei privatem Repo GitHub CLI mit Leserechten"]
    async fn zugriff_auf_echte_releases() {
        let (_dir, mgr) = manager(None).await;
        find(&mgr, Github::new, &"0.0.1".parse().unwrap(), "x64")
            .await
            .unwrap();
    }

    // ---- Netz: nachgestelltes GitHub ----

    use axum::response::{IntoResponse, Response as Answer};
    use std::net::{IpAddr, SocketAddr};
    use std::sync::{Arc, Mutex as StdMutex};

    #[derive(Clone, Debug)]
    struct Seen {
        path: String,
        token: Option<String>,
        from: IpAddr,
    }
    type Log = Arc<StdMutex<Vec<Seen>>>;

    async fn serve(answer: impl Fn(&str, bool) -> Answer + Clone + Send + Sync + 'static) -> (String, Log) {
        use axum::extract::{ConnectInfo, Request};
        let log = Log::default();
        let seen = log.clone();
        let app = axum::Router::new().fallback(move |ConnectInfo(from): ConnectInfo<SocketAddr>, request: Request| {
            let path = request.uri().path_and_query().unwrap().to_string();
            let token = request.headers().get("authorization").map(|v| v.to_str().unwrap().to_string());
            let response = answer(&path, token.as_deref() == Some("Bearer geheim"));
            seen.lock().unwrap().push(Seen { path, token, from: from.ip() });
            async move { response }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
        });
        (base, log)
    }

    /// `adapter`: Adresse des gewaehlten VPN, `Some(None)`: gewaehlt, aber nicht verbunden
    async fn manager(adapter: Option<Option<&str>>) -> (tempfile::TempDir, Manager) {
        let dir = tempfile::tempdir().unwrap();
        let mut settings = velo_core::Settings::new(dir.path().into());
        settings.interface = adapter.map(|_| "vpn0".into());
        let mgr = Manager::open(&dir.path().join("velo.db"), settings).unwrap();
        let ip: Option<IpAddr> = adapter.flatten().map(|ip| ip.parse().unwrap());
        mgr.set_resolver(move |_| ip);
        mgr.check_network().await;
        (dir, mgr)
    }

    fn github(net: &Access, base: &str, login: Option<&'static str>) -> Github {
        Github {
            releases: base.into(),
            storage: |url| url.path().starts_with("/erlaubt/"),
            login: Some(Login::Fixed(login)),
            ..Github::new(net)
        }
    }

    fn release_9() -> Answer {
        let file = |id, name: &str| json!({"id": id, "name": name, "state": "uploaded"});
        let assets = [file(1, "Velo_9.0.0_x64-setup.exe"), file(2, "Velo_9.0.0_x64-setup.exe.sig")];
        axum::Json(json!({"tag_name": "v9.0.0", "assets": assets})).into_response()
    }

    fn status(code: u16) -> Answer {
        axum::http::StatusCode::from_u16(code).unwrap().into_response()
    }

    async fn search(mgr: &Manager, base: &str, login: Option<&'static str>) -> Res<Option<String>> {
        let found = find(mgr, |net| github(net, base, login), &"0.1.0".parse().unwrap(), "x64").await;
        found.map(|assets| assets.map(|a| a.version.to_string()))
    }

    const FOUND: Assets = Assets { version: Version::new(9, 0, 0), installer: 1, signature: 2 };

    async fn load(mgr: &Manager, base: &str, login: Option<&'static str>) -> Res<(Vec<u8>, Vec<u8>)> {
        fetch(mgr, |net| github(net, base, login), &FOUND).await
    }

    #[tokio::test]
    async fn oeffentliches_repo_braucht_keine_anmeldung() {
        let (_dir, mgr) = manager(None).await;
        let (base, log) = serve(|path, _| if path == "/latest" { release_9() } else { path.to_string().into_response() }).await;
        assert_eq!(search(&mgr, &base, Some("geheim")).await, Ok(Some("9.0.0".into())));
        assert_eq!(load(&mgr, &base, Some("geheim")).await, Ok((b"/assets/2".into(), b"/assets/1".into())));
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 3);
        assert!(log.iter().all(|seen| seen.token.is_none()), "Token ohne Not geschickt: {log:?}");
    }

    #[tokio::test]
    async fn privates_repo_mit_token_und_token_nur_fuer_github() {
        let (_dir, mgr) = manager(None).await;
        let (storage, foreign) = serve(|path, _| path.to_string().into_response()).await;
        let (base, log) = serve(move |path, known| match path {
            _ if !known => status(404),
            "/latest" => release_9(),
            path => {
                let to = format!("{storage}/erlaubt{path}");
                (axum::http::StatusCode::FOUND, [("location", to)]).into_response()
            }
        })
        .await;
        assert_eq!(search(&mgr, &base, Some("geheim")).await, Ok(Some("9.0.0".into())));
        let files = load(&mgr, &base, Some("geheim")).await.unwrap();
        assert_eq!(files, (b"/erlaubt/assets/2".into(), b"/erlaubt/assets/1".into()));
        assert!(log.lock().unwrap()[0].token.is_none(), "zuerst ohne Anmeldung");
        let foreign = foreign.lock().unwrap();
        assert_eq!(foreign.len(), 2);
        assert!(foreign.iter().all(|seen| seen.token.is_none()), "Token an fremden Server: {foreign:?}");
    }

    #[tokio::test]
    async fn unbekannte_weiterleitung_wird_nicht_befolgt() {
        let (_dir, mgr) = manager(None).await;
        let (storage, foreign) = serve(|_, _| status(200)).await;
        let (base, _) = serve(move |_, _| (axum::http::StatusCode::FOUND, [("location", format!("{storage}/fremd"))]).into_response()).await;
        assert!(load(&mgr, &base, None).await.is_err());
        assert!(search(&mgr, &base, None).await.is_err());
        assert!(foreign.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn ohne_zugang_eine_ruhige_meldung() {
        let (_dir, mgr) = manager(None).await;
        for code in [401, 403, 404] {
            let (base, _) = serve(move |_, _| status(code)).await;
            for login in [None, Some("falsch")] {
                assert_eq!(search(&mgr, &base, login).await, Err(UNAVAILABLE.into()), "{code} {login:?}");
            }
        }
        assert!(!UNAVAILABLE.contains("gh") && !UNAVAILABLE.contains("GitHub"));
    }

    /// Ein abgelaufener Token darf das oeffentliche Repo nicht unerreichbar machen.
    #[tokio::test]
    async fn noch_kein_release_ist_kein_fehler() {
        let (_dir, mgr) = manager(None).await;
        for expired in [false, true] {
            let (base, _) = serve(move |path, known| match path {
                _ if known && expired => status(401),
                "/latest" => status(404),
                _ => axum::Json(json!([])).into_response(),
            })
            .await;
            assert_eq!(search(&mgr, &base, Some("geheim")).await, Ok(None));
        }
    }

    #[tokio::test]
    async fn anfragelimit_wird_verstaendlich_gemeldet() {
        let (_dir, mgr) = manager(None).await;
        let reset = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 595;
        let limited = move || {
            let mut answer = status(403);
            answer.headers_mut().insert("x-ratelimit-remaining", "0".parse().unwrap());
            answer.headers_mut().insert("x-ratelimit-reset", reset.into());
            answer
        };
        let (base, _) = serve(move |_, known| if known { release_9() } else { limited() }).await;
        let message = search(&mgr, &base, None).await.unwrap_err();
        assert!(message.contains("begrenzt") && message.contains("10 min"), "{message}");
        // Angemeldet gilt ein eigenes, hoeheres Limit
        assert_eq!(search(&mgr, &base, Some("geheim")).await, Ok(Some("9.0.0".into())));

        let (base, log) = serve(|_, _| status(429)).await;
        let message = search(&mgr, &base, Some("geheim")).await.unwrap_err();
        assert!(message.contains("begrenzt") && message.contains("später"), "{message}");
        assert_eq!(log.lock().unwrap().len(), 1, "nach 429 nicht nachhaken");
    }

    /// Kein Adapter: keine Anfrage, keine Namensabfrage, kein `gh`.
    #[tokio::test]
    async fn ohne_vpn_geht_nichts_hinaus() {
        let (_dir, mgr) = manager(Some(None)).await;
        let version = "0.1.0".parse().unwrap();
        let found = find(&mgr, |_| panic!("Zugang trotz Sperre"), &version, "x64").await;
        assert_eq!(found.err(), Some(OFFLINE.into()));
        let files = fetch(&mgr, |_| panic!("Zugang trotz Sperre"), &FOUND).await;
        assert_eq!(files, Err(OFFLINE.into()));
    }

    #[tokio::test]
    async fn suche_und_download_laufen_ueber_das_vpn() {
        let (_dir, mgr) = manager(Some(Some("127.0.0.2"))).await;
        let (storage, foreign) = serve(|_, _| "x".into_response()).await;
        let (base, log) = serve(move |path, known| match path {
            _ if !known => status(404),
            "/latest" => release_9(),
            _ => (axum::http::StatusCode::FOUND, [("location", format!("{storage}/erlaubt/a"))]).into_response(),
        })
        .await;
        search(&mgr, &base, Some("geheim")).await.unwrap();
        load(&mgr, &base, Some("geheim")).await.unwrap();
        for seen in log.lock().unwrap().iter().chain(foreign.lock().unwrap().iter()) {
            assert_eq!(seen.from, "127.0.0.2".parse::<IpAddr>().unwrap(), "am VPN vorbei: {seen:?}");
        }
        assert_eq!(log.lock().unwrap().iter().filter(|seen| seen.path.starts_with("/assets/")).count(), 3);
    }

    #[tokio::test]
    async fn update_bricht_ab_wenn_ein_vpn_gewaehlt_wird_oder_wegfaellt() {
        for chosen in [None, Some(Some("127.0.0.2"))] {
            let (_dir, mgr) = manager(chosen).await;
            // Antwort beginnt, hoert aber nie auf
            let (base, log) = serve(|_, _| {
                let body = futures_util::stream::iter([Ok::<_, std::io::Error>("x")]);
                let body = futures_util::StreamExt::chain(body, futures_util::stream::pending());
                axum::body::Body::from_stream(body).into_response()
            })
            .await;
            let running = load(&mgr, &base, None);
            let change = async {
                while log.lock().unwrap().is_empty() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                mgr.set_resolver(|_| None);
                let mut settings = mgr.settings();
                settings.interface = Some("vpn0".into());
                mgr.set_settings(settings).await.unwrap();
            };
            let both = async { tokio::join!(running, change).0 };
            let end = tokio::time::timeout(Duration::from_secs(5), both).await;
            assert!(end.expect("laeuft am VPN vorbei weiter").is_err());
        }
    }

    /// `gh` laesst sich nicht an das VPN binden: Es darf selbst gar nicht erst ins Netz.
    #[test]
    fn gh_bleibt_offline() {
        let env = |offline, name: &str| {
            let command = gh_command(Path::new("gh.exe"), offline);
            let value = command.as_std().get_envs().find(|(key, _)| *key == name)?.1?;
            Some(value.to_str().unwrap().to_string())
        };
        for offline in [false, true] {
            assert_eq!(env(offline, "GH_TELEMETRY").as_deref(), Some("false"));
            assert!(env(offline, "GH_NO_UPDATE_NOTIFIER").is_some());
        }
        assert_eq!(env(false, "HTTPS_PROXY"), None);
        for name in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
            assert_eq!(env(true, name).as_deref(), Some("http://127.0.0.1:9"));
        }
        assert_eq!(env(true, "NO_PROXY").as_deref(), Some(""));
    }

    #[test]
    #[ignore = "benötigt VELO_UPDATE_INSTALLER mit der gebauten NSIS-Datei"]
    fn gebaute_release_signatur_passt_zum_app_schluessel() {
        let installer = PathBuf::from(
            std::env::var_os("VELO_UPDATE_INSTALLER").expect("VELO_UPDATE_INSTALLER setzen"),
        );
        let signature = std::fs::read_to_string(installer.with_extension("exe.sig")).unwrap();
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        context
            .config_mut()
            .plugins
            .0
            .insert("updater".into(), config["plugins"]["updater"].clone());
        let app = tauri::test::mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(context)
            .unwrap();
        let current = config["version"].as_str().unwrap();
        let update = app
            .updater()
            .unwrap()
            .restore_update(json!({
                "version": current,
                "url": asset_url(42),
                "signature": signature.trim(),
            }))
            .unwrap()
            .unwrap();
        update.verify(&std::fs::read(installer).unwrap()).unwrap();
    }

    #[test]
    fn akzeptiert_nur_vorgesehene_github_asset_umleitungen() {
        for url in [
            "https://release-assets.githubusercontent.com/github-production-release-asset/a?ticket=1",
            "https://objects.githubusercontent.com/a",
        ] {
            assert!(allowed_asset_redirect(&url.parse().unwrap()), "{url}");
        }
        for url in [
            "http://release-assets.githubusercontent.com/a",
            "https://release-assets.githubusercontent.com.example.test/a",
            "https://release-assets.githubusercontent.com:8443/a",
            "https://benutzer@release-assets.githubusercontent.com/a",
            "https://example.test/a",
        ] {
            assert!(!allowed_asset_redirect(&url.parse().unwrap()), "{url}");
        }
        assert_eq!(
            asset_url(42),
            "https://api.github.com/repos/void-c0de/velo/releases/assets/42"
        );
    }
}
