//! Non-activating Windows screen-control signal. Keep the middle of every display
//! completely window-free so the driver's window picker still finds the target.
use std::{cell::RefCell, collections::HashMap, mem, ptr};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

#[derive(Clone, Copy)]
struct Colors {
    accent: [f32; 3],
    primary: [f32; 3],
    surface: [f32; 3],
    text: [f32; 3],
    line: [f32; 3],
}

fn channels(color: u32) -> [f32; 3] {
    [
        ((color >> 16) & 255) as f32,
        ((color >> 8) & 255) as f32,
        (color & 255) as f32,
    ]
}

impl From<crate::theme::Palette> for Colors {
    fn from(p: crate::theme::Palette) -> Self {
        Self {
            accent: channels(p.accent),
            primary: channels(p.primary),
            surface: channels(p.surface),
            text: channels(p.foreground),
            line: channels(p.line),
        }
    }
}

fn blend(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

#[derive(Default)]
pub(crate) struct Indicator {
    windows: Vec<usize>,
    hook: usize,
    pub(crate) id: uuid::Uuid,
}

thread_local! {
    static ESCAPE: RefCell<Option<tokio::sync::oneshot::Sender<()>>> = const { RefCell::new(None) };
}

fn physical_escape(message: u32, event: &KBDLLHOOKSTRUCT) -> bool {
    message == WM_KEYDOWN
        && event.vkCode == 0x1b
        && event.flags & (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED | LLKHF_ALTDOWN) == 0
}

unsafe extern "system" fn exit_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && physical_escape(message as u32, unsafe {
            &*(data as *const KBDLLHOOKSTRUCT)
        })
        && ![0x10, 0x11, 0x12, 0x5b, 0x5c].iter().any(|key| unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(*key) < 0
        })
        && let Some(stop) = ESCAPE.take()
        && stop.send(()).is_ok()
    {
        return 1;
    }
    unsafe { CallNextHookEx(ptr::null_mut(), code, message, data) }
}

#[cfg(test)]
#[test]
fn only_physical_escape_down_can_end_control() {
    let mut event = KBDLLHOOKSTRUCT {
        vkCode: 0x1b,
        ..Default::default()
    };
    assert!(physical_escape(WM_KEYDOWN, &event));
    assert!(!physical_escape(WM_KEYUP, &event));
    for flags in [LLKHF_INJECTED, LLKHF_LOWER_IL_INJECTED, LLKHF_ALTDOWN] {
        event.flags = flags;
        assert!(!physical_escape(WM_KEYDOWN, &event));
    }
    event.flags = 0;
    event.vkCode = 13;
    assert!(!physical_escape(WM_KEYDOWN, &event));
}

struct Pointer {
    colors: Colors,
    pos: Option<(i32, i32)>,
    monitor: usize,
    cursor: usize,
    half: i32,
}

thread_local! {
    static POINTERS: RefCell<HashMap<usize, Pointer>> = RefCell::new(HashMap::new());
}

fn pointer_start(hwnd: HWND, colors: Colors) {
    POINTERS.with(|s| {
        s.borrow_mut().insert(
            hwnd as usize,
            Pointer {
                colors,
                pos: None,
                monitor: 0,
                cursor: 0,
                half: 0,
            },
        )
    });
    unsafe {
        SetTimer(hwnd, 1, 16, Some(pointer_tick));
        pointer_tick(hwnd, WM_TIMER, 1, 0);
    }
}

unsafe extern "system" fn pointer_tick(hwnd: HWND, _: u32, _: usize, _: u32) {
    POINTERS.with(|store| {
        let Ok(mut pointers) = store.try_borrow_mut() else {
            return;
        };
        let Some(p) = pointers.get_mut(&(hwnd as usize)) else {
            return;
        };
        unsafe {
            let mut ci: CURSORINFO = mem::zeroed();
            ci.cbSize = mem::size_of_val(&ci) as u32;
            if GetCursorInfo(&mut ci) == 0 || ci.flags != CURSOR_SHOWING {
                if p.pos.take().is_some() {
                    ShowWindow(hwnd, SW_HIDE);
                }
                return;
            }
            let POINT { x, y } = ci.ptScreenPos;
            if p.pos == Some((x, y)) && p.cursor == ci.hCursor as usize {
                return;
            }
            let m = MonitorFromPoint(ci.ptScreenPos, MONITOR_DEFAULTTONEAREST) as usize;
            if p.pos.is_none() || p.monitor != m || p.cursor != ci.hCursor as usize {
                let scale = display_scale(x, y);
                p.half = (52. * scale).ceil() as i32;
                let half = p.half;
                paint(
                    hwnd,
                    x - half,
                    y - half,
                    half * 2,
                    half * 2,
                    |dc, pixels| {
                        render_pointer(dc, pixels, half, scale, p.colors, ci.hCursor);
                    },
                );
                p.monitor = m;
                p.cursor = ci.hCursor as usize;
            } else {
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    x - p.half,
                    y - p.half,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
                );
            }
            p.pos = Some((x, y));
        }
    });
}

