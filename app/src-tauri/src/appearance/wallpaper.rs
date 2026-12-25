//! Hintergrundbild und Fensterlage. Zwei Threads, die erst mit dem ersten `backdrop` entstehen:
//! Der Leser fragt Windows nach den Bildern (COM, kann haengen), der Bote schickt die Lage an die
//! Oberflaeche und rechnet dabei nur mit dem, was der Leser zuletzt gefunden hat.

use std::io::Read as _;
use std::os::windows::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::{Duration, Instant};

use tauri::Emitter as _;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo};
use windows::Win32::Graphics::Gdi::{
    COLOR_BACKGROUND, ClientToScreen, DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, GetSysColor, HDC, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_ROUTINE_FLAGS, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::UI::Shell::{DSS_SLIDESHOW, DefSubclassProc, DesktopWallpaper, IDesktopWallpaper, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EDD_GET_DEVICE_INTERFACE_NAME, GetSystemMetrics, IsIconic, IsWindowVisible, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SPI_GETDESKWALLPAPER, SPI_GETDISABLEOVERLAPPEDCONTENT, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW, WM_ACTIVATE,
    WM_DISPLAYCHANGE, WM_NCDESTROY, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_WINDOWPOSCHANGED,
};
use windows::core::{BOOL, HSTRING, PCWSTR};

use super::{Area, Backdrop, Fit, Format, Point, cached_source, css_color, image_id, is_share, lock, window};
use crate::Res;

const EVENT: &str = "velo://backdrop";
const MAX: u64 = 80 * 1024 * 1024;
/// Laenger wartet `backdrop` nicht auf Windows.
const PATIENCE: Duration = Duration::from_millis(1500);
/// So oft schaut Velo bei einer Diaschau nach, ihren Wechsel meldet Windows nicht zuverlaessig.
const SLIDES: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq)]
struct Found {
    path: PathBuf,
    id: String,
    format: Format,
}

struct Pictures {
    /// Bild je Bildschirm, nach dessen Namen bei Windows (`\\.\DISPLAY1`)
    of: Vec<(String, Option<Found>)>,
    fit: Fit,
    color: String,
    slideshow: bool,
}

impl Pictures {
    fn on(&self, device: &str) -> Option<&Found> {
        self.of.iter().find(|(d, _)| d == device)?.1.as_ref()
    }
}

struct Feed {
    on: bool,
    moved: bool,
    /// Der Leser ist fertig, sobald `done` die Nummer der eigenen Anfrage erreicht.
    asked: u64,
    done: u64,
    pictures: Option<Arc<Pictures>>,
    last: Option<Backdrop>,
}

static FEED: Mutex<Feed> = Mutex::new(Feed { on: false, moved: false, asked: 0, done: 0, pictures: None, last: None });
static BELL: Condvar = Condvar::new();

fn sleep<'a>(g: std::sync::MutexGuard<'a, Feed>, limit: Option<Duration>) -> std::sync::MutexGuard<'a, Feed> {
    match limit {
        Some(t) => BELL.wait_timeout(g, t).unwrap_or_else(|e| e.into_inner()).0,
        None => BELL.wait(g).unwrap_or_else(|e| e.into_inner()),
    }
}

pub fn stop() {
    lock(&FEED).on = false;
}

/// Aktueller Stand, ab jetzt folgen Ereignisse.
pub fn follow(app: &tauri::AppHandle) -> Res<Backdrop> {
    static THREADS: Once = Once::new();
    THREADS.call_once(|| {
        let app = app.clone();
        let _ = std::thread::Builder::new().name("hintergrund-leser".into()).spawn(read_on_demand);
        let _ = std::thread::Builder::new().name("hintergrund-bote".into()).spawn({
            let app = app.clone();
            move || report(&app)
        });
        let _ = app.run_on_main_thread(|| unsafe {
            let _ = SetWindowSubclass(window::handle(), Some(watch), 0x7e10, 0);
        });
    });
    let mut g = lock(&FEED);
    g.on = true;
    g.asked += 1;
    let (mine, start) = (g.asked, Instant::now());
    BELL.notify_all();
    while g.done < mine {
        let Some(rest) = PATIENCE.checked_sub(start.elapsed()) else { break };
        g = sleep(g, Some(rest));
    }
    let known = g.pictures.clone();
    drop(g);
    // Antwortet der Explorer nicht, reicht die Registry. Der Leser schickt sein Ergebnis spaeter nach.
    let pictures = known.unwrap_or_else(|| Arc::new(read(false)));
    let hwnd = window::handle();
    let mut g = lock(&FEED);
    let now = locate(hwnd, &pictures, g.last.as_ref().map(|b| b.window)).ok_or("Bildschirm nicht gefunden")?;
    g.pictures.get_or_insert(pictures);
    g.last = Some(now.clone());
    Ok(now)
}

