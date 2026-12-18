//! Sharp menu text.
//!
//! The game's XUI menus rasterize glyphs at the 1280x720 design size into 256x256 A8R8G8B8
//! managed pages, one partial `LockRect` per glyph cell, and a vertex shader scales the text
//! quads four times onto the 5120x2880 render target. Each page gets a 1024x1024 companion in
//! the default pool holding every uploaded cell rebuilt at four times its size, and binding a
//! page binds its companion: the quads keep their layout and sample four times the texels.
//!
//! A cell is rebuilt from the page with Catmull-Rom interpolation clamped to the cell, so
//! neighboring glyphs never bleed in. In a cell with sharp coverage edges the interpolated alpha
//! is steepened back to a one-pixel edge; a blurred cell (a shadow or glow) keeps the smooth
//! result, and premultiplied color follows its alpha. Companions live in video memory only;
//! they are released before a device reset and rebuilt cell by cell from the managed pages.
//!
//! The page table's lock is never held across a call that can call into this library's hooks:
//! creating a texture runs `texture_created`, which takes it.

use core::ffi::c_void;
use core::mem::{offset_of, transmute};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D9::*;
use windows::core::{HRESULT, Interface};

type TextureLockFn = unsafe extern "system" fn(*mut c_void, u32, *mut D3DLOCKED_RECT, *const RECT, u32) -> HRESULT;

const PAGE: u32 = 256;
const SCALE: u32 = 4;
/// Largest step between neighboring alpha values, out of 255, that a cell with sharp coverage
/// edges has; one-pixel antialiased edges step by 128 or more, blurred cells by far less.
const SHARP_STEP: u8 = 96;

static O_TEXTURE_LOCK: AtomicUsize = AtomicUsize::new(0);
static LOCK_HOOKED: AtomicBool = AtomicBool::new(false);

/// A companion texture. The game's device is created without `D3DCREATE_MULTITHREADED` and is
/// used from its render thread; the mutex around the page table orders every access.
struct Companion(IDirect3DTexture9);
unsafe impl Send for Companion {}

/// A glyph page: the cells uploaded to it, the ones not yet rebuilt, and its companion.
struct Page {
    cells: Vec<RECT>,
    dirty: Vec<RECT>,
    companion: Option<Companion>,
    /// Creating the companion failed; the page is drawn as the game made it until the next
    /// device reset.
    failed: bool,
}

/// Pages and the textures that may become pages, by address.
#[derive(Default)]
struct Pages {
    candidates: std::collections::HashSet<usize>,
    pages: HashMap<usize, Page>,
}

static PAGES: LazyLock<Mutex<Pages>> = LazyLock::new(|| Mutex::new(Pages::default()));

fn pages() -> MutexGuard<'static, Pages> {
    match PAGES.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn enabled() -> bool {
    let c = crate::config::get();
    c.sharp_text || c.trace
}

/// Notes a texture the game created: an address reused by a new texture stops being a page,
/// and a 256x256 single-level A8R8G8B8 managed texture may become one. Hooks texture locking
/// on the first texture.
pub fn texture_created(texture: *mut c_void, w: u32, h: u32, levels: u32, format: D3DFORMAT, pool: D3DPOOL) {
    if texture.is_null() || !enabled() {
        return;
    }
    if !LOCK_HOOKED.swap(true, Ordering::AcqRel) {
        unsafe { crate::render::replace(texture, offset_of!(IDirect3DTexture9_Vtbl, LockRect), texture_lock as *const () as usize, &O_TEXTURE_LOCK) };
    }
    forget(texture);
    if crate::config::get().sharp_text && (w, h, levels) == (PAGE, PAGE, 1) && format == D3DFMT_A8R8G8B8 && pool == D3DPOOL_MANAGED {
        pages().candidates.insert(texture as usize);
    }
}

/// Drops any page or candidate at the address of a newly created texture of any kind.
pub fn forget(texture: *mut c_void) {
    let key = texture as usize;
    let mut p = pages();
    p.pages.remove(&key);
    p.candidates.remove(&key);
}

