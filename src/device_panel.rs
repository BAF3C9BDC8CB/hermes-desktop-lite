//! Temporary presentation of the existing chat window during a desktop-control turn.
use std::{cell::Cell, mem, ptr};

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    UI::{
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy)]
struct Routing {
    chat: HWND,
    mirror: HWND,
    thumbnail: isize,
    showing_mirror: bool,
    input_active: bool,
}

thread_local! {
    static ROUTING: Cell<Option<Routing>> = const { Cell::new(None) };
}

impl Routing {
    fn present(mut self, mirror: bool) {
        if self.showing_mirror == mirror {
            return;
        }
        self.showing_mirror = mirror;
        ROUTING.set(Some(self));
        unsafe {
            if mirror {
                // Match the chat's client pixels 1:1. GetWindowRect also
                // includes invisible resize borders on Windows.
                let mut r = RECT::default();
                GetClientRect(self.chat, &mut r);
                let mut origin = POINT::default();
                ClientToScreen(self.chat, &mut origin);
                let props = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION,
                    rcDestination: RECT {
                        left: 0,
                        top: 0,
                        right: r.right - r.left,
                        bottom: r.bottom - r.top,
                    },
                    ..Default::default()
                };
                DwmUpdateThumbnailProperties(self.thumbnail, &props);
                SetWindowPos(
                    self.mirror,
                    HWND_TOPMOST,
                    origin.x,
                    origin.y,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                );
                SetWindowPos(
                    self.chat,
                    HWND_BOTTOM,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            } else {
                SetWindowPos(
                    self.chat,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                ShowWindow(self.mirror, SW_HIDE);
            }
        }
    }
}

// Windows Ink can ignore a stroke that starts under an interactive HWND even
// with WS_EX_TRANSPARENT. During delivery the DWM visual stays above the
// canvas while the real chat sits below it. Physical buttons restore the chat.
unsafe extern "system" fn route_mouse(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && let Some(route) = ROUTING.get()
    {
        let event = unsafe { &*(data as *const MSLLHOOKSTRUCT) };
        let injected = event.flags & LLMHF_INJECTED != 0;
        if route.input_active && injected {
            route.present(true);
        } else if route.showing_mirror
            && ((!route.input_active && !injected && msg as u32 == WM_MOUSEMOVE)
                || matches!(
                    msg as u32,
                    WM_LBUTTONDOWN
                        | WM_RBUTTONDOWN
                        | WM_MBUTTONDOWN
                        | WM_XBUTTONDOWN
                        | WM_MOUSEWHEEL
                        | WM_MOUSEHWHEEL
                ))
        {
            let mut rect = RECT::default();
            if unsafe { GetWindowRect(route.chat, &mut rect) } != 0
                && event.pt.x >= rect.left
                && event.pt.x < rect.right
                && event.pt.y >= rect.top
                && event.pt.y < rect.bottom
            {
                route.present(false);
            }
        }
    }
    unsafe { CallNextHookEx(ptr::null_mut(), code, msg, data) }
}

struct Mirror {
    hwnd: HWND,
    thumbnail: isize,
}

impl Mirror {
    fn new(chat: HWND, alpha: u8) -> Option<Self> {
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
                windows_sys::w!("STATIC"),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            if hwnd.is_null() {
                return None;
            }
            let mut mirror = Self { hwnd, thumbnail: 0 };
            if SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) == 0
                || SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0
                || DwmRegisterThumbnail(hwnd, chat, &mut mirror.thumbnail) < 0
            {
                return None;
            }
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                fSourceClientAreaOnly: 1,
                fVisible: 1,
                opacity: 255,
                ..Default::default()
            };
            (DwmUpdateThumbnailProperties(mirror.thumbnail, &props) >= 0).then_some(mirror)
        }
    }
}

impl Drop for Mirror {
    fn drop(&mut self) {
        unsafe {
            if self.thumbnail != 0 {
                DwmUnregisterThumbnail(self.thumbnail);
            }
            DestroyWindow(self.hwnd);
        }
    }
}