/// Gibt nur heraus, was gerade Hintergrundbild ist, nie beliebige Dateien.
pub fn bytes(image: Option<&str>) -> Res<Vec<u8>> {
    let none = || "Kein Hintergrundbild".to_string();
    let pictures = lock(&FEED).pictures.clone().ok_or_else(none)?;
    let found = match image {
        Some(id) => pictures.of.iter().filter_map(|(_, f)| f.as_ref()).find(|f| f.id == id),
        None => monitor(unsafe { MonitorFromWindow(window::handle(), MONITOR_DEFAULTTONEAREST) }).and_then(|(d, _)| pictures.on(&d)),
    };
    load(&found.ok_or_else(none)?.path).ok_or_else(|| "Hintergrundbild nicht lesbar".into())
}

fn load(path: &Path) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= MAX && Format::of(&data).is_some_and(Format::shown)).then_some(data)
}

/// Haengt am Fenster und laeuft im Haupt-Thread: nur vormerken, nie arbeiten.
unsafe extern "system" fn watch(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, id: usize, _: usize) -> LRESULT {
    let picture = match msg {
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_DISPLAYCHANGE => true,
        WM_ACTIVATE => w.0 & 0xffff != 0,
        _ => false,
    };
    if picture || msg == WM_WINDOWPOSCHANGED {
        let mut g = lock(&FEED);
        if g.on {
            g.moved = true;
            g.asked += u64::from(picture);
            BELL.notify_all();
        }
    }
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(watch), id);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

fn read_on_demand() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut g = lock(&FEED);
    loop {
        while g.done >= g.asked {
            g = sleep(g, None);
        }
        let turn = g.asked;
        drop(g);
        let pictures = read(true);
        g = lock(&FEED);
        g.pictures = Some(Arc::new(pictures));
        (g.done, g.moved) = (turn, true);
        BELL.notify_all();
    }
}

fn report(app: &tauri::AppHandle) {
    let mut g = lock(&FEED);
    loop {
        while !(g.on && g.moved) {
            let slides = g.on && g.pictures.as_ref().is_some_and(|p| p.slideshow);
            let since = Instant::now();
            g = sleep(g, slides.then_some(SLIDES));
            if slides && g.on && !g.moved && since.elapsed() >= SLIDES && in_view(window::handle()) {
                g.asked += 1;
                BELL.notify_all();
            }
        }
        g.moved = false;
        let now = match &g.pictures {
            Some(p) if !unsafe { IsIconic(window::handle()) }.as_bool() => locate(window::handle(), p, None),
            _ => None,
        };
        let news = now.filter(|n| g.last.as_ref() != Some(n));
        if news.is_some() {
            g.last.clone_from(&news);
        }
        drop(g);
        if let Some(b) = news {
            let _ = app.emit(EVENT, b);
        }
        // Bis zum naechsten Bild: Mehr sieht niemand, und die letzte Lage kommt trotzdem an
        let start = Instant::now();
        let _ = unsafe { DwmFlush() };
        // `DwmFlush` kehrt manchmal zu frueh zurueck
        std::thread::sleep(frame().saturating_sub(start.elapsed()));
        g = lock(&FEED);
    }
}

