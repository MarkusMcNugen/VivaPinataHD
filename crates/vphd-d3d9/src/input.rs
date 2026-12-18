//! Cursor and window coordinate translation. While supersampling is active the game believes the
//! screen is its internal render size; these hooks convert between that space and the real one
//! for the game's window, through the user32 imports it calls and its mouse window messages.

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::{CallWindowProcW, GWL_WNDPROC, SetWindowLongW, WNDPROC};
use windows::core::BOOL;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static SCALE_X: AtomicU32 = AtomicU32::new(0x3F80_0000);
static SCALE_Y: AtomicU32 = AtomicU32::new(0x3F80_0000);
static ORIGIN_X: AtomicI32 = AtomicI32::new(0);
static ORIGIN_Y: AtomicI32 = AtomicI32::new(0);
static WINDOW: AtomicUsize = AtomicUsize::new(0);
static PREV_WNDPROC: AtomicUsize = AtomicUsize::new(0);

const HOOKS: usize = 8;
const NAMES: [&str; HOOKS] =
    ["GetCursorPos", "SetCursorPos", "ScreenToClient", "ClientToScreen", "ClipCursor", "GetClientRect", "GetWindowRect", "GetSystemMetrics"];
static ORIG: [AtomicUsize; HOOKS] = [const { AtomicUsize::new(0) }; HOOKS];

fn orig(i: usize) -> usize {
    ORIG[i].load(Ordering::Acquire)
}

/// The scale while translation is active for `hwnd`, `None` otherwise.
fn scale_for(hwnd: HWND) -> Option<(f32, f32)> {
    if !ACTIVE.load(Ordering::Acquire) || hwnd.0 as usize != WINDOW.load(Ordering::Acquire) {
        return None;
    }
    Some((f32::from_bits(SCALE_X.load(Ordering::Acquire)), f32::from_bits(SCALE_Y.load(Ordering::Acquire))))
}

fn scale_any() -> Option<(f32, f32)> {
    scale_for(HWND(WINDOW.load(Ordering::Acquire) as *mut _))
}

fn origin() -> (i32, i32) {
    (ORIGIN_X.load(Ordering::Acquire), ORIGIN_Y.load(Ordering::Acquire))
}

fn screen_to_game(p: &mut POINT, (sx, sy): (f32, f32)) {
    let (ox, oy) = origin();
    p.x = ox + ((p.x - ox) as f32 * sx).round() as i32;
    p.y = oy + ((p.y - oy) as f32 * sy).round() as i32;
}

fn game_to_screen(p: &mut POINT, (sx, sy): (f32, f32)) {
    let (ox, oy) = origin();
    p.x = ox + ((p.x - ox) as f32 / sx).round() as i32;
    p.y = oy + ((p.y - oy) as f32 / sy).round() as i32;
}

/// Starts translating for `window`, whose client area shows the image reduced by `sx` x `sy`.
pub fn activate(window: HWND, sx: f32, sy: f32) {
    let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        ORIGIN_X.store(info.rcMonitor.left, Ordering::Release);
        ORIGIN_Y.store(info.rcMonitor.top, Ordering::Release);
    } else {
        crate::log::line("GetMonitorInfoW failed; translating around the origin (0, 0)");
    }
    SCALE_X.store(sx.to_bits(), Ordering::Release);
    SCALE_Y.store(sy.to_bits(), Ordering::Release);
    let previous_window = WINDOW.swap(window.0 as usize, Ordering::AcqRel);
    if previous_window != window.0 as usize || PREV_WNDPROC.load(Ordering::Acquire) == 0 {
        let prev = unsafe { SetWindowLongW(window, GWL_WNDPROC, wndproc as *const () as usize as i32) };
        if prev == 0 {
            crate::log::line(&format!("subclassing window {:p} failed; mouse messages untranslated", window.0));
        } else if prev as usize != wndproc as *const () as usize {
            PREV_WNDPROC.store(prev as usize, Ordering::Release);
        }
    }
    ACTIVE.store(true, Ordering::Release);
    crate::log::line(&format!("cursor translation on for window {:p}: scale {sx} x {sy}, origin {:?}", window.0, origin()));
}

