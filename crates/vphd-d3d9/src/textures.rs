//! HD texture swap. The game makes its DDS textures through three d3dx9_33 imports, each given
//! a DDS file's bytes: D3DXCreateTextureFromFileInMemory (package textures at the highest
//! texture detail, and files from its archives), D3DXCreateTextureFromFileInMemoryEx (package
//! textures with top mip levels skipped below the highest detail) and
//! D3DXCreateCubeTextureFromFileInMemory. Each hook hashes the bytes with XXH3-64 and, when
//! `VivaPinataHD\textures\<hash>.dds` exists, hands D3DX that file instead. D3DX takes size
//! and mip count from the file, so an HD texture loads at its own size.
//!
//! Slices in Xbox 360 texture memory bypass D3DX: the game's texture-chunk loader creates them
//! itself, with the chunk's own mip count, and untiles each level into place. A detour on that
//! loader lets it finish, then for each such slice whose bytes hash to an HD file creates the
//! HD texture with D3DX, with as many levels as end at the game texture's smallest size, and
//! puts it in the loader's texture array in place of the game's, releasing the game's.
//!
//! In test mode every HD texture also holds the game's own texture it replaced, as private data
//! the runtime releases with it, so the script's `set hd_textures 0` can draw the game's
//! textures and `set hd_textures 1` the HD ones within one run (`shown`, called at bind time).

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use windows::core::HRESULT;

use crate::{config, log};

type Create = unsafe extern "system" fn(*mut c_void, *const c_void, u32, *mut *mut c_void) -> HRESULT;
type CreateEx = unsafe extern "system" fn(
    *mut c_void,
    *const c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    *mut c_void,
    *mut c_void,
    *mut *mut c_void,
) -> HRESULT;

const NAMES: [&str; 3] = ["D3DXCreateTextureFromFileInMemory", "D3DXCreateTextureFromFileInMemoryEx", "D3DXCreateCubeTextureFromFileInMemory"];
static ORIG: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// HD files by the hash of the game texture each replaces.
static INDEX: OnceLock<HashMap<u64, PathBuf>> = OnceLock::new();
/// Hashes already logged and dumped.
static SEEN: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();

/// Under this GUID a test-mode HD texture holds, as `D3DSPD_IUNKNOWN` private data, the game's
/// own texture it replaced.
const ORIGINAL: windows::core::GUID = windows::core::GUID::from_u128(0x5650_4844_0000_4f52_4947_494e_414c_5458);
/// The script's `set hd_textures 0`: bind each HD texture's original in its place.
static SHOW_ORIGINALS: AtomicBool = AtomicBool::new(false);
/// HD textures made in test mode that hold their original, and those that could not be given one.
static KEPT: AtomicUsize = AtomicUsize::new(0);
static NOT_KEPT: AtomicUsize = AtomicUsize::new(0);

/// Whether HD textures keep their originals: only while a test script plays, so normal play
/// holds no second copy of anything.
fn keeping_originals() -> bool {
    crate::autotest::active()
}

/// Draws each HD texture's original in its place (`on`) or the HD texture again. Returns how many
/// HD textures hold an original and how many could not be given one.
pub fn show_originals(on: bool) -> (usize, usize) {
    SHOW_ORIGINALS.store(on, Ordering::Release);
    (KEPT.load(Ordering::Acquire), NOT_KEPT.load(Ordering::Acquire))
}

