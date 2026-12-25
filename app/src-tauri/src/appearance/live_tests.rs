//! Laufen nur von Hand auf einem echten Schreibtisch:
//! `cargo test -p velo --lib -- --ignored --nocapture --test-threads=1 appearance`

use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::test::{mock_context, noop_assets};
use tauri::utils::config::Color;
use tauri::{Listener as _, PhysicalPosition, WebviewUrl, WebviewWindowBuilder, Wry};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
    GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use super::*;

/// Gibt nur Masse und Arten aus, nie Pfade oder das Bild.
#[test]
#[ignore = "liest die Einstellungen dieses Rechners"]
fn werte_dieses_rechners() {
    wallpaper::describe();
}

const PLATE: [u8; 3] = [128, 128, 128];

/// Bildschirmausschnitt als BGRA, Zeilen von oben
pub(crate) struct Shot {
    w: i32,
    h: i32,
    px: Vec<u8>,
}

impl Shot {
    pub(crate) fn take(r: RECT) -> Self {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut px = vec![0u8; (w * h * 4) as usize];
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let map = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(dc, map.into());
            BitBlt(dc, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY).unwrap();
            SelectObject(dc, old);
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
                ..Default::default()
            };
            assert_eq!(GetDIBits(dc, map, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS), h);
            let _ = (DeleteObject(map.into()), DeleteDC(dc), ReleaseDC(None, screen));
        }
        Self { w, h, px }
    }

    fn at(&self, x: i32, y: i32) -> [u8; 3] {
        let i = ((y * self.w + x) * 4) as usize;
        [self.px[i + 2], self.px[i + 1], self.px[i]]
    }

    pub(crate) fn save(&self, name: &str) {
        let Some(dir) = std::env::var_os("VELO_FORM_BILDER") else { return };
        let mut f = b"BM".to_vec();
        for v in [54 + self.px.len() as u32, 0, 54, 40, self.w as u32, (-self.h) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            f.extend(v.to_le_bytes());
        }
        f.extend(&self.px);
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.bmp")), f).unwrap();
    }
}