/// Stops translating; the game is about to render at the screen's own size or reset.
pub fn deactivate() {
    ACTIVE.store(false, Ordering::Release);
}

fn pack(p: POINT) -> LPARAM {
    LPARAM(((p.y as i16 as u16 as u32) << 16 | (p.x as i16 as u16 as u32)) as i32 as isize)
}

fn unpack(l: LPARAM) -> POINT {
    POINT { x: (l.0 as u32 & 0xFFFF) as u16 as i16 as i32, y: ((l.0 as u32 >> 16) & 0xFFFF) as u16 as i16 as i32 }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let mut l = l;
    if let Some((sx, sy)) = scale_for(hwnd) {
        match msg {
            // Client-area coordinates: mouse move, left/right/middle buttons, X buttons.
            0x0200..=0x0209 | 0x020B..=0x020D => {
                let p = unpack(l);
                l = pack(POINT { x: (p.x as f32 * sx).round() as i32, y: (p.y as f32 * sy).round() as i32 });
            }
            // Screen coordinates: vertical and horizontal wheel.
            0x020A | 0x020E => {
                let mut p = unpack(l);
                screen_to_game(&mut p, (sx, sy));
                l = pack(p);
            }
            _ => {}
        }
    }
    let prev: WNDPROC = unsafe { core::mem::transmute(PREV_WNDPROC.load(Ordering::Acquire)) };
    unsafe { CallWindowProcW(prev, hwnd, msg, w, l) }
}

/// Records the game's window when its device is created, at any render size; translation stays
/// as it is. Test mode posts its mouse messages to this window.
pub fn note_window(window: HWND) {
    WINDOW.store(window.0 as usize, Ordering::Release);
}

/// The game's window once its device exists.
pub fn game_window() -> Option<HWND> {
    match WINDOW.load(Ordering::Acquire) {
        0 => None,
        w => Some(HWND(w as *mut _)),
    }
}

unsafe extern "system" fn get_cursor_pos(p: *mut POINT) -> BOOL {
    crate::autotest::note_poll(crate::autotest::POLL_CURSOR);
    let f: unsafe extern "system" fn(*mut POINT) -> BOOL = unsafe { core::mem::transmute(orig(0)) };
    let r = match (crate::autotest::virtual_cursor(), unsafe { p.as_mut() }) {
        (Some((x, y)), Some(out)) => {
            let (ox, oy) = origin();
            *out = POINT { x: ox + x, y: oy + y };
            BOOL(1)
        }
        _ => unsafe { f(p) },
    };
    if let (true, Some(s), Some(p)) = (r.as_bool(), scale_any(), unsafe { p.as_mut() }) {
        screen_to_game(p, s);
    }
    r
}

unsafe extern "system" fn set_cursor_pos(x: i32, y: i32) -> BOOL {
    let f: unsafe extern "system" fn(i32, i32) -> BOOL = unsafe { core::mem::transmute(orig(1)) };
    let mut p = POINT { x, y };
    if let Some(s) = scale_any() {
        game_to_screen(&mut p, s);
    }
    unsafe { f(p.x, p.y) }
}

unsafe extern "system" fn screen_to_client(hwnd: HWND, p: *mut POINT) -> BOOL {
    let f: unsafe extern "system" fn(HWND, *mut POINT) -> BOOL = unsafe { core::mem::transmute(orig(2)) };
    let (Some((sx, sy)), Some(pt)) = (scale_for(hwnd), unsafe { p.as_mut() }) else { return unsafe { f(hwnd, p) } };
    game_to_screen(pt, (sx, sy));
    let r = unsafe { f(hwnd, pt) };
    pt.x = (pt.x as f32 * sx).round() as i32;
    pt.y = (pt.y as f32 * sy).round() as i32;
    r
}