// Native moves deliver WM_SIZE synchronously, while the chat is borrowed by
// its device callback. Let GPUI update its viewport after the callback returns.
fn queue_layout(hwnd: HWND) {
    unsafe {
        let mut rect = RECT::default();
        if IsIconic(hwnd) == 0 && GetClientRect(hwnd, &mut rect) != 0 {
            let kind = if IsZoomed(hwnd) != 0 {
                SIZE_MAXIMIZED
            } else {
                SIZE_RESTORED
            };
            let dimensions = (rect.bottom as usize) << 16 | rect.right as usize;
            PostMessageW(hwnd, WM_SIZE, kind as WPARAM, dimensions as LPARAM);
        }
    }
}

// The full desktop has a wider minimum. Only the compact chat needs to fit
// below it; let GPUI apply its normal tracking limits everywhere else.
unsafe extern "system" fn compact_limits(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    width: usize,
) -> LRESULT {
    let result = unsafe { DefSubclassProc(hwnd, msg, w, l) };
    if msg == WM_GETMINMAXINFO {
        let limits = unsafe { &mut *(l as *mut MINMAXINFO) };
        limits.ptMinTrackSize.x = limits.ptMinTrackSize.x.min(width as i32);
    }
    result
}

pub(crate) struct ControlPanel {
    hwnd: usize,
    hook: usize,
    mirror: Option<Mirror>,
    original: RECT,
    dpi: u32,
    placement: WINDOWPLACEMENT,
    style: u32,
    affinity: u32,
    layered: Option<(u32, u8, u32)>,
    calls: usize,
}

impl ControlPanel {
    pub(crate) fn open(window: &Window, alpha: u8, interactive: bool) -> Option<Self> {
        let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        Self::open_hwnd(raw.hwnd.get() as HWND, alpha, interactive)
    }

