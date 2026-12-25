//! Zeigt alle Effekte an einem eigenen WebView2-Fenster mit Acrylic. Der Zeigerweg ist eingebaut, die echte Maus bleibt frei.
//! `cargo run --release -p velo-effects --example demo -- messen` oder `-- bilder <Ordner>`
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    demo::main().unwrap();
}

#[cfg(windows)]
mod demo {
    use std::{cell::RefCell, sync::{Arc, Mutex, mpsc}, thread, time::Duration};
    use velo_effects::{Click, Effects, Hand, Options, Pointer, Report, V, geometry::{smooth, v}, now};
    use windows::Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::*}, System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId}, UI::{HiDpi::*, WindowsAndMessaging::*}};
    use windows::core::{Result, w};
    use wry::raw_window_handle as rwh;

    const HTML: &str = r#"<!doctype html><meta charset="utf-8"><style>
*{box-sizing:border-box}html,body{margin:0;height:100%;background:transparent;font:14px "Segoe UI Variable","Segoe UI";color:#f3f3f8;overflow:hidden}
body{display:grid;grid-template:44px 1fr/210px 1fr;background:rgba(22,20,34,.38)}header{grid-column:1/3;padding:12px 16px;font-weight:600}
nav{padding:10px}nav p{margin:2px 0;padding:9px 12px;border-radius:8px}nav p:first-child{background:rgba(255,255,255,.12)}
main{padding:12px 18px;background:rgba(0,0,0,.18);border-top-left-radius:12px}h1{font-size:22px;margin:4px 0 14px}
.z{background:rgba(255,255,255,.07);border-radius:10px;padding:11px 14px;margin-bottom:9px}.l{height:6px;border-radius:3px;background:rgba(255,255,255,.12);margin-top:10px}.l i{display:block;height:100%;border-radius:3px}
</style><header>Effekt-Demo</header><nav><p>Alle Downloads<p>Aktiv<p>Fertig<p>Archive<p>Videos</nav><main><h1>Downloads</h1><div id="l"></div></main><script>
l.innerHTML=['#7c6cff,#c86bff','#23c6ff,#5b8cff','#ff7a59,#ffb84d','#2fe0a0,#22b8cf','#ff5fa2,#ff9966','#b0f05a,#38d39f'].map((f,i)=>`<div class="z"><b>Beispiel-Datei ${i+1}.zip</b><div class="l"><i style="width:${88-i*13}%;background:linear-gradient(90deg,${f})"></i></div></div>`).join('')</script>"#;

    #[derive(Clone, Copy)]
    struct Path {
        points: &'static [(f64, f64)],
        seconds: f64,
        /// am Ende noch so lange festhalten
        hold: f64,
        start: f64,
    }
    impl Path {
        fn at(&self) -> Pointer {
            let t = now() - self.start;
            let s = smooth(t / self.seconds) * (self.points.len() - 1) as f64;
            let i = (s as usize).min(self.points.len() - 2);
            let g = |k: isize| { let p = self.points[(i as isize + k).clamp(0, self.points.len() as isize - 1) as usize]; v(p.0, p.1) };
            let (a, b, c, d, f) = (g(-1), g(0), g(1), g(2), s - i as f64);
            // Catmull-Rom
            let at: V = (b * 2.0 + (c - a) * f + (a * 2.0 - b * 5.0 + c * 4.0 - d) * (f * f) + (b * 3.0 - a - c * 3.0 + d) * (f * f * f)) * 0.5;
            Pointer { at, down: t < self.seconds + self.hold, cancel: false }
        }
    }
    struct Fake(Arc<Mutex<Path>>, mpsc::Sender<Report>);
    impl Hand for Fake {
        fn pointer(&mut self) -> Pointer { self.0.lock().unwrap().at() }
        fn native_drag(&mut self) { println!("   Rückfall: Windows würde jetzt ziehen") }
        fn click(&mut self, _: HWND, c: Click) { println!("   aufgefangener Klick {c:?}") }
        fn activate(&self) -> bool { false }
        fn report(&mut self, r: &Report) { let _ = self.1.send(r.clone()); }
    }

    thread_local! { static PAPER: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) }; }
    /// Buntes Muster hinter dem Fenster: macht Acrylic sichtbar und verdeckt den Schreibtisch auf den Bildern
    fn paper(w: i32, h: i32) -> Vec<u32> {
        let dots = [(0.2, 0.25, 0.22, [255., 95., 140.]), (0.75, 0.2, 0.26, [70., 130., 255.]), (0.5, 0.65, 0.3, [255., 170., 70.]), (0.9, 0.8, 0.22, [60., 220., 170.])];
        (0..w * h).map(|i| {
            let (x, y) = ((i % w) as f64 / w as f64, (i / w) as f64 / w as f64);
            let mut c = [28. + 40. * x, 24. + 20. * y, 70. + 60. * y];
            for (kx, ky, r, f) in dots {
                let a = (0.5 - ((x - kx).hypot(y - ky * h as f64 / w as f64) - r) * w as f64 / 3.0).clamp(0.0, 1.0) * 0.8;
                for k in 0..3 { c[k] += (f[k] - c[k]) * a }
            }
            let q = |k: f64| k.clamp(0.0, 255.0) as u32;
            q(c[0]) << 16 | q(c[1]) << 8 | q(c[2])
        }).collect()
    }

    unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            let back = GetWindowLongPtrW(h, GWLP_USERDATA) == 1;
            match m {
                WM_PAINT if back => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(h, &mut ps);
                    let mut r = RECT::default();
                    let _ = GetClientRect(h, &mut r);
                    PAPER.with_borrow_mut(|t| {
                        if t.is_empty() { *t = paper(r.right, r.bottom) }
                        SetDIBitsToDevice(dc, 0, 0, r.right as u32, r.bottom as u32, 0, 0, 0, r.bottom as u32, t.as_ptr() as _, &info(r.right, r.bottom), DIB_RGB_COLORS);
                    });
                    let _ = EndPaint(h, &ps);
                    LRESULT(0)
                }
                WM_ERASEBKGND => LRESULT(1),
                WM_NCCALCSIZE if !back => LRESULT(0),
                // Das Testfenster nimmt nie den Fokus. Acrylic gibt es aber nur für aktive Fenster.
                WM_NCACTIVATE => DefWindowProcW(h, m, WPARAM(1), lp),
                WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
                _ => DefWindowProcW(h, m, wp, lp),
            }
        }
    }
    fn info(w: i32, h: i32) -> BITMAPINFO {
        BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() }
    }

    struct Raw(HWND);
    impl rwh::HasWindowHandle for Raw {
        fn window_handle(&self) -> std::result::Result<rwh::WindowHandle<'_>, rwh::HandleError> {
            Ok(unsafe { rwh::WindowHandle::borrow_raw(rwh::Win32WindowHandle::new(std::num::NonZeroIsize::new(self.0.0 as isize).unwrap()).into()) })
        }
    }

    /// Bild nur vom eigenen Testbereich
    fn shoot(b: RECT) -> Vec<u8> {
        unsafe {
            let (w, h) = (b.right - b.left, b.bottom - b.top);
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let mut p = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(screen), &info(w, h), DIB_RGB_COLORS, &mut p, None, 0).unwrap();
            let old = SelectObject(dc, bmp.into());
            let _ = BitBlt(dc, 0, 0, w, h, Some(screen), b.left, b.top, SRCCOPY);
            let _ = GdiFlush();
            let out = std::slice::from_raw_parts(p as *const u8, (w * h * 4) as usize).to_vec();
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            out
        }
    }
    fn png(path: String, b: RECT, bgra: &[u8]) {
        let mut e = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path).unwrap()), (b.right - b.left) as u32, (b.bottom - b.top) as u32);
        e.set_color(png::ColorType::Rgb);
        let rgb: Vec<u8> = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        e.write_header().unwrap().write_image_data(&rgb).unwrap();
    }

    fn print(name: &str, r: &Report) {
        let ms = |a: f64, b: f64| if a > 0.0 && b > 0.0 { format!("{:.0} ms", (b - a) * 1000.0) } else { "-".into() };
        let mut s = r.frames.clone();
        s.sort_by(f64::total_cmp);
        let n = s.len().max(1) as f64;
        let over = |g: f64| s.iter().filter(|x| **x > g).count();
        println!("{name}: Foto {}, bis getarnt {}, Loslassen bis echtes Fenster {}, bis Ebene weg {}", ms(r.start, r.photographed), ms(r.photographed, r.cloaked), ms(r.released, r.revealed), ms(r.released, r.done));
        if r.target.w > 0.0 { println!("   Ziel in der Taskleiste {:?}", r.target) }
        println!("   {} Bilder: Mittel {:.2} ms, 99 % unter {:.2}, Maximum {:.2}; über 6 ms {}, über 10 ms {}, über 30 ms {}", s.len(), s.iter().sum::<f64>() / n, s.get(s.len() * 99 / 100).unwrap_or(&0.0), s.last().unwrap_or(&0.0), over(6.0), over(10.0), over(30.0));
    }

    /// Fenster, Hintergrund, Testbereich, Ordner für Bilder
    fn play(h: HWND, back: HWND, b: RECT, out: Option<String>) {
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let path = Arc::new(Mutex::new(Path { points: &[(0.0, 0.0), (0.0, 0.0)], seconds: 0.0, hold: 0.0, start: 0.0 }));
        let (tx, reports) = mpsc::channel();
        let fx = Effects::with_hand(h, Box::new(Fake(path.clone(), tx))).unwrap();
        fx.set(Options { wobble: true, genie: true, burn: true, radius: 8.0, shadow: true });
        println!("Status: {:?}", fx.status());
        thread::sleep(Duration::from_millis(1100));
        let (wish, wishes) = mpsc::channel::<(String, f64)>();
        let film = thread::spawn(move || wishes.iter().map(|(n, t)| { thread::sleep(Duration::from_secs_f64((t - now()).max(0.0))); (n, shoot(b)) }).collect::<Vec<_>>());
        let step = |name: &str, times: &[f64], act: &dyn Fn()| {
            if out.is_some() { for (i, t) in times.iter().enumerate() { let _ = wish.send((format!("echt-{name}-{}", i + 1), now() + t)); } }
            act();
            match reports.recv_timeout(Duration::from_secs(6)) {
                Ok(r) => print(name, &r),
                Err(_) => println!("{name}: kein Bericht, Effekt lief nicht"),
            }
            thread::sleep(Duration::from_millis(220));
        };
        let drag = |points: &'static [(f64, f64)], seconds, hold| { *path.lock().unwrap() = Path { points, seconds, hold, start: now() }; fx.drag(); };
        let place = |t: &str| { let mut r = RECT::default(); unsafe { let _ = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, 16); } println!("   {t}: {},{} bis {},{}, maximiert {}", r.left, r.top, r.right, r.bottom, unsafe { IsZoomed(h).as_bool() }); };
        step("wackeln", &[0.25, 0.5, 0.75, 1.0, 1.25, 1.62, 1.75], &|| drag(&[(980., 280.), (1300., 300.), (1500., 520.), (1150., 640.), (980., 300.), (1180., 320.)], 1.5, 0.0));
        place("steht");
        step("geist", &[0.14, 0.26, 0.38, 0.5, 0.6], &|| fx.minimize(None));
        step("zurueck", &[0.12, 0.25, 0.4], &|| fx.restore(None, || {}));
        place("wieder da");
        {
            step("andocken", &[0.55, 0.7, 0.85], &|| drag(&[(1180., 320.), (700., 500.), (0., 700.)], 0.45, 0.3));
            place("angedockt");
            step("abdocken", &[], &|| drag(&[(600., 20.), (900., 160.), (1180., 320.)], 0.4, 0.0));
            place("alte Größe");
        }
        if out.is_none() {
            step("maximieren", &[], &|| drag(&[(1180., 320.), (1200., 100.), (1200., 0.)], 0.4, 0.15));
            place("oben");
            step("losziehen", &[], &|| drag(&[(1200., 14.), (1250., 150.), (1180., 320.)], 0.4, 0.0));
            place("alte Größe");
        }
        let (tx, rx) = mpsc::channel();
        step("feuer", &[0.12, 0.3, 0.48, 0.66, 0.82], &|| { let tx = tx.clone(); fx.close(move || { let _ = tx.send(()); }) });
        println!("   geschlossen gemeldet: {}, sichtbar: {}", rx.recv_timeout(Duration::from_secs(1)).is_ok(), unsafe { IsWindowVisible(h).as_bool() });
        unsafe { let _ = ShowWindow(back, SW_HIDE); }
        drop((fx, wish));
        for (n, p) in film.join().unwrap() {
            if let Some(o) = &out { png(format!("{o}/{n}.png"), b, &p) }
        }
    }

    pub fn main() -> Result<()> {
        let mut args = std::env::args().skip(1);
        let out = args.next().filter(|a| a == "bilder").and_then(|_| args.next());
        println!("PID {}", std::process::id());
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
            let mut work = RECT::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as _), Default::default())?;
            let b = RECT { left: 480, top: 40, right: 1920.min(work.right), bottom: work.bottom };
            let module = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: w!("VeloEffectsDemo"), ..Default::default() });
            let back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("VeloEffectsDemo"), w!(""), WS_POPUP, b.left, b.top, b.right - b.left, b.bottom - b.top, None, None, Some(module.into()), None)?;
            SetWindowLongPtrW(back, GWLP_USERDATA, 1);
            let h = CreateWindowExW(WS_EX_TOPMOST, w!("VeloEffectsDemo"), w!("demo"), WS_OVERLAPPEDWINDOW, 640, 260, 1000, 640, None, None, Some(module.into()), None)?;
            // durchsichtig wie Velo: Acrylic, runde Ecken, Schatten
            DwmEnableBlurBehindWindow(h, &DWM_BLURBEHIND { dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION, fEnable: true.into(), hRgnBlur: CreateRectRgn(0, 0, -1, -1), fTransitionOnMaximized: false.into() })?;
            for (a, n) in [(DWMWA_USE_IMMERSIVE_DARK_MODE, 1i32), (DWMWA_SYSTEMBACKDROP_TYPE, 3), (DWMWA_WINDOW_CORNER_PREFERENCE, 2)] { DwmSetWindowAttribute(h, a, &n as *const i32 as _, 4)?; }
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            let mut ctx = wry::WebContext::new(Some(std::env::temp_dir().join("velo-effects-demo")));
            let _web = wry::WebViewBuilder::new_with_web_context(&mut ctx).with_transparent(true).with_focused(false).with_html(HTML).build(&Raw(h)).expect("WebView");
            let _ = ShowWindow(back, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            SendMessageW(h, WM_NCACTIVATE, Some(WPARAM(1)), None);
            let (raw, id) = ((h.0 as isize, back.0 as isize), GetCurrentThreadId());
            let f = thread::spawn(move || { play(HWND(raw.0 as _), HWND(raw.1 as _), b, out); let _ = PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)); });
            // Notbremse: Die Testfenster bleiben nie länger stehen
            let raw = back.0 as isize;
            thread::spawn(move || { thread::sleep(Duration::from_secs(18)); if IsWindowVisible(HWND(raw as _)).as_bool() { println!("Notbremse"); std::process::exit(3) } });
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            let _ = f.join();
        }
        Ok(())
    }
}