unsafe fn render_pointer(
    dc: HDC,
    out: &mut [u32],
    half: i32,
    scale: f32,
    colors: Colors,
    cursor: HCURSOR,
) {
    let side = half * 2;
    for (i, pixel) in out.iter_mut().enumerate() {
        let dx = (i as i32 % side - half) as f32 / scale;
        let dy = (i as i32 / side - half) as f32 / scale;
        let falloff = (-(dx * dx + dy * dy) / (2. * 16. * 16.)).exp();
        *pixel = rgba(colors.accent, 0.48 * falloff);
    }
    // Enlarge the same system arrow around its real hotspot. Leave custom brush,
    // crosshair and text shapes intact, with just the halo marking their position.
    unsafe {
        if cursor != LoadCursorW(ptr::null_mut(), IDC_ARROW) {
            return;
        }
        let mut icon: ICONINFO = mem::zeroed();
        if GetIconInfo(cursor, &mut icon) == 0 {
            return;
        }
        let mask_only = icon.hbmColor.is_null();
        let bitmap = if mask_only {
            icon.hbmMask
        } else {
            icon.hbmColor
        };
        let mut bm: BITMAP = mem::zeroed();
        let ok = GetObjectW(
            bitmap,
            mem::size_of_val(&bm) as i32,
            (&mut bm as *mut BITMAP).cast(),
        ) != 0;
        if !icon.hbmColor.is_null() {
            DeleteObject(icon.hbmColor);
        }
        if !icon.hbmMask.is_null() {
            DeleteObject(icon.hbmMask);
        }
        if !ok || bm.bmWidth <= 0 {
            return;
        }
        let factor = 1.45_f32;
        let width = (bm.bmWidth as f32 * factor).round() as i32;
        let height = ((if mask_only {
            bm.bmHeight / 2
        } else {
            bm.bmHeight
        }) as f32
            * factor)
            .round() as i32;
        let left = half - (icon.xHotspot as f32 * factor).round() as i32;
        let top = half - (icon.yHotspot as f32 * factor).round() as i32;
        let glow = out.to_vec();
        out.fill(0);
        DrawIconEx(
            dc,
            left,
            top,
            cursor,
            width,
            height,
            0,
            ptr::null_mut(),
            DI_NORMAL,
        );
        GdiFlush();
        let black = out.to_vec();
        out.fill(0xffffff);
        DrawIconEx(
            dc,
            left,
            top,
            cursor,
            width,
            height,
            0,
            ptr::null_mut(),
            DI_NORMAL,
        );
        GdiFlush();
        for ((p, b), g) in out.iter_mut().zip(black).zip(glow) {
            let transmission = (*p & 255).saturating_sub(b & 255);
            let mut composite = (255 - transmission + ((g >> 24) * transmission) / 255) << 24;
            for shift in [0, 8, 16] {
                let c = ((b >> shift) & 255) + (((g >> shift) & 255) * transmission) / 255;
                composite |= c.min(255) << shift;
            }
            *p = composite;
        }
    }
}

impl Drop for Indicator {
    fn drop(&mut self) {
        if self.hook != 0 {
            unsafe {
                UnhookWindowsHookEx(self.hook as HHOOK);
            }
            ESCAPE.take();
        }
        for hwnd in self.windows.drain(..) {
            unsafe {
                if POINTERS.with(|s| s.borrow_mut().remove(&hwnd)).is_some() {
                    KillTimer(hwnd as HWND, 1);
                }
                DestroyWindow(hwnd as HWND);
            }
        }
    }
}

unsafe extern "system" fn monitor(_: HMONITOR, _: HDC, rect: *mut RECT, data: LPARAM) -> i32 {
    unsafe {
        (*(data as *mut Vec<RECT>)).push(*rect);
    }
    1
}