unsafe extern "system" fn texture_lock(this: *mut c_void, level: u32, out: *mut D3DLOCKED_RECT, rect: *const RECT, flags: u32) -> HRESULT {
    let hr = unsafe { original_lock()(this, level, out, rect, flags) };
    if crate::config::get().trace {
        crate::probe::note_lock(this as usize, format!("level {level}"), rect, flags, hr);
    }
    if hr.is_ok() && level == 0 && flags & D3DLOCK_READONLY as u32 == 0 {
        note_upload(this as usize, unsafe { rect.as_ref() }.copied());
    }
    hr
}

fn original_lock() -> TextureLockFn {
    unsafe { transmute::<usize, TextureLockFn>(O_TEXTURE_LOCK.load(Ordering::Acquire)) }
}

/// Records a write lock on a page or candidate: a rectangle is a glyph cell, the whole level
/// clears the page.
fn note_upload(texture: usize, rect: Option<RECT>) {
    let mut p = pages();
    if let Some(page) = p.pages.get_mut(&texture) {
        match rect {
            Some(r) => {
                page.cells.retain(|c| !overlaps(c, &r));
                page.cells.push(r);
                page.dirty.push(r);
            }
            None => {
                page.cells.clear();
                page.dirty.clear();
                page.companion = None;
            }
        }
        return;
    }
    if let Some(r) = rect
        && p.candidates.remove(&texture)
    {
        p.pages.insert(texture, Page { cells: vec![r], dirty: vec![r], companion: None, failed: false });
    }
}

fn overlaps(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// The texture to bind in place of `texture`: its companion, brought up to date, when it is a
/// glyph page, else `texture` itself.
pub fn substitute(device: *mut c_void, texture: *mut c_void) -> *mut c_void {
    if texture.is_null() || !crate::config::get().sharp_text {
        return texture;
    }
    let key = texture as usize;
    let needs_companion = {
        let mut p = pages();
        let Some(page) = p.pages.get(&key) else { return texture };
        if page.failed {
            return texture;
        }
        let missing = page.companion.is_none();
        if !still_page(texture) {
            p.pages.remove(&key);
            return texture;
        }
        missing
    };
    if needs_companion {
        // No lock is held here: CreateTexture runs through this library's hook, which takes the
        // page table's lock.
        let created = create_companion(device);
        let mut p = pages();
        let Some(page) = p.pages.get_mut(&key) else { return texture };
        match created {
            Ok(companion) => {
                page.companion = Some(Companion(companion));
                page.dirty = page.cells.clone();
            }
            Err(e) => {
                page.failed = true;
                crate::log::line(&format!("sharp text: creating a {0}x{0} companion failed: {e}; this page stays as drawn", PAGE * SCALE));
                return texture;
            }
        }
    }
    let mut p = pages();
    let Some(page) = p.pages.get_mut(&key) else { return texture };
    let Some(Companion(companion)) = page.companion.as_ref() else { return texture };
    let dirty = std::mem::take(&mut page.dirty);
    for cell in &dirty {
        if let Err(e) = rebuild(texture, companion, cell) {
            crate::log::line(&format!("sharp text: rebuilding cell {:?} failed: {e}", (cell.left, cell.top, cell.right, cell.bottom)));
        }
    }
    if !dirty.is_empty() && crate::config::get().trace {
        dump(texture);
    }
    companion.as_raw()
}

/// Whether the object at a page's address is still a 256x256 A8R8G8B8 managed texture; an
/// address freed and reused by a cube or volume texture is not.
fn still_page(texture: *mut c_void) -> bool {
    let Some(base) = (unsafe { IDirect3DBaseTexture9::from_raw_borrowed(&texture) }) else { return false };
    if unsafe { base.GetType() } != D3DRTYPE_TEXTURE {
        return false;
    }
    let Some(t) = (unsafe { IDirect3DTexture9::from_raw_borrowed(&texture) }) else { return false };
    let mut d = D3DSURFACE_DESC::default();
    match unsafe { t.GetLevelDesc(0, &mut d) } {
        Ok(()) => (d.Width, d.Height, d.Format, d.Pool) == (PAGE, PAGE, D3DFMT_A8R8G8B8, D3DPOOL_MANAGED),
        Err(e) => {
            crate::log::line(&format!("sharp text: GetLevelDesc on page {:#x} failed: {e}; page dropped", texture as usize));
            false
        }
    }
}

fn create_companion(device: *mut c_void) -> windows::core::Result<IDirect3DTexture9> {
    let Some(dev) = (unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }) else {
        return Err(windows::core::Error::from_hresult(HRESULT(0x8876_086C_u32 as i32)));
    };
    let side = PAGE * SCALE;
    let mut out: Option<IDirect3DTexture9> = None;
    unsafe { dev.CreateTexture(side, side, 1, D3DUSAGE_DYNAMIC as u32, D3DFMT_A8R8G8B8, D3DPOOL_DEFAULT, &mut out, core::ptr::null_mut()) }?;
    let companion = out.ok_or_else(|| windows::core::Error::from_hresult(HRESULT(0x8876_086C_u32 as i32)))?;
    let mut locked = D3DLOCKED_RECT::default();
    let hr = unsafe { original_lock()(companion.as_raw(), 0, &mut locked, core::ptr::null(), D3DLOCK_DISCARD as u32) };
    if hr.is_err() {
        return Err(windows::core::Error::from_hresult(hr));
    }
    for y in 0..side as usize {
        let row = unsafe { (locked.pBits as *mut u8).add(y * locked.Pitch as usize) };
        unsafe { core::ptr::write_bytes(row, 0, (side * 4) as usize) };
    }
    unsafe { companion.UnlockRect(0) }?;
    Ok(companion)
}

