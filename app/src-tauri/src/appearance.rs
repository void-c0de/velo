//! Aussehen des Fensters: Material von Windows, Ecken, hell oder dunkel, dazu das
//! Hintergrundbild des Schreibtischs, damit die Oberflaeche ihr Glas selbst malen kann.
//! Der Pfad des Bildes bleibt hier: Die Oberflaeche bekommt nur eine Kennung und die Bytes.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use tauri::ipc::Response;
use tauri::utils::config::WindowEffectsConfig;
use tauri::window::{Effect, EffectsBuilder};
use tauri::{Manager as _, State};
use velo_core::Manager;

use crate::waiting::blocking;
use crate::{AppState, Res};

#[cfg(windows)]
mod wallpaper;
#[cfg(windows)]
mod window;

const KEY: &str = "fenster-look";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Material {
    Mica,
    MicaAlt,
    Acrylic,
    /// Die Oberflaeche malt ihren Hintergrund selbst
    None,
}

impl Material {
    /// Wert von `Settings.window_effect`
    fn of(effect: &str) -> Self {
        match effect {
            "mica-alt" => Self::MicaAlt,
            "acrylic" => Self::Acrylic,
            _ => Self::Mica,
        }
    }

    fn effect(self) -> Option<Effect> {
        match self {
            Self::Mica => Some(Effect::Mica),
            Self::MicaAlt => Some(Effect::Tabbed),
            Self::Acrylic => Some(Effect::Acrylic),
            Self::None => None,
        }
    }
}

/// Was das Fenster selbst wissen muss, siehe `WindowLook` in blocks.ts
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowLook {
    material: Material,
    /// Eckenradius in CSS-Pixeln
    radius: f64,
    light: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Corner {
    Square,
    /// 4 px
    Small,
    /// 8 px, mehr rundet Windows nicht
    Round,
}

/// Was davon Windows uebernimmt
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    corner: Corner,
    /// Schatten und Rahmen von Windows. Beide sind hinter grossen Rundungen eckig, dann muessen sie weg.
    shadow: bool,
    /// Rundung, nach der sich die Oberflaeche richten muss
    radius: f64,
}

fn shape(look: &WindowLook, windows_rounds: bool) -> Shape {
    let wanted = look.radius.max(0.0);
    let by_windows = |corner, radius| Shape { corner, shadow: true, radius };
    let own = look.material == Material::None;
    if wanted < 1.0 || !own && !windows_rounds {
        by_windows(Corner::Square, 0.0)
    } else if own && (wanted > 8.0 || !windows_rounds) {
        Shape { corner: Corner::Square, shadow: false, radius: wanted }
    } else if wanted <= 5.0 {
        by_windows(Corner::Small, 4.0)
    } else {
        by_windows(Corner::Round, 8.0)
    }
}

/// Neuer Stand, wenn in den Einstellungen ein anderes Material gewaehlt wurde. Malt ein Theme selbst
/// oder bringt es sein eigenes Material mit, bleibt es dabei.
fn after_settings(look: &WindowLook, old: &str, new: &str) -> Option<WindowLook> {
    let follows = old != new && look.material == Material::of(old);
    follows.then(|| WindowLook { material: Material::of(new), ..look.clone() })
}

/// Look vom letzten Mal, sonst der gewohnte
fn first_look(saved: Option<&str>, effect: &str) -> WindowLook {
    saved
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| WindowLook { material: Material::of(effect), radius: 8.0, light: false })
}

/// Art eines Bildes, an den ersten Bytes erkannt
#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    Jpeg,
    Png,
    Gif,
    Bmp,
    Webp,
    Avif,
    Tiff,
    Heic,
}