impl Indicator {
    pub fn show(
        shared_pointer: bool,
        skip: Option<(i32, i32)>,
        stop: tokio::sync::oneshot::Sender<()>,
    ) -> Self {
        let mut monitors: Vec<RECT> = Vec::new();
        unsafe {
            EnumDisplayMonitors(
                ptr::null_mut(),
                ptr::null(),
                Some(monitor),
                &mut monitors as *mut _ as isize,
            );
        }
        let colors = Colors::from(crate::theme::control_palette());
        let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(exit_key), ptr::null_mut(), 0) };
        let escape = !hook.is_null();
        if escape {
            ESCAPE.replace(Some(stop));
        }
        let mut result = Self {
            windows: Vec::new(),
            hook: hook as usize,
            id: uuid::Uuid::new_v4(),
        };
        for r in monitors {
            if skip == Some((r.left, r.top)) {
                continue;
            }
            let w = r.right - r.left;
            let h = r.bottom - r.top;
            let scale = display_scale(r.left, r.top);
            let depth = ((23. * scale).round() as i32).min(w / 2).min(h / 2);
            if depth < 1 {
                continue;
            }
            for (x, y, width, height, _) in [
                (r.left, r.top, w, depth, 0),
                (r.left, r.bottom - depth, w, depth, 1),
                (r.left, r.top + depth, depth, h - 2 * depth, 2),
                (r.right - depth, r.top + depth, depth, h - 2 * depth, 3),
            ] {
                if let Some(hwnd) = result.window(x, y, width, height, "", 0) {
                    unsafe {
                        paint(hwnd, x, y, width, height, |_, pixels| {
                            edge_pixels(
                                pixels,
                                width,
                                height,
                                x - r.left,
                                y - r.top,
                                w,
                                h,
                                depth,
                                colors,
                            )
                        });
                    }
                }
            }
            let english = crate::i18n::is_english();
            let label = match (english, escape) {
                (false, true) => "Hermes Lite 正在控制你的电脑，按 Esc 退出",
                (false, false) => "Hermes Lite 正在控制你的电脑",
                (true, true) => "Hermes Lite is controlling your computer. Press Esc to stop",
                (true, false) => "Hermes Lite is controlling your computer",
            };
            let bw = (badge_width(english, escape) * scale).round() as i32;
            let bh = (52. * scale).round() as i32;
            let x = r.left + (w - bw) / 2;
            let y = r.top + (13. * scale).round() as i32;
            if let Some(hwnd) = result.window(x, y, bw, bh, label, 0) {
                unsafe {
                    paint(hwnd, x, y, bw, bh, |dc, pixels| {
                        badge(dc, pixels, bw, bh, scale, english, escape, colors)
                    });
                }
            }
        }
        if shared_pointer && let Some(hwnd) = result.window(0, 0, 1, 1, "", 0) {
            pointer_start(hwnd, colors);
        }
        result
    }

    fn window(&mut self, x: i32, y: i32, w: i32, h: i32, title: &str, style: u32) -> Option<HWND> {
        if w <= 0 || h <= 0 {
            return None;
        }
        let title: Vec<_> = title.encode_utf16().chain([0]).collect();
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT,
                windows_sys::w!("STATIC"),
                title.as_ptr(),
                WS_POPUP | style,
                x,
                y,
                w,
                h,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            if hwnd.is_null() {
                return None;
            }
            self.windows.push(hwnd as usize);
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            Some(hwnd)
        }
    }
}