/// Dauer eines Bildes am Bildschirm
fn frame() -> Duration {
    let mut t = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    let rate = match unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut t) } {
        Ok(()) if t.rateRefresh.uiDenominator > 0 => f64::from(t.rateRefresh.uiNumerator) / f64::from(t.rateRefresh.uiDenominator),
        _ => 60.0,
    };
    Duration::from_secs_f64(1.0 / rate.clamp(30.0, 500.0))
}

fn in_view(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
}

/// Verkleinert liegt das Fenster weit draussen, dann gilt seine letzte Lage.
fn locate(hwnd: HWND, pictures: &Pictures, last: Option<Point>) -> Option<Backdrop> {
    let (device, area) = monitor(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })?;
    let mut p = POINT::default();
    let window = if unsafe { !IsIconic(hwnd).as_bool() && ClientToScreen(hwnd, &mut p).as_bool() } {
        Point { x: p.x, y: p.y }
    } else {
        last.unwrap_or(Point { x: area.x, y: area.y })
    };
    let size = |i| unsafe { GetSystemMetrics(i) };
    Some(Backdrop {
        window,
        monitor: area,
        image: pictures.on(&device).map(|f| f.id.clone()),
        fit: pictures.fit,
        desktop: Area { x: size(SM_XVIRTUALSCREEN), y: size(SM_YVIRTUALSCREEN), w: size(SM_CXVIRTUALSCREEN), h: size(SM_CYVIRTUALSCREEN) },
        color: pictures.color.clone(),
    })
}

fn text(wide: &[u16]) -> String {
    String::from_utf16_lossy(wide.split(|c| *c == 0).next().unwrap_or_default())
}

fn monitor(m: HMONITOR) -> Option<(String, Area)> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    unsafe { GetMonitorInfoW(m, (&raw mut info).cast()) }.as_bool().then(|| {
        let r = info.monitorInfo.rcMonitor;
        (text(&info.szDevice), Area { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top })
    })
}

/// Namen aller Bildschirme
fn devices() -> Vec<String> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<String>) };
        list.extend(monitor(m).map(|(name, _)| name));
        true.into()
    }
    let mut list: Vec<String> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut list as isize)) };
    list
}

/// Kennung, unter der `IDesktopWallpaper` den Bildschirm fuehrt
fn wallpaper_name(device: &str) -> Option<HSTRING> {
    let mut d = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
    let ok = unsafe { EnumDisplayDevicesW(&HSTRING::from(device), 0, &mut d, EDD_GET_DEVICE_INTERFACE_NAME) }.as_bool();
    ok.then(|| HSTRING::from(text(&d.DeviceID)))
}

fn read(com: bool) -> Pictures {
    let mut p = com.then(|| ask_windows().ok()).flatten().unwrap_or_else(ask_registry);
    let mut hidden = BOOL(0);
    // „Hintergrundbilder ausblenden“ in den Bedienungshilfen
    let asked = unsafe { SystemParametersInfoW(SPI_GETDISABLEOVERLAPPEDCONTENT, 0, Some((&raw mut hidden).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    if asked.is_ok() && hidden.as_bool() {
        p.of.iter_mut().for_each(|(_, f)| *f = None);
    }
    p
}

fn ask_windows() -> windows::core::Result<Pictures> {
    unsafe {
        let w: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        let mut of = Vec::new();
        for device in devices() {
            let name = wallpaper_name(&device);
            let path = w.GetWallpaper(name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr())))?;
            let file = path.to_string().unwrap_or_default();
            CoTaskMemFree(Some(path.0.cast()));
            of.push((device, find(&file)));
        }
        Ok(Pictures {
            of,
            fit: Fit::from_position(w.GetPosition()?.0),
            color: css_color(w.GetBackgroundColor()?.0),
            slideshow: w.GetStatus().is_ok_and(|s| s.0 & DSS_SLIDESHOW.0 != 0),
        })
    }
}

fn ask_registry() -> Pictures {
    let mut path = [0u16; 1024];
    let ok = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, path.len() as u32, Some(path.as_mut_ptr().cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    let found = ok.ok().and_then(|()| find(&text(&path)));
    let value = |name| {
        let wide: Vec<u16> = registry(name, RRF_RT_REG_SZ).unwrap_or_default().as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        text(&wide)
    };
    Pictures {
        of: devices().into_iter().map(|d| (d, found.clone())).collect(),
        fit: Fit::from_registry(&value("WallpaperStyle"), &value("TileWallpaper")),
        color: css_color(unsafe { GetSysColor(COLOR_BACKGROUND) }),
        slideshow: false,
    }
}

/// Wert aus `HKCU\Control Panel\Desktop`
fn registry(name: &str, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let mut data = vec![0u8; 4096];
    let mut len = data.len() as u32;
    let (key, name) = (HSTRING::from(r"Control Panel\Desktop"), HSTRING::from(name));
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &name, kind, None, Some(data.as_mut_ptr().cast()), Some(&mut len)) }.ok().ok()?;
    data.truncate(len as usize);
    Some(data)
}