    fn open_hwnd(hwnd: HWND, alpha: u8, interactive: bool) -> Option<Self> {
        unsafe {
            let mut original = RECT::default();
            if GetWindowRect(hwnd, &mut original) == 0 {
                return None;
            }
            let mut placement = WINDOWPLACEMENT {
                length: mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            let mut monitor = MONITORINFO {
                cbSize: mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &mut placement) == 0
                || GetMonitorInfoW(
                    MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                    &mut monitor,
                ) == 0
            {
                return None;
            }
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let mut affinity = WDA_NONE;
            GetWindowDisplayAffinity(hwnd, &mut affinity);
            let (mut key, mut saved_alpha, mut flags) = (0, 0, 0);
            let layered = (style & WS_EX_LAYERED != 0
                && GetLayeredWindowAttributes(hwnd, &mut key, &mut saved_alpha, &mut flags) != 0)
                .then_some((key, saved_alpha, flags));
            let (mirror, hook) = if interactive {
                (None, ptr::null_mut())
            } else {
                let mirror = Mirror::new(hwnd, alpha)?;
                let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(route_mouse), ptr::null_mut(), 0);
                if hook.is_null() {
                    return None;
                }
                (Some(mirror), hook)
            };
            let panel = Self {
                original,
                dpi: GetDpiForWindow(hwnd),
                hwnd: hwnd as usize,
                hook: hook as usize,
                mirror,
                placement,
                style,
                affinity,
                layered,
                calls: 0,
            };
            SetWindowLongW(hwnd, GWL_EXSTYLE, (style | WS_EX_LAYERED) as i32);
            if SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) == 0
                || SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0
            {
                return None;
            }
            let area = monitor.rcWork;
            let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.;
            let margin = (12. * scale).round() as i32;
            let available = area.right - area.left;
            let width = (available * 28 / 100)
                .clamp((440. * scale) as i32, (550. * scale) as i32)
                .min(available - 2 * margin);
            let limits = width as usize;
            if SetWindowSubclass(hwnd, Some(compact_limits), 1, limits) == 0 {
                return None;
            }
            if IsZoomed(hwnd) != 0 || IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            let mut limits = MINMAXINFO::default();
            SendMessageW(
                hwnd,
                WM_GETMINMAXINFO,
                0,
                (&mut limits as *mut MINMAXINFO) as LPARAM,
            );
            let work_height = area.bottom - area.top;
            let height = (work_height * 58 / 100)
                .max(limits.ptMinTrackSize.y)
                .min(work_height);
            if SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                area.right - margin - width,
                area.top + (work_height - height) / 2,
                width,
                height,
                SWP_NOACTIVATE,
            ) == 0
            {
                return None;
            }
            queue_layout(hwnd);
            if let Some(mirror) = &panel.mirror {
                ROUTING.set(Some(Routing {
                    chat: hwnd,
                    mirror: mirror.hwnd,
                    thumbnail: mirror.thumbnail,
                    showing_mirror: false,
                    input_active: false,
                }));
            }
            Some(panel)
        }
    }

    pub(crate) fn set_alpha(&self, alpha: u8) {
        unsafe {
            SetLayeredWindowAttributes(self.hwnd as HWND, 0, alpha, LWA_ALPHA);
            if let Some(mirror) = &self.mirror {
                SetLayeredWindowAttributes(mirror.hwnd, 0, alpha, LWA_ALPHA);
            }
        }
    }

    pub(crate) fn begin_call(&mut self) {
        if self.mirror.is_none() {
            return;
        }
        self.calls += 1;
        if self.calls == 1
            && let Some(mut route) = ROUTING.get()
        {
            route.input_active = true;
            ROUTING.set(Some(route));
            route.present(true);
        }
    }

    pub(crate) fn end_call(&mut self) {
        if self.calls == 0 {
            return;
        }
        self.calls -= 1;
        if self.calls == 0
            && let Some(mut route) = ROUTING.get()
        {
            // Model thinking and captures leave the same visual on screen.
            // The user's pointer can now reveal the interactive chat on hover.
            route.input_active = false;
            ROUTING.set(Some(route));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows desktop with DWM"]
    fn restores_physical_window_after_main_control() {
        struct Fixture(HWND);
        impl Drop for Fixture {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        let rect = |hwnd| unsafe {
            let mut r = RECT::default();
            assert_ne!(GetWindowRect(hwnd, &mut r), 0);
            (r.left, r.top, r.right, r.bottom)
        };
        let fixture = Fixture(unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows_sys::w!("STATIC"),
                windows_sys::w!("Lite panel test"),
                WS_POPUP | WS_THICKFRAME,
                42,
                46,
                1050,
                640,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        });
        let hwnd = fixture.0;
        assert!(!hwnd.is_null());
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let original = rect(hwnd);
        for interactive in [true, false] {
            let panel = ControlPanel::open_hwnd(hwnd, 204, interactive).unwrap();
            assert_ne!(rect(hwnd), original);
            drop(panel);
            assert_eq!(rect(hwnd), original);
            assert_eq!(
                unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST,
                0
            );
        }
    }
}

impl Drop for ControlPanel {
    fn drop(&mut self) {
        let hwnd = self.hwnd as HWND;
        ROUTING.set(None);
        unsafe {
            if self.hook != 0 {
                UnhookWindowsHookEx(self.hook as HHOOK);
            }
            if IsWindow(hwnd) == 0 {
                return;
            }
            RemoveWindowSubclass(hwnd, Some(compact_limits), 1);
            if let Some(mirror) = &self.mirror {
                ShowWindow(mirror.hwnd, SW_HIDE);
            }
            SetWindowDisplayAffinity(hwnd, self.affinity);
            if let Some((key, alpha, flags)) = self.layered {
                SetLayeredWindowAttributes(hwnd, key, alpha, flags);
            }
            let mask = WS_EX_LAYERED | WS_EX_TRANSPARENT;
            let current = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            SetWindowLongW(
                hwnd,
                GWL_EXSTYLE,
                ((current & !mask) | (self.style & mask)) as i32,
            );
            let order = if self.style & WS_EX_TOPMOST != 0 {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            SetWindowPos(
                hwnd,
                order,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let mut placement = self.placement;
            if placement.showCmd == SW_SHOWNORMAL as u32 {
                placement.showCmd = SW_SHOWNOACTIVATE as u32;
            }
            SetWindowPlacement(hwnd, &placement);
            // WINDOWPLACEMENT uses workspace coordinates. Compare physical
            // rectangles only on the same DPI and an available monitor.
            let r = self.original;
            let mut now = RECT::default();
            if self.placement.showCmd == SW_SHOWNORMAL as u32
                && self.dpi == GetDpiForWindow(hwnd)
                && !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_null()
                && GetWindowRect(hwnd, &mut now) != 0
                && (now.left, now.top, now.right, now.bottom) != (r.left, r.top, r.right, r.bottom)
            {
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
            queue_layout(hwnd);
        }
    }
}