unsafe fn paint(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, draw: impl FnOnce(HDC, &mut [u32])) {
    unsafe {
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() {
            return;
        }
        let mut info: BITMAPINFO = mem::zeroed();
        info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = ptr::null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if !bmp.is_null() {
            let old = SelectObject(dc, bmp);
            let pixels =
                std::slice::from_raw_parts_mut(bits.cast::<u32>(), w as usize * h as usize);
            pixels.fill(0);
            draw(dc, pixels);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            if UpdateLayeredWindow(
                hwnd,
                ptr::null_mut(),
                &POINT { x, y },
                &SIZE { cx: w, cy: h },
                dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
            {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        DeleteDC(dc);
    }
}

fn display_scale(x: i32, y: i32) -> f32 {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let mut dpi = 96;
    let mut other = 96;
    unsafe {
        let m = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut other) < 0 {
            return 1.;
        }
    }
    dpi as f32 / 96.
}

fn rgba(rgb: [f32; 3], alpha: f32) -> u32 {
    let a = alpha.clamp(0., 1.);
    let [r, g, b] = rgb.map(|v| (v * a).round() as u32);
    ((a * 255.).round() as u32) << 24 | r << 16 | g << 8 | b
}

fn edge_pixels(
    out: &mut [u32],
    w: i32,
    _h: i32,
    left: i32,
    top: i32,
    screen_w: i32,
    screen_h: i32,
    depth: i32,
    colors: Colors,
) {
    for (i, p) in out.iter_mut().enumerate() {
        let x = left + i as i32 % w;
        let y = top + i as i32 / w;
        let dx = x.min(screen_w - 1 - x) as f32 / depth as f32;
        let dy = y.min(screen_h - 1 - y) as f32 / depth as f32;
        let ax = (1. - dx).max(0.).powi(3);
        let ay = (1. - dy).max(0.).powi(3);
        let t = (x as f32 / screen_w as f32 + y as f32 / screen_h as f32) * 0.5;
        *p = rgba(
            blend(colors.accent, colors.primary, t),
            0.80 * (ax + ay - ax * ay),
        );
    }
}

fn badge_width(en: bool, escape: bool) -> f32 {
    (if en { 323. } else { 255. })
        + if escape {
            if en { 129. } else { 103. }
        } else {
            0.
        }
}

unsafe fn badge(
    dc: HDC,
    out: &mut [u32],
    w: i32,
    h: i32,
    s: f32,
    en: bool,
    escape: bool,
    colors: Colors,
) {
    let key = if en { 353. } else { 258. };
    // Draw glyph coverage into the DIB, then composite it onto the translucent surface.
    unsafe {
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0xffffff);
        for (label, left, weight) in [
            ("Hermes Lite", 35., 600),
            (
                if en {
                    "Controlling your computer"
                } else {
                    "正在控制你的电脑"
                },
                127.,
                400,
            ),
            (
                if en { "Press" } else { "按" },
                if en { 312. } else { 239. },
                400,
            ),
            ("Esc", key + 6., 600),
            (if en { "to stop" } else { "退出" }, key + 41., 400),
        ] {
            if !escape && left > 127. {
                break;
            }
            let font = CreateFontW(
                -(13. * s).round() as i32,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                if en {
                    windows_sys::w!("Segoe UI")
                } else {
                    windows_sys::w!("Microsoft YaHei UI")
                },
            );
            let old = SelectObject(dc, font);
            let mut rect = RECT {
                left: (left * s).round() as i32,
                top: (4. * s).round() as i32,
                right: w - (8. * s) as i32,
                bottom: h - (10. * s).round() as i32,
            };
            let text: Vec<_> = label.encode_utf16().collect();
            DrawTextW(
                dc,
                text.as_ptr(),
                text.len() as i32,
                &mut rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            DeleteObject(font);
        }
        GdiFlush();
    }
    let width = w as f32 / s;
    for (i, p) in out.iter_mut().enumerate() {
        let glyph = (*p & 255) as f32 / 255.;
        let x = (i as i32 % w) as f32 / s + 0.5 / s;
        let y = (i as i32 / w) as f32 / s + 0.5 / s;
        let radius = 7.;
        let cx = x.clamp(8. + radius, width - 8. - radius);
        let d =
            ((x - cx).powi(2) + (y - y.clamp(5. + radius, 41. - radius)).powi(2)).sqrt() - radius;
        let cover = (0.5 - d * s).clamp(0., 1.);
        let shadow = 0.20 * (-(d.max(0.) / 3.8).powi(2)).exp();
        let alpha = 0.97 * cover + shadow * (1. - cover);
        let sheen = (1. - y / 43.).clamp(0., 1.);
        let rim = (1. - (-d * s).max(0.)).clamp(0., 1.);
        let glow = (-((x - 23.).powi(2) + (y - 23.).powi(2)) / 48.).exp();
        let dot = (((x - 23.).powi(2) + (y - 23.).powi(2)).sqrt() - 3.0) * s;
        let signal = (0.5 - dot).clamp(0., 1.);
        let divider =
            (1. - (x - 117.).abs() * s).clamp(0., 1.) * (9. - (y - 23.).abs()).clamp(0., 1.);
        let face = blend(colors.surface, colors.primary, 0.10 + 0.05 * sheen);
        let mut color = blend(face, colors.line, rim * 0.9);
        color = blend(color, colors.accent, (0.25 * glow + signal).min(1.));
        color = blend(color, colors.line, divider);
        if escape && (key..=key + 34.).contains(&x) && (12.0..=34.0).contains(&y) {
            let dx = (x - key - 17.).abs() - 13.;
            let dy = (y - 23.).abs() - 7.;
            let dist = dx.max(0.).hypot(dy.max(0.)) - 4.;
            let keycap = (0.5 - dist * s).clamp(0., 1.);
            color = blend(
                color,
                colors.text,
                keycap * if dist > -1. { 0.28 } else { 0.10 },
            );
        }
        color = blend(color, colors.text, glyph);
        for v in &mut color {
            *v *= cover * 0.97 / alpha.max(0.0001);
        }
        *p = rgba(color, alpha);
    }
}