/// The texture to bind in place of `texture`: its original while `show_originals` is on and it
/// holds one, else `texture` itself.
pub fn shown(texture: *mut c_void) -> *mut c_void {
    use windows::Win32::Graphics::Direct3D9::IDirect3DResource9;
    use windows::core::Interface;
    /// `D3DERR_NOTFOUND`: the texture holds no private data under the GUID.
    const D3DERR_NOTFOUND: HRESULT = HRESULT(0x8876_0866_u32 as i32);
    if texture.is_null() || !SHOW_ORIGINALS.load(Ordering::Acquire) {
        return texture;
    }
    let Some(resource) = (unsafe { IDirect3DResource9::from_raw_borrowed(&texture) }) else { return texture };
    let mut original: *mut c_void = core::ptr::null_mut();
    let mut size = size_of::<*mut c_void>() as u32;
    match unsafe { resource.GetPrivateData(&ORIGINAL, (&raw mut original).cast(), &mut size) } {
        Ok(()) if !original.is_null() => {
            // GetPrivateData added a reference; the HD texture's own keeps the original alive.
            unsafe { release(original) };
            original
        }
        Ok(()) => texture,
        Err(e) if e.code() == D3DERR_NOTFOUND => texture,
        Err(e) => {
            log::line(&format!("reading the original of texture {:#x} failed: {e}; the HD texture is bound", texture as usize));
            texture
        }
    }
}

/// Attaches `original` to the HD texture `hd`, taking over the caller's reference to it: the
/// runtime holds its own and releases it with `hd`. Counts the result, logging a failure.
unsafe fn attach_original(hd: *mut c_void, original: *mut c_void, hash: u64) {
    use windows::Win32::Graphics::Direct3D9::{D3DSPD_IUNKNOWN, IDirect3DResource9};
    use windows::core::Interface;
    let attached = match unsafe { IDirect3DResource9::from_raw_borrowed(&hd) } {
        Some(resource) => unsafe { resource.SetPrivateData(&ORIGINAL, original.cast_const(), size_of::<*mut c_void>() as u32, D3DSPD_IUNKNOWN as u32) }
            .map_err(|e| e.to_string()),
        None => Err("no HD texture".into()),
    };
    unsafe { release(original) };
    match attached {
        Ok(()) => {
            KEPT.fetch_add(1, Ordering::AcqRel);
        }
        Err(e) => {
            NOT_KEPT.fetch_add(1, Ordering::AcqRel);
            log::line(&format!("texture {hash:016x}: keeping the game's texture beside the HD one failed: {e}"));
        }
    }
}

/// Makes the game's own texture beside a test-mode HD one with `make` and attaches it to `hd`.
unsafe fn keep_original(hd: *mut c_void, make: impl FnOnce(*mut *mut c_void) -> HRESULT) {
    let hash = LOADING.with(core::cell::Cell::get);
    let mut original: *mut c_void = core::ptr::null_mut();
    let hr = make(&mut original);
    if hr.is_err() || original.is_null() {
        NOT_KEPT.fetch_add(1, Ordering::AcqRel);
        log::line(&format!("texture {hash:016x}: making the game's texture beside the HD one failed ({hr:?})"));
        return;
    }
    unsafe { attach_original(hd, original, hash) };
}

/// Releases one reference to a COM object (`IUnknown::Release`, its third vtable slot).
unsafe fn release(object: *mut c_void) {
    let slot = unsafe { crate::hook::vtable_slot(object, 2 * size_of::<usize>()) };
    let release: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { core::mem::transmute(slot.read()) };
    unsafe { release(object) };
}

fn mod_folder(name: &str) -> Option<PathBuf> {
    config::folder().map(|f| f.join("VivaPinataHD").join(name))
}

/// The HD texture folder's `<16 hex digits>.dds` files, read on first use.
fn index() -> &'static HashMap<u64, PathBuf> {
    INDEX.get_or_init(|| {
        let mut map = HashMap::new();
        let Some(dir) = mod_folder("textures") else {
            log::line("HD textures off: the library folder is unknown");
            return map;
        };
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                log::line(&format!("no HD textures: {} cannot be read ({e})", dir.display()));
                return map;
            }
        };
        for entry in entries {
            let path = match entry {
                Ok(entry) => entry.path(),
                Err(e) => {
                    log::line(&format!("listing {} failed: {e}", dir.display()));
                    continue;
                }
            };
            let is_dds = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("dds"));
            match path.file_stem().and_then(|s| s.to_str()).map(|s| (s.len(), u64::from_str_radix(s, 16))) {
                Some((16, Ok(hash))) if is_dds => {
                    map.insert(hash, path);
                }
                Some((_, Err(e))) => log::line(&format!("{} is not named <16 hex digits>.dds ({e}); ignored", path.display())),
                Some((_, Ok(_))) | None => log::line(&format!("{} is not named <16 hex digits>.dds; ignored", path.display())),
            }
        }
        log::line(&format!("{} HD textures in {}", map.len(), dir.display()));
        map
    })
}