unsafe extern "system" fn client_to_screen(hwnd: HWND, p: *mut POINT) -> BOOL {
    let f: unsafe extern "system" fn(HWND, *mut POINT) -> BOOL = unsafe { core::mem::transmute(orig(3)) };
    let (Some((sx, sy)), Some(pt)) = (scale_for(hwnd), unsafe { p.as_mut() }) else { return unsafe { f(hwnd, p) } };
    pt.x = (pt.x as f32 / sx).round() as i32;
    pt.y = (pt.y as f32 / sy).round() as i32;
    let r = unsafe { f(hwnd, pt) };
    screen_to_game(pt, (sx, sy));
    r
}

unsafe extern "system" fn clip_cursor(rect: *const RECT) -> BOOL {
    let f: unsafe extern "system" fn(*const RECT) -> BOOL = unsafe { core::mem::transmute(orig(4)) };
    let (Some(s), Some(r)) = (scale_any(), unsafe { rect.as_ref() }) else { return unsafe { f(rect) } };
    let mut a = POINT { x: r.left, y: r.top };
    let mut b = POINT { x: r.right, y: r.bottom };
    game_to_screen(&mut a, s);
    game_to_screen(&mut b, s);
    let real = RECT { left: a.x, top: a.y, right: b.x, bottom: b.y };
    unsafe { f(&real) }
}

unsafe extern "system" fn get_client_rect(hwnd: HWND, rect: *mut RECT) -> BOOL {
    let f: unsafe extern "system" fn(HWND, *mut RECT) -> BOOL = unsafe { core::mem::transmute(orig(5)) };
    let r = unsafe { f(hwnd, rect) };
    if let (true, Some((sx, sy)), Some(rc)) = (r.as_bool(), scale_for(hwnd), unsafe { rect.as_mut() }) {
        rc.right = (rc.right as f32 * sx).round() as i32;
        rc.bottom = (rc.bottom as f32 * sy).round() as i32;
    }
    r
}

unsafe extern "system" fn get_window_rect(hwnd: HWND, rect: *mut RECT) -> BOOL {
    let f: unsafe extern "system" fn(HWND, *mut RECT) -> BOOL = unsafe { core::mem::transmute(orig(6)) };
    let r = unsafe { f(hwnd, rect) };
    if let (true, Some(s), Some(rc)) = (r.as_bool(), scale_for(hwnd), unsafe { rect.as_mut() }) {
        let mut a = POINT { x: rc.left, y: rc.top };
        let mut b = POINT { x: rc.right, y: rc.bottom };
        screen_to_game(&mut a, s);
        screen_to_game(&mut b, s);
        *rc = RECT { left: a.x, top: a.y, right: b.x, bottom: b.y };
    }
    r
}

unsafe extern "system" fn get_system_metrics(index: i32) -> i32 {
    let f: unsafe extern "system" fn(i32) -> i32 = unsafe { core::mem::transmute(orig(7)) };
    let v = unsafe { f(index) };
    match (index, scale_any()) {
        (0, Some((sx, _))) => (v as f32 * sx).round() as i32,
        (1, Some((_, sy))) => (v as f32 * sy).round() as i32,
        _ => v,
    }
}

/// Redirects the game's user32 imports listed in `NAMES` through the translating hooks.
pub unsafe fn install() {
    let hooks: [usize; HOOKS] = [
        get_cursor_pos as *const () as usize,
        set_cursor_pos as *const () as usize,
        screen_to_client as *const () as usize,
        client_to_screen as *const () as usize,
        clip_cursor as *const () as usize,
        get_client_rect as *const () as usize,
        get_window_rect as *const () as usize,
        get_system_metrics as *const () as usize,
    ];
    let mut report = Vec::with_capacity(HOOKS);
    for i in 0..HOOKS {
        match unsafe { crate::hook::patch_import("user32.dll", NAMES[i], hooks[i]) } {
            Some(prev) => {
                ORIG[i].store(prev, Ordering::Release);
                report.push(format!("{} hooked", NAMES[i]));
            }
            None => report.push(format!("{} not imported", NAMES[i])),
        }
    }
    crate::log::line(&format!("cursor hooks: {}", report.join(", ")));
}