/// Reads `cell` of `page` and writes it rebuilt at four times its size into `companion`.
fn rebuild(page: *mut c_void, companion: &IDirect3DTexture9, cell: &RECT) -> Result<(), String> {
    let (w, h) = ((cell.right - cell.left) as usize, (cell.bottom - cell.top) as usize);
    if w == 0 || h == 0 || cell.right > PAGE as i32 || cell.bottom > PAGE as i32 || cell.left < 0 || cell.top < 0 {
        return Err("cell outside the page".into());
    }
    let mut source = vec![0u8; w * h * 4];
    let mut locked = D3DLOCKED_RECT::default();
    let hr = unsafe { original_lock()(page, 0, &mut locked, cell, D3DLOCK_READONLY as u32) };
    if hr.is_err() {
        return Err(format!("reading the page failed: {:#010x}", hr.0));
    }
    for y in 0..h {
        let row = unsafe { core::slice::from_raw_parts((locked.pBits as *const u8).add(y * locked.Pitch as usize), w * 4) };
        source[y * w * 4..(y + 1) * w * 4].copy_from_slice(row);
    }
    if let Some(p) = unsafe { IDirect3DTexture9::from_raw_borrowed(&page) }
        && let Err(e) = unsafe { p.UnlockRect(0) }
    {
        return Err(format!("unlocking the page failed: {e}"));
    }
    let big = upscale(&source, w, h);
    let target = RECT {
        left: cell.left * SCALE as i32,
        top: cell.top * SCALE as i32,
        right: cell.right * SCALE as i32,
        bottom: cell.bottom * SCALE as i32,
    };
    let mut locked = D3DLOCKED_RECT::default();
    let hr = unsafe { original_lock()(companion.as_raw(), 0, &mut locked, &target, 0) };
    if hr.is_err() {
        return Err(format!("writing the companion failed: {:#010x}", hr.0));
    }
    let row_bytes = w * SCALE as usize * 4;
    for y in 0..h * SCALE as usize {
        let row = unsafe { core::slice::from_raw_parts_mut((locked.pBits as *mut u8).add(y * locked.Pitch as usize), row_bytes) };
        row.copy_from_slice(&big[y * row_bytes..(y + 1) * row_bytes]);
    }
    unsafe { companion.UnlockRect(0) }.map_err(|e| format!("unlocking the companion failed: {e}"))
}