/// Width, height and FourCC from a DDS file's header.
fn dds_summary(bytes: &[u8]) -> String {
    let field = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let fourcc = bytes.get(84..88).map(|b| String::from_utf8_lossy(b).into_owned());
    format!("DDS {:?}x{:?} {fourcc:?}", field(16), field(12))
}

/// Logs every texture load as `what` describes it, with whether its bytes loaded before and
/// whether an HD file replaces them; with `texture_dump` on, copies the bytes to `<hash>.<ext>`
/// in the dump folder the first time they load.
fn note_load(hash: u64, bytes: &[u8], what: &dyn Fn() -> String, ext: &str, hd: bool) {
    let fresh = match SEEN.get_or_init(Default::default).lock() {
        Ok(mut seen) => seen.insert(hash),
        Err(poisoned) => poisoned.into_inner().insert(hash),
    };
    log::line(&format!(
        "texture {hash:016x}: {} bytes, {}; {}; {}",
        bytes.len(),
        what(),
        if fresh { "first load" } else { "loaded again" },
        if hd { "HD file" } else { "no HD file" }
    ));
    if !fresh || !config::get().texture_dump {
        return;
    }
    let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("VivaPinataHD").join("dump")) else {
        log::line("no LOCALAPPDATA; textures are not copied");
        return;
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::line(&format!("creating {} failed: {e}", dir.display()));
        return;
    }
    let file = dir.join(format!("{hash:016x}.{ext}"));
    if let Err(e) = std::fs::write(&file, bytes) {
        log::line(&format!("writing {} failed: {e}", file.display()));
    }
}

/// The HD file to hand D3DX for the game texture whose DDS bytes are at `data`, when one
/// matches its hash.
unsafe fn replacement(data: *const c_void, size: u32) -> Option<Vec<u8>> {
    let c = config::get();
    LOADING.with(|l| l.set(0));
    if !(c.hd_textures || c.texture_dump || c.trace) || data.is_null() {
        return None;
    }
    let bytes = unsafe { core::slice::from_raw_parts(data as *const u8, size as usize) };
    let hash = xxhash_rust::xxh3::xxh3_64(bytes);
    LOADING.with(|l| l.set(hash));
    let path = if c.hd_textures { index().get(&hash) } else { None };
    if c.texture_dump || c.trace {
        note_load(hash, bytes, &|| dds_summary(bytes), "dds", path.is_some());
    }
    let path = path?;
    match std::fs::read(path) {
        Ok(hd) => Some(hd),
        Err(e) => {
            log::line(&format!("reading {} failed: {e}; the game's texture stays", path.display()));
            None
        }
    }
}

std::thread_local! {
    /// The hash of the texture this thread is creating, set by `replacement`.
    static LOADING: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
}

/// In trace mode, logs how long creating the texture `replacement` last saw on this thread
/// took, and from which bytes.
fn timed(name: &str, started: std::time::Instant, hd: bool) {
    if config::get().trace {
        log::line(&format!(
            "texture {:016x}: created by {name} in {:.2} ms from {}",
            LOADING.with(core::cell::Cell::get),
            started.elapsed().as_secs_f64() * 1000.0,
            if hd { "the HD file" } else { "the game's bytes" }
        ));
    }
}

fn refused(name: &str, hr: HRESULT) {
    log::line(&format!("{name} refused an HD texture ({hr:?}); the game's texture stays"));
}