/// Eigenes kleines Fenster vor einer eigenen grauen Flaeche, etwa zehn Sekunden sichtbar.
/// Das Hintergrundbild wird dabei weder gezeigt noch fotografiert.
#[test]
#[ignore = "oeffnet kurz ein Fenster"]
fn fensterform_und_ereignisse() {
    let dir = tempfile::tempdir().unwrap();
    let mut context = mock_context::<Wry, _>(noop_assets());
    context.config_mut().identifier = "com.velo.fensterprobe".into();
    let app = tauri::Builder::<Wry>::default().any_thread().build(context).unwrap();
    let data = dir.path().to_path_buf();
    let open = |label: &str, w: f64, h: f64, clear: bool| {
        WebviewWindowBuilder::new(&app, label, WebviewUrl::External("about:blank".parse().unwrap()))
            .title("Velo Fensterprobe")
            .data_directory(data.clone())
            .decorations(false)
            .transparent(clear)
            .background_color(if clear { Color(0, 0, 0, 0) } else { Color(128, 128, 128, 255) })
            .theme(Some(tauri::Theme::Dark))
            .inner_size(w, h)
            .position(120.0, 120.0)
            .always_on_top(true)
            .focused(false)
            .skip_taskbar(true)
            .build()
            .unwrap()
    };
    let plate = open("platte", 460.0, 360.0, false);
    let _ = plate.set_shadow(false);
    window::shape(&plate, Shape { corner: Corner::Square, shadow: false, radius: 0.0 });
    let main = open("main", 340.0, 240.0, true);
    window::remember(&main);
    let result = Arc::new(Mutex::new(None));
    let (handle, out) = (app.handle().clone(), result.clone());
    std::thread::spawn(move || {
        let h = handle.clone();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || steps(&h, &plate, &main)));
        *out.lock().unwrap() = Some(r.is_ok());
        handle.exit(0);
    });
    app.run_return(|_, _| {});
    assert_eq!(*result.lock().unwrap(), Some(true));
}

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn steps(app: &tauri::AppHandle, plate: &tauri::WebviewWindow, main: &tauri::WebviewWindow) {
    wait(1200);
    plate.eval("document.documentElement.style.background='rgb(128,128,128)'").unwrap();
    let scale = main.scale_factor().unwrap();
    let at = plate.inner_position().unwrap();
    let inset = (60.0 * scale) as i32;
    main.set_position(PhysicalPosition::new(at.x + inset, at.y + inset)).unwrap();
    let plate_hwnd = plate.hwnd().unwrap();
    for (name, material, radius, light) in [
        ("none-0", Material::None, 0.0, false),
        ("none-8", Material::None, 8.0, false),
        ("none-18", Material::None, 18.0, false),
        ("none-26", Material::None, 26.0, true),
        ("acrylic-26", Material::Acrylic, 26.0, false),
        ("none-26-nach-acrylic", Material::None, 26.0, false),
        ("mica-8-hell", Material::Mica, 8.0, true),
    ] {
        let real = put_on(app, &WindowLook { material, radius, light });
        let paint = if material == Material::None { "linear-gradient(160deg,#2f6fe0,#1b3f9a)" } else { "transparent" };
        main.eval(format!(
            // Eigenes Element: Den Hintergrund von body malt der Browser immer ueber die ganze Flaeche
            "document.body.innerHTML='<div></div>';document.body.firstChild.style.cssText='position:fixed;inset:0;border-radius:{real}px;background:{paint}'"
        ))
        .unwrap();
        wait(700);
        let mut r = RECT::default();
        unsafe { GetWindowRect(plate_hwnd, &mut r) }.unwrap();
        let shot = Shot::take(r);
        shot.save(name);
        let (p, s) = (main.inner_position().unwrap(), main.inner_size().unwrap());
        let (x, y, w, h) = (p.x - r.left, p.y - r.top, s.width as i32, s.height as i32);
        println!("{name}: Rundung {real}, Innenflaeche {w}x{h}, dunkel {}", window::is_dark(main));
        assert_eq!(window::is_dark(main), !light);
        if material == Material::None && real > 8.0 {
            // Hinter der Rundung und direkt neben dem Fenster darf nichts von Windows stehen
            for (cx, cy) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
                assert_eq!(shot.at(x + cx, y + cy), PLATE, "{name}: Ecke {cx},{cy}");
            }
            for (cx, cy) in [(w / 2, -1), (w / 2, h), (-1, h / 2), (w, h / 2), (w / 2, h + 6)] {
                assert_eq!(shot.at(x + cx, y + cy), PLATE, "{name}: Rand {cx},{cy}");
            }
            assert_ne!(shot.at(x + w / 2, y), PLATE, "{name}: Kante fehlt");
        }
    }

    let count = Arc::new(AtomicU32::new(0));
    let last = Arc::new(Mutex::new(String::new()));
    let (c, l) = (count.clone(), last.clone());
    app.listen_any("velo://backdrop", move |e| {
        c.fetch_add(1, SeqCst);
        *l.lock().unwrap() = e.payload().to_owned();
    });
    let start = Instant::now();
    let first = wallpaper::follow(app).unwrap();
    println!("backdrop in {} ms, Bild vorhanden: {}", start.elapsed().as_millis(), first.image.is_some());
    let inner = main.inner_position().unwrap();
    assert_eq!(first.window, Point { x: inner.x, y: inner.y });
    wait(300);
    count.store(0, SeqCst);
    let (home, start) = (main.outer_position().unwrap(), Instant::now());
    for i in 0..600 {
        main.set_position(PhysicalPosition::new(home.x + i % 40, home.y + i % 25)).unwrap();
        wait(1);
    }
    let moving = start.elapsed();
    // Wartet, bis der Haupt-Thread alle Bewegungen ausgefuehrt hat
    let inner = main.inner_position().unwrap();
    let (goal, lag) = (serde_json::json!({ "x": inner.x, "y": inner.y }), start.elapsed() - moving);
    let arrived = Instant::now();
    let shown = || serde_json::from_str::<serde_json::Value>(&last.lock().unwrap()).unwrap()["window"].clone();
    while shown() != goal && arrived.elapsed() < Duration::from_millis(500) {
        wait(1);
    }
    assert_eq!(shown(), goal, "letzte Lage kommt an");
    let sent = count.load(SeqCst);
    println!("600 Bewegungen in {} ms: {sent} Ereignisse, Rueckstand {} ms, letzte Lage nach {} ms", moving.as_millis(), lag.as_millis(), arrived.elapsed().as_millis());
    assert!(sent > 10 && sent < 600);

    wallpaper::stop();
    count.store(0, SeqCst);
    main.set_position(home).unwrap();
    wait(300);
    assert_eq!(count.load(SeqCst), 0, "ausgeschaltet");
}