impl Format {
    fn of(head: &[u8]) -> Option<Self> {
        Some(match head {
            [0xff, 0xd8, 0xff, ..] => Self::Jpeg,
            [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Self::Png,
            [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Self::Gif,
            // Vier Bytes hinter der Groesse sind immer 0, „BM“ allein traefe auch Texte
            [b'B', b'M', _, _, _, _, 0, 0, 0, 0, ..] => Self::Bmp,
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Self::Webp,
            [b'I', b'I', b'*', 0, ..] | [b'M', b'M', 0, b'*', ..] => Self::Tiff,
            [_, _, _, _, b'f', b't', b'y', b'p', a, b, c, d, ..] => match &[*a, *b, *c, *d] {
                b"avif" | b"avis" => Self::Avif,
                b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => Self::Heic,
                _ => return None,
            },
            _ => return None,
        })
    }

    /// Kann WebView2 das anzeigen?
    fn shown(self) -> bool {
        !matches!(self, Self::Tiff | Self::Heic)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Fit {
    Fill,
    /// Ganz zu sehen, mit Raendern
    #[serde(rename = "fit")]
    Inside,
    Stretch,
    Tile,
    Center,
    Span,
}

impl Fit {
    /// `WallpaperStyle` und `TileWallpaper` aus der Registry
    fn from_registry(style: &str, tile: &str) -> Self {
        match (style, tile) {
            ("0", "1") => Self::Tile,
            ("0", _) => Self::Center,
            ("2", _) => Self::Stretch,
            ("6", _) => Self::Inside,
            ("22", _) => Self::Span,
            _ => Self::Fill,
        }
    }

    /// `DESKTOP_WALLPAPER_POSITION`
    fn from_position(position: i32) -> Self {
        match position {
            0 => Self::Center,
            1 => Self::Tile,
            2 => Self::Stretch,
            3 => Self::Inside,
            5 => Self::Span,
            _ => Self::Fill,
        }
    }
}

/// COLORREF (0x00BBGGRR) als CSS-Farbe
fn css_color(color: u32) -> String {
    format!("#{:02x}{:02x}{:02x}", color & 0xff, color >> 8 & 0xff, color >> 16 & 0xff)
}

/// Kennung eines Bildes: aendert sich mit ihm und verraet den Pfad nicht
fn image_id(path: &Path, len: u64, changed: SystemTime) -> String {
    use sha2::Digest as _;
    let time = changed.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let hash = sha2::Sha256::digest(format!("{}|{len}|{time}", path.display()));
    hash.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Pfad des Originals aus `TranscodedImageCache`: 24 Byte Kopf, dann UTF-16 bis zur Null
fn cached_source(blob: &[u8]) -> Option<String> {
    let (pairs, _) = blob.get(24..)?.as_chunks::<2>();
    let text: Vec<u16> = pairs.iter().map(|b| u16::from_le_bytes(*b)).take_while(|c| *c != 0).collect();
    (!text.is_empty()).then(|| String::from_utf16_lossy(&text))
}

/// Adressen im Netz fasst Velo nie an: Antwortet der Server nicht, haengt sonst alles.
fn is_share(path: &str) -> bool {
    let path = path.replace('/', r"\");
    match path.strip_prefix(r"\\?\") {
        Some(long) => long.get(..4).is_some_and(|p| p.eq_ignore_ascii_case(r"UNC\")),
        None => path.starts_with(r"\\"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Point {
    x: i32,
    y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Area {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// Lage in echten Pixeln und Hintergrundbild, siehe `Backdrop` in blocks.ts
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Backdrop {
    window: Point,
    monitor: Area,
    image: Option<String>,
    fit: Fit,
    desktop: Area,
    color: String,
}

/// Aktueller Look und die Einstellung `window_effect`, die zuletzt galt
static LOOK: Mutex<Option<(WindowLook, String)>> = Mutex::new(None);

/// Eine vergiftete Sperre darf das Aussehen nicht lahmlegen, die Daten sind immer vollstaendig.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Vor dem ersten Zeigen des Fensters aufrufen (Haupt-Thread), dann blitzt nichts auf.
pub fn start(app: &tauri::AppHandle, mgr: &Manager) {
    #[cfg(windows)]
    if let Some(w) = app.get_webview_window("main") {
        window::remember(&w);
    }
    let effect = mgr.settings().window_effect;
    let look = first_look(mgr.note(KEY).ok().flatten().as_deref(), &effect);
    put_on(app, &look);
    *lock(&LOOK) = Some((look, effect));
}

/// Wendet den Look an und liefert die Rundung, nach der sich die Oberflaeche richten muss.
fn put_on(app: &tauri::AppHandle, look: &WindowLook) -> f64 {
    #[cfg(windows)]
    let rounds = window::windows_rounds();
    #[cfg(not(windows))]
    let rounds = false;
    let shape = shape(look, rounds);
    crate::window_effects::shape(shape.radius, shape.shadow);
    let (handle, look) = (app.clone(), look.clone());
    // Immer am Stueck im Haupt-Thread, sonst mischen sich zwei Looks
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = handle.get_webview_window("main") {
            dress(&w, &look, shape);
        }
    });
    shape.radius
}

fn dress(w: &tauri::WebviewWindow, look: &WindowLook, shape: Shape) {
    // Ueber Tauri, nicht direkt bei Windows: Sonst setzt es bei jeder Systemaenderung den alten Wert zurueck
    let _ = w.set_theme(Some(if look.light { tauri::Theme::Light } else { tauri::Theme::Dark }));
    let _ = match look.material.effect() {
        Some(e) => w.set_effects(EffectsBuilder::new().effect(e).build()),
        None => w.set_effects(None::<WindowEffectsConfig>),
    };
    let _ = w.set_shadow(shape.shadow);
    #[cfg(windows)]
    window::shape(w, shape);
}

/// Merkt sich den neuesten Stand. Laeuft im Hintergrund, die Datenbank kann gerade warten lassen.
fn save(mgr: Manager) {
    static TURN: Mutex<()> = Mutex::new(());
    tauri::async_runtime::spawn_blocking(move || {
        let _turn = lock(&TURN);
        let Some((look, _)) = lock(&LOOK).clone() else { return };
        if let Ok(text) = serde_json::to_string(&look)
            && let Err(e) = mgr.set_note(KEY, Some(&text))
        {
            crate::logbook::error("Aussehen", e.to_string());
        }
    });
}

/// Laeuft im Haupt-Thread, also in der Reihenfolge der Aufrufe.
#[tauri::command]
pub fn apply_look(app: tauri::AppHandle, s: State<AppState>, look: WindowLook) -> f64 {
    let mut now = lock(&LOOK);
    let radius = put_on(&app, &look);
    #[cfg(windows)]
    if look.material != Material::None {
        wallpaper::stop();
    }
    let effect = now.take().map_or_else(|| s.mgr.settings().window_effect, |(_, e)| e);
    *now = Some((look, effect));
    drop(now);
    save(s.mgr.clone());
    radius
}

/// Nach dem Speichern der Einstellungen
pub fn settings_changed(app: &tauri::AppHandle, mgr: &Manager, effect: &str) {
    let mut now = lock(&LOOK);
    let Some((look, old)) = now.as_mut() else { return };
    let next = after_settings(look, old, effect);
    *old = effect.to_owned();
    if let Some(next) = next {
        put_on(app, &next);
        *look = next;
        drop(now);
        save(mgr.clone());
    }
}

/// Schaltet `velo://backdrop` ein, bis `apply_look` wieder ein Material von Windows setzt.
#[tauri::command]
pub async fn backdrop(app: tauri::AppHandle) -> Res<Backdrop> {
    #[cfg(windows)]
    return blocking(move || wallpaper::follow(&app)).await?;
    #[cfg(not(windows))]
    {
        let _ = app;
        Err("Das Hintergrundbild gibt es nur unter Windows.".into())
    }
}

/// Bytes zu einer Kennung aus `Backdrop.image`, ohne Angabe das Bild am aktuellen Bildschirm
#[tauri::command]
pub async fn backdrop_image(image: Option<String>) -> Res<Response> {
    #[cfg(windows)]
    return blocking(move || wallpaper::bytes(image.as_deref()).map(Response::new)).await?;
    #[cfg(not(windows))]
    {
        let _ = image;
        Err("Das Hintergrundbild gibt es nur unter Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn look(material: Material, radius: f64) -> WindowLook {
        WindowLook { material, radius, light: false }
    }

    #[test]
    fn versteht_die_angaben_der_oberflaeche() {
        for (name, m) in [("mica", Material::Mica), ("mica-alt", Material::MicaAlt), ("acrylic", Material::Acrylic), ("none", Material::None)] {
            let l: WindowLook = serde_json::from_value(serde_json::json!({ "material": name, "radius": 18, "light": true })).unwrap();
            assert_eq!(l, WindowLook { material: m, radius: 18.0, light: true });
        }
        assert_eq!((Material::of("acrylic"), Material::of("mica-alt"), Material::of("mica"), Material::of("?")), (Material::Acrylic, Material::MicaAlt, Material::Mica, Material::Mica));
    }

    #[test]
    fn bis_8_rundet_windows_darueber_die_oberflaeche() {
        let s = |r| shape(&look(Material::None, r), true);
        assert_eq!(s(0.0), Shape { corner: Corner::Square, shadow: true, radius: 0.0 });
        assert_eq!(s(4.0), Shape { corner: Corner::Small, shadow: true, radius: 4.0 });
        assert_eq!(s(8.0), Shape { corner: Corner::Round, shadow: true, radius: 8.0 });
        // Sonst stuenden hinter der Rundung eckiger Schatten und Rahmen
        assert_eq!(s(9.0), Shape { corner: Corner::Square, shadow: false, radius: 9.0 });
        assert_eq!(s(26.0), Shape { corner: Corner::Square, shadow: false, radius: 26.0 });
        assert_eq!(s(-3.0).radius, 0.0);
    }

    #[test]
    fn fensterglas_wird_hoechstens_mit_8_gerundet() {
        // Das Glas fuellt das ganze Fenster, die Oberflaeche kann es nicht beschneiden
        for m in [Material::Mica, Material::MicaAlt, Material::Acrylic] {
            assert_eq!(shape(&look(m, 26.0), true), Shape { corner: Corner::Round, shadow: true, radius: 8.0 });
        }
    }

    #[test]
    fn ohne_rundung_von_windows_schneidet_die_oberflaeche_alles() {
        assert_eq!(shape(&look(Material::None, 8.0), false), Shape { corner: Corner::Square, shadow: false, radius: 8.0 });
        assert_eq!(shape(&look(Material::None, 0.0), false), Shape { corner: Corner::Square, shadow: true, radius: 0.0 });
        assert_eq!(shape(&look(Material::Acrylic, 8.0), false), Shape { corner: Corner::Square, shadow: true, radius: 0.0 });
    }

    #[test]
    fn einstellung_und_theme_ueberschreiben_sich_nicht() {
        let glass = look(Material::Acrylic, 8.0);
        assert_eq!(after_settings(&glass, "acrylic", "mica"), Some(look(Material::Mica, 8.0)));
        assert_eq!(after_settings(&glass, "acrylic", "acrylic"), None, "nichts geaendert");
        assert_eq!(after_settings(&look(Material::None, 26.0), "acrylic", "mica"), None, "Theme malt selbst");
        assert_eq!(after_settings(&look(Material::MicaAlt, 8.0), "acrylic", "mica"), None, "Theme hat eigenes Material");
    }

    #[test]
    fn start_nimmt_den_letzten_look_sonst_den_gewohnten() {
        let last = WindowLook { material: Material::None, radius: 26.0, light: true };
        assert_eq!(first_look(Some(&serde_json::to_string(&last).unwrap()), "acrylic"), last);
        for broken in [None, Some(""), Some("{}"), Some(r#"{"material":"neu","radius":1,"light":false}"#)] {
            assert_eq!(first_look(broken, "mica-alt"), look(Material::MicaAlt, 8.0));
        }
    }

    #[test]
    fn bildformat_steht_in_den_ersten_bytes() {
        let is = |head: &[u8], f, shown| {
            assert_eq!(Format::of(head), Some(f));
            assert_eq!(f.shown(), shown, "{f:?}");
        };
        is(b"\xff\xd8\xff\xe0", Format::Jpeg, true);
        is(b"\x89PNG\r\n\x1a\n", Format::Png, true);
        is(b"GIF89a", Format::Gif, true);
        is(b"BM\x36\x00\x00\x00\x00\x00\x00\x00", Format::Bmp, true);
        is(b"RIFF\x00\x00\x00\x00WEBPVP8 ", Format::Webp, true);
        is(b"\x00\x00\x00\x20ftypavif", Format::Avif, true);
        is(b"II*\x00", Format::Tiff, false);
        is(b"MM\x00*", Format::Tiff, false);
        is(b"\x00\x00\x00\x18ftypheic", Format::Heic, false);
        is(b"\x00\x00\x00\x18ftypmif1", Format::Heic, false);
        for other in [&b""[..], b"BM", b"MZ\x90\x00", b"%PDF-1.7", b"RIFF\x00\x00\x00\x00WAVEfmt ", b"\x00\x00\x00\x18ftypisom", b"<svg xmlns="] {
            assert_eq!(Format::of(other), None, "{other:?}");
        }
    }

    #[test]
    fn anpassung_aus_registry_und_windows() {
        let r = Fit::from_registry;
        assert_eq!([r("0", "0"), r("0", "1"), r("2", "0"), r("6", "0"), r("10", "0"), r("22", "0")], [Fit::Center, Fit::Tile, Fit::Stretch, Fit::Inside, Fit::Fill, Fit::Span]);
        assert_eq!(r("", ""), Fit::Fill);
        assert_eq!([0, 1, 2, 3, 4, 5].map(Fit::from_position), [Fit::Center, Fit::Tile, Fit::Stretch, Fit::Inside, Fit::Fill, Fit::Span]);
        let names = [Fit::Fill, Fit::Inside, Fit::Stretch, Fit::Tile, Fit::Center, Fit::Span].map(|f| serde_json::to_value(f).unwrap());
        assert_eq!(names, ["fill", "fit", "stretch", "tile", "center", "span"]);
    }

    #[test]
    fn farbe_steht_bei_windows_verkehrt_herum() {
        assert_eq!(css_color(0x00_30_20_01), "#012030");
    }

    #[test]
    fn kennung_aendert_sich_mit_dem_bild_und_verraet_nichts() {
        let t = UNIX_EPOCH + Duration::from_secs(5);
        let id = image_id(Path::new(r"C:\Bilder\geheim.jpg"), 10, t);
        assert_eq!(id, image_id(Path::new(r"C:\Bilder\geheim.jpg"), 10, t));
        assert_ne!(id, image_id(Path::new(r"C:\Bilder\anders.jpg"), 10, t));
        assert_ne!(id, image_id(Path::new(r"C:\Bilder\geheim.jpg"), 11, t));
        assert_ne!(id, image_id(Path::new(r"C:\Bilder\geheim.jpg"), 10, t + Duration::from_millis(1)));
        assert!(id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()), "{id}");
    }

    #[test]
    fn kopie_von_windows_nennt_ihr_original() {
        let blob = |s: &str| [vec![7; 24], s.encode_utf16().chain([0, 65]).flat_map(u16::to_le_bytes).collect()].concat();
        assert_eq!(cached_source(&blob(r"C:\Bilder\Übung.heic")).as_deref(), Some(r"C:\Bilder\Übung.heic"));
        assert_eq!(cached_source(&blob("")), None);
        assert_eq!(cached_source(&[1, 2, 3]), None);
    }

    #[test]
    fn netzlaufwerke_werden_erkannt() {
        assert!(is_share(r"\\server\bilder\a.jpg") && is_share(r"\\?\UNC\server\a.jpg") && is_share("//server/a.jpg"));
        assert!(!is_share(r"C:\a.jpg") && !is_share(r"\\?\C:\a.jpg"));
    }
}

#[cfg(all(test, windows))]
pub(crate) mod live_tests;