unsafe extern "system" fn create_plain(device: *mut c_void, data: *const c_void, size: u32, out: *mut *mut c_void) -> HRESULT {
    let real: Create = unsafe { core::mem::transmute(ORIG[0].load(Ordering::Acquire)) };
    let started = std::time::Instant::now();
    if let Some(hd) = unsafe { replacement(data, size) } {
        let hr = unsafe { real(device, hd.as_ptr().cast(), hd.len() as u32, out) };
        if hr.is_ok() {
            timed(NAMES[0], started, true);
            if keeping_originals() && !out.is_null() {
                unsafe { keep_original(out.read(), |original| real(device, data, size, original)) };
            }
            return hr;
        }
        refused(NAMES[0], hr);
    }
    let hr = unsafe { real(device, data, size, out) };
    timed(NAMES[0], started, false);
    hr
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn create_ex(
    device: *mut c_void,
    data: *const c_void,
    size: u32,
    width: u32,
    height: u32,
    mips: u32,
    usage: u32,
    format: u32,
    pool: u32,
    filter: u32,
    mip_filter: u32,
    color_key: u32,
    info: *mut c_void,
    palette: *mut c_void,
    out: *mut *mut c_void,
) -> HRESULT {
    let real: CreateEx = unsafe { core::mem::transmute(ORIG[1].load(Ordering::Acquire)) };
    let started = std::time::Instant::now();
    if let Some(hd) = unsafe { replacement(data, size) } {
        let hr = unsafe {
            real(device, hd.as_ptr().cast(), hd.len() as u32, width, height, mips, usage, format, pool, filter, mip_filter, color_key, info, palette, out)
        };
        if hr.is_ok() {
            timed(NAMES[1], started, true);
            if keeping_originals() && !out.is_null() {
                let none = core::ptr::null_mut();
                let make = |original| unsafe {
                    real(device, data, size, width, height, mips, usage, format, pool, filter, mip_filter, color_key, none, none, original)
                };
                unsafe { keep_original(out.read(), make) };
            }
            return hr;
        }
        refused(NAMES[1], hr);
    }
    let hr = unsafe { real(device, data, size, width, height, mips, usage, format, pool, filter, mip_filter, color_key, info, palette, out) };
    timed(NAMES[1], started, false);
    hr
}

unsafe extern "system" fn create_cube(device: *mut c_void, data: *const c_void, size: u32, out: *mut *mut c_void) -> HRESULT {
    let real: Create = unsafe { core::mem::transmute(ORIG[2].load(Ordering::Acquire)) };
    let started = std::time::Instant::now();
    if let Some(hd) = unsafe { replacement(data, size) } {
        let hr = unsafe { real(device, hd.as_ptr().cast(), hd.len() as u32, out) };
        if hr.is_ok() {
            timed(NAMES[2], started, true);
            if keeping_originals() && !out.is_null() {
                unsafe { keep_original(out.read(), |original| real(device, data, size, original)) };
            }
            return hr;
        }
        refused(NAMES[2], hr);
    }
    let hr = unsafe { real(device, data, size, out) };
    timed(NAMES[2], started, false);
    hr
}

/// Viva Pinata.exe's texture-chunk loader (cdecl, one argument: the chunk's VDAT header).
/// After it returns the header holds the slices' data pointer at 0x14, the slice size at 0x18,
/// the slice count at 0x11, and at `header + [header + 4]` one texture pointer per slice.
const LOADER: usize = 0x87_d830;
/// `push ebp; mov ebp, esp; and esp, -8`, replaced by a jump to `loader_hook`.
const LOADER_PROLOGUE: [u8; 6] = [0x55, 0x8b, 0xec, 0x83, 0xe4, 0xf8];
/// `mov ecx, 0xa62614` inside the loader: the address of the ".dds" tag it compares against.
const LOADER_DDS_CHECK: (usize, [u8; 5]) = (0x87_d8ef, [0xb9, 0x14, 0x26, 0xa6, 0x00]);
/// Where the loader goes on after its prologue.
static LOADER_RESUME: usize = LOADER + LOADER_PROLOGUE.len();
/// Holds the game's `IDirect3DDevice9` pointer.
const DEVICE: usize = 0xf9_9e24;

/// The loader's prologue followed by a jump to the rest of the loader.
#[unsafe(naked)]
unsafe extern "C" fn loader_original() {
    core::arch::naked_asm!("push ebp", "mov ebp, esp", "and esp, -8", "jmp dword ptr [{resume}]", resume = sym LOADER_RESUME);
}

/// Runs the game's loader, then swaps in the HD texture of each Xbox-layout slice that has one.
unsafe extern "C" fn loader_hook(header: *mut u8) -> u32 {
    let original: unsafe extern "C" fn(*mut u8) -> u32 = unsafe { core::mem::transmute(loader_original as *const ()) };
    let started = std::time::Instant::now();
    let loaded = unsafe { original(header) };
    let game = started.elapsed();
    if loaded != 0 && !header.is_null() {
        unsafe { swap_xbox_slices(header) };
    }
    if config::get().trace {
        log::line(&format!(
            "texture chunk {:#x}: game load {:.2} ms, HD swaps {:.2} ms, result {loaded}",
            header as usize,
            game.as_secs_f64() * 1000.0,
            (started.elapsed() - game).as_secs_f64() * 1000.0
        ));
    }
    loaded
}

/// Replaces the texture of every slice of the loaded chunk at `header` whose bytes are Xbox
/// texture memory and hash to an HD file. DDS slices went through the D3DX hooks already.
unsafe fn swap_xbox_slices(header: *mut u8) {
    let c = config::get();
    let field = |at: usize| unsafe { (header.add(at) as *const u32).read_unaligned() } as usize;
    let (data, size, slices) = (field(0x14) as *const u8, field(0x18), usize::from(unsafe { *header.add(0x11) }));
    let textures = header.wrapping_add(field(4)) as *mut *mut c_void;
    if data.is_null() || size < 4 {
        return;
    }
    for k in 0..slices {
        let bytes = unsafe { core::slice::from_raw_parts(data.add(k * size), size) };
        if bytes.starts_with(b".dds") {
            continue;
        }
        let hash = xxhash_rust::xxh3::xxh3_64(bytes);
        LOADING.with(|l| l.set(hash));
        let path = if c.hd_textures { index().get(&hash) } else { None };
        if c.texture_dump || c.trace {
            let what = || {
                let half = |at: usize| u16::from_le_bytes(unsafe { [*header.add(at), *header.add(at + 1)] });
                format!("Xbox format {} {}x{} slice {k} of {slices}", field(0), half(8), half(10))
            };
            note_load(hash, bytes, &what, "x360", path.is_some());
        }
        let Some(path) = path else { continue };
        let hd = match std::fs::read(path) {
            Ok(hd) => hd,
            Err(e) => {
                log::line(&format!("reading {} failed: {e}; the game's texture stays", path.display()));
                continue;
            }
        };
        let create_ex = ORIG[1].load(Ordering::Acquire);
        if create_ex == 0 {
            log::line("D3DXCreateTextureFromFileInMemoryEx is not hooked; Xbox-layout textures stay the game's");
            return;
        }
        let create_ex: CreateEx = unsafe { core::mem::transmute(create_ex) };
        let slot = unsafe { textures.add(k) };
        let old = unsafe { slot.read() };
        let levels = match matching_levels(old, &hd) {
            Ok(n) => n,
            Err(e) => {
                log::line(&format!("texture {hash:016x}: {e}; created with the HD file's own levels"));
                D3DX_FROM_FILE
            }
        };
        let device = unsafe { *(DEVICE as *const *mut c_void) };
        let mut texture: *mut c_void = core::ptr::null_mut();
        let hr = unsafe {
            create_ex(
                device,
                hd.as_ptr().cast(),
                hd.len() as u32,
                D3DX_DEFAULT,
                D3DX_DEFAULT,
                levels,
                0,
                0,
                D3DPOOL_MANAGED,
                D3DX_DEFAULT,
                D3DX_DEFAULT,
                0,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                &mut texture,
            )
        };
        if hr.is_err() || texture.is_null() {
            refused(NAMES[1], hr);
            continue;
        }
        unsafe { slot.write(texture) };
        if old.is_null() {
            continue;
        }
        if keeping_originals() {
            unsafe { attach_original(texture, old, hash) };
        } else {
            unsafe { release(old) };
        }
    }
}

/// `D3DX_DEFAULT`: take the size from the file, and filter with D3DX's default (box).
const D3DX_DEFAULT: u32 = 0xFFFF_FFFF;
/// `D3DX_FROM_FILE`: take the mip count from the file.
const D3DX_FROM_FILE: u32 = 0xFFFF_FFFD;
const D3DPOOL_MANAGED: u32 = 1;

/// The mip levels an HD replacement needs to end at the same smallest size as the game's
/// texture `old`: its levels plus one for each doubling of the width. The game caps some
/// chains (grass shells stop at 64x64), and a deeper chain thins cut-outs at a distance.
fn matching_levels(old: *mut c_void, hd: &[u8]) -> Result<u32, String> {
    use windows::Win32::Graphics::Direct3D9::{D3DSURFACE_DESC, IDirect3DTexture9};
    use windows::core::Interface;
    let game = unsafe { IDirect3DTexture9::from_raw_borrowed(&old) }.ok_or("no game texture in the slot")?;
    let levels = unsafe { game.GetLevelCount() };
    let mut desc = D3DSURFACE_DESC::default();
    unsafe { game.GetLevelDesc(0, &mut desc) }.map_err(|e| format!("reading the game texture failed: {e}"))?;
    let width = hd.get(16..20).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or("the HD file is too short")?;
    if desc.Width == 0 || width < desc.Width || width % desc.Width != 0 || !(width / desc.Width).is_power_of_two() {
        return Err(format!("HD width {width} is not a power-of-two multiple of the game's {}", desc.Width));
    }
    Ok(levels + (width / desc.Width).ilog2())
}

/// Points the game's texture-chunk loader at `loader_hook`, when its code is the expected build.
unsafe fn detour_loader() -> String {
    let prologue: [u8; 6] = unsafe { (LOADER as *const [u8; 6]).read_unaligned() };
    let check: [u8; 5] = unsafe { (LOADER_DDS_CHECK.0 as *const [u8; 5]).read_unaligned() };
    if prologue != LOADER_PROLOGUE || check != LOADER_DDS_CHECK.1 {
        return format!("texture loader not hooked: its code reads {prologue:02x?} / {check:02x?}");
    }
    let rel = (loader_hook as *const () as usize).wrapping_sub(LOADER + 5) as u32;
    let mut jump = [0x90u8; 6];
    jump[0] = 0xe9;
    jump[1..5].copy_from_slice(&rel.to_le_bytes());
    match crate::patch::write(LOADER, &jump) {
        Ok(()) => "texture loader hooked".into(),
        Err(e) => format!("texture loader not hooked: {e}"),
    }
}

/// Routes the game's d3dx9_33 texture-from-memory imports through the swap, and its
/// texture-chunk loader through the Xbox-layout swap.
pub unsafe fn install() {
    let hooks = [create_plain as *const () as usize, create_ex as *const () as usize, create_cube as *const () as usize];
    let mut report = Vec::with_capacity(NAMES.len());
    for (i, (name, hook)) in NAMES.iter().zip(hooks).enumerate() {
        match unsafe { crate::hook::patch_import("d3dx9_33.dll", name, hook) } {
            Some(prev) => {
                ORIG[i].store(prev, Ordering::Release);
                report.push(format!("{name} hooked"));
            }
            None => report.push(format!("{name} not imported")),
        }
    }
    report.push(unsafe { detour_loader() });
    log::line(&format!("texture hooks: {}", report.join(", ")));
}