/// Catmull-Rom weights for the four taps around each of the four output positions inside one
/// source texel at 4x: output `r` of texel `q` sits at source `q + (r - 1.5) / 4`.
const WEIGHTS: [(i32, [f32; 4]); 4] = [
    (-1, catmull_rom(0.625)),
    (-1, catmull_rom(0.875)),
    (0, catmull_rom(0.125)),
    (0, catmull_rom(0.375)),
];

const fn catmull_rom(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [(-t3 + 2.0 * t2 - t) * 0.5, (3.0 * t3 - 5.0 * t2 + 2.0) * 0.5, (-3.0 * t3 + 4.0 * t2 + t) * 0.5, (t3 - t2) * 0.5]
}

/// One channel-interleaved line of `n` texels resampled to `4 n`, taps clamped to the line.
fn resample(line: &[f32], n: usize, out: &mut [f32]) {
    for o in 0..n * SCALE as usize {
        let (q, r) = (o / SCALE as usize, o % SCALE as usize);
        let (base, w) = WEIGHTS[r];
        for c in 0..4 {
            let mut v = 0.0;
            for (k, wk) in w.iter().enumerate() {
                let i = (q as i32 + base - 1 + k as i32).clamp(0, n as i32 - 1) as usize;
                v += wk * line[i * 4 + c];
            }
            out[o * 4 + c] = v;
        }
    }
}

/// A BGRA cell of `w` by `h` texels rebuilt at four times its size.
fn upscale(source: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (bw, bh) = (w * SCALE as usize, h * SCALE as usize);
    let sharp = (0..h).any(|y| {
        (0..w).any(|x| {
            let a = source[(y * w + x) * 4 + 3];
            let right = if x + 1 < w { source[(y * w + x + 1) * 4 + 3] } else { a };
            let down = if y + 1 < h { source[((y + 1) * w + x) * 4 + 3] } else { a };
            a.abs_diff(right) >= SHARP_STEP || a.abs_diff(down) >= SHARP_STEP
        })
    });
    let premultiplied = source.as_chunks::<4>().0.iter().all(|p| p[0].max(p[1]).max(p[2]) <= p[3].saturating_add(2));
    let floats: Vec<f32> = source.iter().map(|&b| f32::from(b)).collect();
    let mut wide = vec![0f32; bw * h * 4];
    for y in 0..h {
        resample(&floats[y * w * 4..(y + 1) * w * 4], w, &mut wide[y * bw * 4..(y + 1) * bw * 4]);
    }
    let mut column = vec![0f32; h * 4];
    let mut tall = vec![0f32; bh * 4];
    let mut out = vec![0u8; bw * bh * 4];
    for x in 0..bw {
        for y in 0..h {
            column[y * 4..y * 4 + 4].copy_from_slice(&wide[(y * bw + x) * 4..(y * bw + x) * 4 + 4]);
        }
        resample(&column, h, &mut tall);
        for y in 0..bh {
            let p = &tall[y * 4..y * 4 + 4];
            let smooth = p[3].clamp(0.0, 255.0);
            let alpha = if sharp { (127.5 + (smooth - 127.5) * SCALE as f32).clamp(0.0, 255.0) } else { smooth };
            let color = |v: f32| {
                let v = if premultiplied && smooth > 0.5 { v * alpha / smooth } else { v };
                let v = if premultiplied { v.min(alpha) } else { v };
                v.clamp(0.0, 255.0).round() as u8
            };
            let at = (y * bw + x) * 4;
            out[at..at + 4].copy_from_slice(&[color(p[0]), color(p[1]), color(p[2]), alpha.round() as u8]);
        }
    }
    out
}

