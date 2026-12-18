//! Direct3D 9 proxy for Viva Pinata: supersampled rendering, forced anisotropic filtering,
//! cursor translation between the screen and the internal render resolution, and HD textures
//! swapped in as the game loads its own.
//!
//! Windows loads this `d3d9.dll` from the game folder ahead of the system one. It loads the
//! system `d3d9.dll`, exports `Direct3DCreate9` itself and forwards every other public export.

mod autotest;
mod config;
mod hook;
mod input;
mod log;
mod patch;
mod probe;
mod render;
mod reshade;
mod shadows;
mod text;
mod textures;
mod watch;
mod xnet;

use core::ffi::c_void;
use core::sync::atomic::{AtomicUsize, Ordering};
use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::core::{BOOL, PCSTR, PCWSTR};

/// Addresses of the system `d3d9.dll` exports this library forwards, indexed as `FORWARD_NAMES`.
static VPHD_FORWARD: [AtomicUsize; FORWARD_NAMES.len()] = [const { AtomicUsize::new(0) }; FORWARD_NAMES.len()];

/// The system `Direct3DCreate9`.
pub(crate) static REAL_CREATE9: AtomicUsize = AtomicUsize::new(0);

const FORWARD_NAMES: [&str; 14] = [
    "Direct3DCreate9Ex",
    "Direct3DShaderValidatorCreate9",
    "D3DPERF_BeginEvent",
    "D3DPERF_EndEvent",
    "D3DPERF_GetStatus",
    "D3DPERF_QueryRepeatFrame",
    "D3DPERF_SetMarker",
    "D3DPERF_SetOptions",
    "D3DPERF_SetRegion",
    "DebugSetLevel",
    "DebugSetMute",
    "PSGPError",
    "PSGPSampleTexture",
    "Direct3D9EnableMaximizedWindowedModeShim",
];

macro_rules! forward {
    ($($index:literal => $name:ident),* $(,)?) => {$(
        /// Jumps to the system `d3d9.dll` export of the same name, leaving the stack untouched.
        ///
        /// # Safety
        /// Callers pass the arguments the system export takes, in its calling convention.
        #[unsafe(naked)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name() {
            core::arch::naked_asm!("jmp dword ptr [{table} + {offset}]", table = sym VPHD_FORWARD, offset = const $index * 4);
        }
    )*};
}

forward! {
    0 => Direct3DCreate9Ex,
    1 => Direct3DShaderValidatorCreate9,
    2 => D3DPERF_BeginEvent,
    3 => D3DPERF_EndEvent,
    4 => D3DPERF_GetStatus,
    5 => D3DPERF_QueryRepeatFrame,
    6 => D3DPERF_SetMarker,
    7 => D3DPERF_SetOptions,
    8 => D3DPERF_SetRegion,
    9 => DebugSetLevel,
    10 => DebugSetMute,
    11 => PSGPError,
    12 => PSGPSampleTexture,
    13 => Direct3D9EnableMaximizedWindowedModeShim,
}

/// `Direct3DCreate9`, exported undecorated; jumps to the hooked implementation in `render`.
///
/// # Safety
/// Callers pass the SDK version as `Direct3DCreate9` takes it, by the stdcall convention.
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Direct3DCreate9() {
    core::arch::naked_asm!("jmp {0}", sym render::direct3d_create9);
}

/// Loads the system `d3d9.dll` and records the address of every export this library hands on;
/// `Direct3DCreate9` comes from `reshade` instead when the bundled ReShade is loaded, so it wraps
/// the devices the system library creates.
unsafe fn load_system_d3d9(reshade: Option<windows::Win32::Foundation::HMODULE>) -> bool {
    let mut dir = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(Some(&mut dir)) } as usize;
    if n == 0 || n >= dir.len() {
        log::line("system directory unavailable");
        return false;
    }
    let mut path: Vec<u16> = dir[..n].to_vec();
    path.extend("\\d3d9.dll".encode_utf16());
    path.push(0);
    let module = match unsafe { LoadLibraryW(PCWSTR(path.as_ptr())) } {
        Ok(m) => m,
        Err(e) => {
            log::line(&format!("loading the system d3d9.dll failed: {e}"));
            return false;
        }
    };
    let resolve = |name: &str| -> usize {
        let c = format!("{name}\0");
        unsafe { GetProcAddress(module, PCSTR(c.as_ptr())) }.map_or(0, |f| f as usize)
    };
    REAL_CREATE9.store(resolve("Direct3DCreate9"), Ordering::Release);
    for (slot, name) in VPHD_FORWARD.iter().zip(FORWARD_NAMES) {
        slot.store(resolve(name), Ordering::Release);
    }
    if let Some(reshade) = reshade {
        match unsafe { GetProcAddress(reshade, PCSTR(c"Direct3DCreate9".as_ptr().cast())) } {
            Some(f) => REAL_CREATE9.store(f as usize, Ordering::Release),
            None => log::line("the bundled ReShade has no Direct3DCreate9; devices come straight from the system d3d9.dll, without its effects"),
        }
    }
    REAL_CREATE9.load(Ordering::Acquire) != 0
}

// The C runtime's DLL startup calls `DllMain` by its stdcall name; a label made here goes to the
// linker without entering the export table, which then lists only the system DLL's names.
core::arch::global_asm!(".globl \"_DllMain@12\"", "\"_DllMain@12\":", "jmp {main}", main = sym dll_main);

/// Library entry point: on process attach reads the configuration, loads the system `d3d9.dll`,
/// applies the in-memory game changes, starts test mode when the environment asks for it and
/// installs the cursor and texture hooks in the game's import table.
extern "system" fn dll_main(module: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        config::load(module);
        log::line(&format!("VivaPinataHD renderer {} attached; config {:?}", env!("CARGO_PKG_VERSION"), config::get()));
        let effects = config::get();
        let reshade = match config::folder() {
            Some(game) => match reshade::load(game, effects.ambient_occlusion, effects.sharpen) {
                Ok(Some(m)) => {
                    log::line(&format!(
                        "the bundled ReShade is loaded from {} and draws {}",
                        reshade::folder(game).display(),
                        reshade::techniques(effects.ambient_occlusion, effects.sharpen).join(", ")
                    ));
                    if let Err(e) = reshade::register(m, windows::Win32::Foundation::HMODULE(module.0)) {
                        log::line(&format!("{e}; ReShade draws its effects at Present, over the interface"));
                    }
                    Some(m)
                }
                Ok(None) => None,
                Err(e) => {
                    log::line(&format!("ambient occlusion and sharpening are off: {e}"));
                    None
                }
            },
            None => {
                log::line("the game folder is unknown, so ambient occlusion and sharpening are off");
                None
            }
        };
        if !unsafe { load_system_d3d9(reshade) } {
            return BOOL(0);
        }
        patch::apply();
        patch::request_timer();
        xnet::install();
        autotest::install();
        let c = config::get();
        if c.translate_cursor {
            unsafe { input::install() };
        }
        if c.hd_textures || c.texture_dump || c.trace {
            unsafe { textures::install() };
        }
    }
    BOOL(1)
}