/// Das Bild selbst, sonst die Kopie, die Windows davon angelegt hat (HEIC, TIFF, Netzlaufwerk, zu gross)
fn find(path: &str) -> Option<Found> {
    if path.is_empty() {
        return None;
    }
    let near = !is_share(path) && !on_network_drive(path);
    near.then(|| usable(Path::new(path))).flatten().or_else(|| usable(&copy_of(path)?))
}

fn on_network_drive(path: &str) -> bool {
    const DRIVE_REMOTE: u32 = 4;
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    path.get(..2).is_some_and(|d| unsafe { GetDriveTypeW(&HSTRING::from(format!(r"{d}\"))) } == DRIVE_REMOTE)
}

fn usable(path: &Path) -> Option<Found> {
    // Liegt nur in der Cloud: Lesen wuerde herunterladen (OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS)
    const AWAY: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX || meta.file_attributes() & AWAY != 0 {
        return None;
    }
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(32).read_to_end(&mut head).ok()?;
    let format = Format::of(&head).filter(|f| f.shown())?;
    Some(Found { path: path.into(), id: image_id(path, meta.len(), meta.modified().ok()?), format })
}

/// Windows legt zu jedem Hintergrundbild ein JPEG ab und merkt sich daneben, woher es stammt.
fn copy_of(path: &str) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Themes");
    let numbered = (0..16).map(|n| (format!("TranscodedImageCache_{n:03}"), format!("Transcoded_{n:03}")));
    std::iter::once(("TranscodedImageCache".to_string(), "TranscodedWallpaper".to_string()))
        .chain(numbered)
        .find(|(value, _)| registry(value, RRF_RT_REG_BINARY).and_then(|b| cached_source(&b)).is_some_and(|s| s.eq_ignore_ascii_case(path)))
        .map(|(_, file)| dir.join(file))
}

/// Fuer den Blick auf einen echten Rechner: Masse und Arten, keine Pfade
#[cfg(test)]
pub fn describe() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let start = Instant::now();
    let pictures = ask_windows().expect("IDesktopWallpaper");
    let took = start.elapsed();
    for (name, p) in [("Windows", pictures), ("Registry", ask_registry())] {
        println!("{name}: Anpassung {:?}, Farbe {}, Diaschau {}", p.fit, p.color, p.slideshow);
        for (i, (_, f)) in p.of.iter().enumerate() {
            let size = f.as_ref().and_then(|f| load(&f.path)).map(|d| d.len());
            println!("  Bildschirm {i}: {:?}, {size:?} Bytes, Kennung mit {:?} Zeichen", f.as_ref().map(|f| f.format), f.as_ref().map(|f| f.id.len()));
        }
    }
    println!("Dauer ueber COM: {} ms", took.as_millis());
    println!("Flaeche: {:?}", locate(HWND::default(), &ask_registry(), None).map(|b| (b.monitor, b.desktop)));
    for i in std::iter::once("TranscodedImageCache".to_string()).chain((0..4).map(|n| format!("TranscodedImageCache_{n:03}"))) {
        let source = registry(&i, RRF_RT_REG_BINARY).and_then(|b| cached_source(&b));
        println!("{i}: Original genannt {}, Kopie brauchbar {:?}", source.is_some(), source.and_then(|s| usable(&copy_of(&s)?)).map(|f| f.format));
    }
}