/// Writes a page as it stands to `%LOCALAPPDATA%\VivaPinataHD\trace\glyphs_<address>.dds`.
fn dump(page: *mut c_void) {
    let mut locked = D3DLOCKED_RECT::default();
    let hr = unsafe { original_lock()(page, 0, &mut locked, core::ptr::null(), D3DLOCK_READONLY as u32) };
    if hr.is_err() {
        crate::log::line(&format!("sharp text: reading page {:#x} for the trace failed: {:#010x}", page as usize, hr.0));
        return;
    }
    let side = PAGE as usize;
    let mut file = dds_header(PAGE, PAGE);
    for y in 0..side {
        let row = unsafe { core::slice::from_raw_parts((locked.pBits as *const u8).add(y * locked.Pitch as usize), side * 4) };
        file.extend_from_slice(row);
    }
    if let Some(p) = unsafe { IDirect3DTexture9::from_raw_borrowed(&page) }
        && let Err(e) = unsafe { p.UnlockRect(0) }
    {
        crate::log::line(&format!("sharp text: unlocking page {:#x} after the trace read failed: {e}", page as usize));
    }
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        crate::log::line("sharp text: LOCALAPPDATA unset; page not dumped");
        return;
    };
    let dir = std::path::Path::new(&base).join("VivaPinataHD").join("trace");
    let path = dir.join(format!("glyphs_{:08x}.dds", page as usize));
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, &file)) {
        crate::log::line(&format!("sharp text: writing {} failed: {e}", path.display()));
    }
}

/// The 128-byte header of an uncompressed A8R8G8B8 DDS file.
fn dds_header(w: u32, h: u32) -> Vec<u8> {
    let mut d = Vec::with_capacity(128);
    for v in [
        0x2053_4444u32, // "DDS "
        124,
        0x0000_100F, // CAPS | HEIGHT | WIDTH | PITCH | PIXELFORMAT
        h,
        w,
        w * 4,
        0,
        1,
    ] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d.extend_from_slice(&[0u8; 44]);
    for v in [32u32, 0x41, 0, 32, 0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000, 0x1000, 0, 0, 0, 0] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d
}

/// Releases every companion; called before the device resets. The pages keep their cells and
/// get new companions the next time they are bound.
pub fn release_companions() {
    for page in pages().pages.values_mut() {
        page.companion = None;
        page.failed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{dds_header, upscale};

    /// A BGRA cell of `w` by `h` from a per-texel (color, alpha) function.
    fn cell(w: usize, h: usize, f: impl Fn(usize, usize) -> (u8, u8)) -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let (c, a) = f(x, y);
                out.extend_from_slice(&[c, c, c, a]);
            }
        }
        out
    }

    fn alpha_row(big: &[u8], w: usize, y: usize) -> Vec<u8> {
        (0..w).map(|x| big[(y * w + x) * 4 + 3]).collect()
    }

    #[test]
    fn a_hard_edge_comes_out_one_pixel_wide_at_four_times_the_size() {
        let src = cell(8, 4, |x, _| (255, if x < 4 { 255 } else { 0 }));
        let big = upscale(&src, 8, 4);
        assert_eq!(big.len(), 32 * 16 * 4);
        let row = alpha_row(&big, 32, 8);
        let partial = row.iter().filter(|&&a| a != 0 && a != 255).count();
        assert!(partial <= 2, "edge spans {partial} partial texels: {row:?}");
        assert_eq!(row[..14].iter().filter(|&&a| a == 255).count(), 14, "inside: {row:?}");
        assert_eq!(row[18..].iter().filter(|&&a| a == 0).count(), 14, "outside: {row:?}");
    }

    #[test]
    fn a_uniform_cell_stays_uniform() {
        let src = cell(4, 4, |_, _| (200, 180));
        let big = upscale(&src, 4, 4);
        assert!(big.chunks(4).all(|p| p == [200, 200, 200, 180]), "changed: {:?}", &big[..16]);
    }

    #[test]
    fn a_blurred_ramp_stays_smooth() {
        let src = cell(12, 2, |x, _| (255, (x * 20) as u8));
        let big = upscale(&src, 12, 2);
        let row = alpha_row(&big, 48, 4);
        let steepest = row.windows(2).map(|w| w[0].abs_diff(w[1])).max();
        assert!(steepest.is_some_and(|s| s <= 8), "ramp steepened: {row:?}");
    }

    #[test]
    fn premultiplied_color_never_exceeds_alpha() {
        let src = cell(8, 4, |x, _| if x < 4 { (255, 255) } else { (0, 0) });
        let big = upscale(&src, 8, 4);
        assert!(big.chunks(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]), "color above alpha");
    }

    #[test]
    fn the_dds_header_is_128_bytes() {
        assert_eq!(dds_header(256, 256).len(), 128);
    }
}
