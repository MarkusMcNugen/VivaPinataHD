//! The bundled ReShade: ReShade's 32-bit add-on build as `VivaPinataHD\reshade\d3d9.dll`, a name
//! that makes it a Direct3D 9 proxy. It loads only while an effect it draws is on. Its settings
//! (`ReShade.ini`), preset (`VivaPinataHD.ini`), shaders and log stay in that folder. Loaded before
//! the system `d3d9.dll`, it wraps every device the game creates, beneath this library's hooks.
//! This library registers as its add-on and has it draw the effects onto the supersampled 3D
//! picture at the game's first interface draw of each frame, so the interface stays untouched and
//! the reduction and screenshots include the effects; a frame without an interface draw gets them
//! at `Present`, as ReShade does on its own.

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D9::{D3DSBT_ALL, IDirect3DDevice9, IDirect3DSurface9, IDirect3DTexture9};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::Foundation::E_NOINTERFACE;
use windows::core::{HRESULT, Interface, PCSTR, PCWSTR};

/// What `GetRenderTarget` and `GetDepthStencilSurface` return when nothing is bound there.
const D3DERR_NOTFOUND: HRESULT = HRESULT(0x8876_0866_u32 as i32);

/// ReShade's settings for the bundled copy, written when the folder has none so a player's own
/// changes stay. Effects and textures come from the folder, the preset is `VivaPinataHD.ini`,
/// only enabled effects compile, and the tutorial and the overlay's clock and counters are off.
/// The game's depth runs from 0 near to 1 far, which `ReShade.fxh` reads only when told the depth
/// is not reversed.
/// ReShade's own depth detection (Generic Depth) is off because this library hands the effects
/// the game's depth buffer; should a player turn it on, it may take a depth buffer a whole
/// multiple of the picture's size, as it is when supersampling.
const SETTINGS: &str = "[GENERAL]\r\n\
EffectSearchPaths=.\\Shaders\\\r\n\
TextureSearchPaths=.\\Textures\\\r\n\
PresetPath=.\\VivaPinataHD.ini\r\n\
SkipLoadingDisabledEffects=1\r\n\
PreprocessorDefinitions=RESHADE_DEPTH_INPUT_IS_REVERSED=0\r\n\
\r\n\
[OVERLAY]\r\n\
TutorialProgress=4\r\n\
ShowClock=0\r\n\
ShowFPS=0\r\n\
ShowFrameTime=0\r\n\
\r\n\
[DEPTH]\r\n\
UseAspectRatioHeuristics=2\r\n\
\r\n\
[ADDON]\r\n\
DisabledAddons=Generic Depth\r\n";

/// The preset written when the folder has none: Glamarye Fast Effects with only its ambient
/// occlusion on (no anti-aliasing, sharpening, depth of field or menu detection), and AMD's
/// contrast-adaptive sharpening at its own defaults. Which of them run is set on every start.
const PRESET: &str = "Techniques=\r\n\
TechniqueSorting=\r\n\
\r\n\
[Glamayre_Fast_Effects.fx]\r\n\
fxaa_enabled=0\r\n\
sharp_enabled=0\r\n\
ao_enabled=1\r\n\
dof_enabled=0\r\n\
depth_detect=0\r\n\
sky_detect=0\r\n";

/// Each effect's technique, as ReShade names it in a preset: `<technique>@<file>`.
pub const AMBIENT_OCCLUSION: &str = "Glamarye_Fast_Effects_without_Fake_GI@Glamayre_Fast_Effects.fx";
pub const SHARPEN: &str = "ContrastAdaptiveSharpen@CAS.fx";

/// `VivaPinataHD\reshade` in the game folder.
pub fn folder(game: &Path) -> PathBuf {
    game.join("VivaPinataHD").join("reshade")
}

/// The techniques that run for the two settings, in drawing order: occlusion before sharpening.
pub fn techniques(ambient_occlusion: bool, sharpen: bool) -> Vec<&'static str> {
    let mut on = Vec::new();
    if ambient_occlusion {
        on.push(AMBIENT_OCCLUSION);
    }
    if sharpen {
        on.push(SHARPEN);
    }
    on
}

/// `preset` with its `Techniques` and `TechniqueSorting` lines, before the first section, set to
/// `on`; every other line is kept as it was.
pub fn with_techniques(preset: &str, on: &[&str]) -> String {
    let list = on.join(",");
    let mut out = Vec::new();
    let mut in_section = false;
    let (mut techniques, mut sorting) = (false, false);
    for line in preset.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') && !in_section {
            if !techniques {
                out.push(format!("Techniques={list}"));
            }
            if !sorting {
                out.push(format!("TechniqueSorting={list}"));
            }
            (techniques, sorting) = (true, true);
            in_section = true;
        }
        if !in_section && trimmed.starts_with("Techniques=") {
            out.push(format!("Techniques={list}"));
            techniques = true;
        } else if !in_section && trimmed.starts_with("TechniqueSorting=") {
            out.push(format!("TechniqueSorting={list}"));
            sorting = true;
        } else {
            out.push(line.to_string());
        }
    }
    if !techniques {
        out.insert(0, format!("Techniques={list}"));
    }
    if !sorting {
        out.insert(1, format!("TechniqueSorting={list}"));
    }
    out.join("\r\n") + "\r\n"
}

/// Loads the bundled ReShade when an effect it draws is on, after writing its settings if the
/// folder has none and setting which effects its preset runs. `None` when every effect is off.
pub fn load(game: &Path, ambient_occlusion: bool, sharpen: bool) -> Result<Option<HMODULE>, String> {
    let on = techniques(ambient_occlusion, sharpen);
    if on.is_empty() {
        return Ok(None);
    }
    let dir = folder(game);
    let dll = dir.join("d3d9.dll");
    if !dll.is_file() {
        return Err(format!("{} is missing", dll.display()));
    }
    let settings = dir.join("ReShade.ini");
    if !settings.is_file() {
        std::fs::write(&settings, SETTINGS).map_err(|e| format!("{} not written: {e}", settings.display()))?;
    }
    let preset_path = dir.join("VivaPinataHD.ini");
    let preset = match std::fs::read_to_string(&preset_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => PRESET.to_string(),
        Err(e) => return Err(format!("{} not read: {e}", preset_path.display())),
    };
    std::fs::write(&preset_path, with_techniques(&preset, &on)).map_err(|e| format!("{} not written: {e}", preset_path.display()))?;
    let wide: Vec<u16> = dll.as_os_str().encode_wide_nul();
    let module = unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }.map_err(|e| format!("{} not loaded: {e}", dll.display()))?;
    LOADED.store(true, Ordering::Release);
    Ok(Some(module))
}

/// Whether the bundled ReShade is loaded.
static LOADED: AtomicBool = AtomicBool::new(false);

/// Whether the bundled ReShade is loaded, so the device's draws are hooked for `before_draw_up`.
pub fn loaded() -> bool {
    LOADED.load(Ordering::Acquire)
}

/// The add-on API version this library asks for: 20, which ReShade 6.8 and 6.9 both accept, and
/// whose event numbers and `effect_runtime` layout the constants below follow.
const API_VERSION: u32 = 20;
/// `reshade::addon_event::init_effect_runtime` and `destroy_effect_runtime`; each callback takes
/// the `effect_runtime *`.
const INIT_EFFECT_RUNTIME: u32 = 9;
const DESTROY_EFFECT_RUNTIME: u32 = 10;
/// Virtual-table slots, counted from `api_object` (3), `device_object` (1) and `effect_runtime`'s
/// own: `get_command_queue` and `render_effects` of `effect_runtime`, and
/// `get_immediate_command_list` of `command_queue`. All are `thiscall`.
const GET_COMMAND_QUEUE: usize = 8;
const RENDER_EFFECTS: usize = 9;
const GET_IMMEDIATE_COMMAND_LIST: usize = 7;
/// The return address of the `DrawPrimitiveUP` the game's interface draws every quad with
/// (0x61C61F). Its first draw in a frame comes after the final composite of the 3D scene, bloom
/// and depth of field into the render target.
const INTERFACE_DRAW: usize = 0x61_C61F;

/// `effect_runtime::update_texture_bindings(const char *semantic, resource_view srv, resource_view
/// srv_srgb)`, `thiscall`.
const UPDATE_TEXTURE_BINDINGS: usize = 46;
/// In ReShade's Direct3D 9 backend a render-target view is the surface pointer, with this bit set
/// for the view that writes through the sRGB conversion. Effects that work in linear color (as
/// Glamarye does) draw their last pass through it; without it their output stays linear and the
/// picture comes out darker and more saturated.
const SRGB_VIEW: u64 = 1;

/// The effect runtime ReShade handed this library, 0 before it starts and after it ends.
static RUNTIME: AtomicUsize = AtomicUsize::new(0);
/// The depth texture last bound to the effects' `DEPTH` semantic; 0 when it needs binding. The
/// scene's depth buffers are readable INTZ textures (`render::create_depth_stencil` makes them
/// while ReShade is loaded), kept alive by the game's own references to their surfaces.
static DEPTH_BOUND: AtomicUsize = AtomicUsize::new(0);

/// The texture `surface` belongs to: a readable depth buffer this library made, or `None` for a
/// surface that is not part of a texture.
fn depth_texture_of(surface: &IDirect3DSurface9) -> Option<IDirect3DTexture9> {
    let mut raw = core::ptr::null_mut();
    match unsafe { surface.GetContainer(&IDirect3DTexture9::IID, &mut raw) } {
        Ok(()) if !raw.is_null() => Some(unsafe { IDirect3DTexture9::from_raw(raw) }),
        Ok(()) => None,
        Err(e) if e.code() == E_NOINTERFACE => None,
        Err(e) => {
            crate::log::line(&format!("asking the bound depth buffer for its texture failed: {e}"));
            None
        }
    }
}
/// Whether this frame's effects are drawn; cleared at each `Present`.
static DRAWN: AtomicBool = AtomicBool::new(false);
/// Set when effects cannot be drawn before the interface on this device (the state they change
/// could not be saved); ReShade then draws them at `Present` as it does on its own.
static BEFORE_INTERFACE_OFF: AtomicBool = AtomicBool::new(false);
/// Cleared by a test script's `set effects 0`: the effects are then not drawn before the
/// interface, so the frame this library shows and photographs has none (ReShade still draws them
/// at `Present`, after the photograph), for pictures of one moment with and without them.
static EFFECTS_BEFORE_INTERFACE: AtomicBool = AtomicBool::new(true);

/// Turns the drawing of effects before the interface on or off, for test pictures.
pub fn set_effects(on: bool) {
    EFFECTS_BEFORE_INTERFACE.store(on, Ordering::Release);
}

extern "C" fn on_init_effect_runtime(runtime: *mut c_void) {
    RUNTIME.store(runtime as usize, Ordering::Release);
    DEPTH_BOUND.store(0, Ordering::Release);
    crate::log::line(&format!("ReShade's effect runtime {runtime:p} started; its effects are drawn before the game's interface"));
}

extern "C" fn on_destroy_effect_runtime(runtime: *mut c_void) {
    if RUNTIME.compare_exchange(runtime as usize, 0, Ordering::AcqRel, Ordering::Acquire).is_err() {
        crate::log::line(&format!("ReShade ended effect runtime {runtime:p}, which this library was not using"));
    }
}

/// A NUL-terminated UTF-8 text this library exports for ReShade, which reads it by its export name.
#[repr(transparent)]
pub struct ExportedText(*const u8);

// SAFETY: the pointer names a string literal, which lives as long as the library and is never written.
unsafe impl Sync for ExportedText {}

/// The name ReShade lists this add-on under.
#[unsafe(no_mangle)]
pub static NAME: ExportedText = ExportedText(c"Viva Piñata HD".as_ptr().cast());

/// The description ReShade shows for this add-on.
#[unsafe(no_mangle)]
pub static DESCRIPTION: ExportedText =
    ExportedText(c"Draws the bundled ambient occlusion and sharpening before the game's menus, labels and buttons, so those stay as the game draws them.".as_ptr().cast());

/// Registers this library (`module`) as an add-on of the loaded ReShade (`reshade`), so it is
/// handed ReShade's effect runtime and can draw the effects before the game's interface.
pub fn register(reshade: HMODULE, module: HMODULE) -> Result<(), String> {
    let register_addon = unsafe { GetProcAddress(reshade, PCSTR(c"ReShadeRegisterAddon".as_ptr().cast())) }.ok_or("ReShade has no ReShadeRegisterAddon")?;
    let register_event = unsafe { GetProcAddress(reshade, PCSTR(c"ReShadeRegisterEvent".as_ptr().cast())) }.ok_or("ReShade has no ReShadeRegisterEvent")?;
    let register_addon: extern "C" fn(*mut c_void, u32) -> bool = unsafe { core::mem::transmute(register_addon) };
    let register_event: extern "C" fn(u32, *const c_void) = unsafe { core::mem::transmute(register_event) };
    if !register_addon(module.0, API_VERSION) {
        return Err(format!("ReShade refused this library as an add-on of API version {API_VERSION}; see ReShade.log"));
    }
    register_event(INIT_EFFECT_RUNTIME, on_init_effect_runtime as *const c_void);
    register_event(DESTROY_EFFECT_RUNTIME, on_destroy_effect_runtime as *const c_void);
    Ok(())
}

/// The render targets bound at 0 to 3 (`None` where none is) and the depth buffer (`None` when
/// none is), read so they can be put back after the effects.
fn bound_targets(dev: &IDirect3DDevice9) -> Result<(Vec<Option<IDirect3DSurface9>>, Option<IDirect3DSurface9>), String> {
    let mut targets = Vec::with_capacity(4);
    for i in 0..4 {
        match unsafe { dev.GetRenderTarget(i) } {
            Ok(s) => targets.push(Some(s)),
            Err(e) if e.code() == D3DERR_NOTFOUND => targets.push(None),
            Err(e) => return Err(format!("GetRenderTarget({i}) failed: {e}")),
        }
    }
    let depth = match unsafe { dev.GetDepthStencilSurface() } {
        Ok(s) => Some(s),
        Err(e) if e.code() == D3DERR_NOTFOUND => None,
        Err(e) => return Err(format!("GetDepthStencilSurface failed: {e}")),
    };
    Ok((targets, depth))
}

/// Called before each `DrawPrimitiveUP` with its return address: at the first interface draw of a
/// frame, draws ReShade's effects onto the current render target (the finished 3D picture), then
/// puts back the render targets, depth buffer and device state they changed, so the interface is
/// drawn over the effects and untouched by them.
pub fn before_draw_up(device: *mut c_void, caller: usize) {
    if caller != INTERFACE_DRAW || BEFORE_INTERFACE_OFF.load(Ordering::Acquire) || !EFFECTS_BEFORE_INTERFACE.load(Ordering::Acquire) {
        return;
    }
    let runtime = RUNTIME.load(Ordering::Acquire);
    if runtime == 0 || DRAWN.swap(true, Ordering::AcqRel) {
        return;
    }
    let Some(dev) = (unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }) else { return };
    let off = |why: String| {
        BEFORE_INTERFACE_OFF.store(true, Ordering::Release);
        DRAWN.store(false, Ordering::Release);
        crate::log::line(&format!("{why}, so ReShade draws its effects at Present, over the interface"));
    };
    let saved = match unsafe { dev.CreateStateBlock(D3DSBT_ALL) } {
        Ok(block) => block,
        Err(e) => return off(format!("CreateStateBlock failed ({e})")),
    };
    let (targets, depth) = match bound_targets(dev) {
        Ok(bound) => bound,
        Err(e) => return off(e),
    };
    let Some(Some(target)) = targets.first() else {
        return off("the interface's first draw has no render target 0".into());
    };
    if let Err(e) = unsafe { saved.Capture() } {
        return off(format!("capturing the device state failed ({e})"));
    }
    unsafe {
        let vtable = *(runtime as *const *const usize);
        let get_queue: extern "thiscall" fn(usize) -> usize = core::mem::transmute(*vtable.add(GET_COMMAND_QUEUE));
        let render: extern "thiscall" fn(usize, usize, u64, u64) = core::mem::transmute(*vtable.add(RENDER_EFFECTS));
        if let Some(texture) = depth.as_ref().and_then(depth_texture_of) {
            let raw = texture.as_raw() as usize;
            if DEPTH_BOUND.swap(raw, Ordering::AcqRel) != raw {
                let bind: extern "thiscall" fn(usize, *const u8, u64, u64) = core::mem::transmute(*vtable.add(UPDATE_TEXTURE_BINDINGS));
                bind(runtime, c"DEPTH".as_ptr().cast(), raw as u64, raw as u64);
                crate::log::line(&format!("the depth buffer bound when the interface starts, texture {raw:#x}, is the effects' depth"));
            }
        }
        let queue = get_queue(runtime);
        let queue_vtable = *(queue as *const *const usize);
        let get_list: extern "thiscall" fn(usize) -> usize = core::mem::transmute(*queue_vtable.add(GET_IMMEDIATE_COMMAND_LIST));
        let view = target.as_raw() as usize as u64;
        render(runtime, get_list(queue), view, view | SRGB_VIEW);
        for (i, t) in targets.iter().enumerate() {
            if let Err(e) = dev.SetRenderTarget(i as u32, t.as_ref()) {
                crate::log::line(&format!("putting back render target {i} after the effects failed: {e}"));
            }
        }
        if let Err(e) = dev.SetDepthStencilSurface(depth.as_ref()) {
            crate::log::line(&format!("putting back the depth buffer after the effects failed: {e}"));
        }
        if let Err(e) = saved.Apply() {
            crate::log::line(&format!("putting back the device state after the effects failed: {e}"));
        }
    }
}

/// Starts a new frame for `before_draw_up`; called at each `Present`.
pub fn frame_presented() {
    DRAWN.store(false, Ordering::Release);
}

trait WideNul {
    fn encode_wide_nul(&self) -> Vec<u16>;
}

impl WideNul for std::ffi::OsStr {
    fn encode_wide_nul(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain([0]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reshade_lists_the_add_on_by_the_mod_name_and_what_it_does() {
        let name = unsafe { core::ffi::CStr::from_ptr(NAME.0.cast()) };
        let description = unsafe { core::ffi::CStr::from_ptr(DESCRIPTION.0.cast()) };
        assert_eq!(name.to_str(), Ok("Viva Piñata HD"));
        assert!(description.to_bytes().starts_with(b"Draws the bundled ambient occlusion and sharpening"), "{description:?}");
    }

    #[test]
    fn the_preset_runs_the_effects_that_are_on_in_drawing_order() {
        assert!(techniques(false, false).is_empty());
        assert_eq!(techniques(true, true), [AMBIENT_OCCLUSION, SHARPEN]);
        let preset = with_techniques(PRESET, &techniques(true, true));
        assert!(preset.starts_with(&format!("Techniques={AMBIENT_OCCLUSION},{SHARPEN}\r\nTechniqueSorting={AMBIENT_OCCLUSION},{SHARPEN}\r\n")), "{preset}");
        assert!(preset.contains("[Glamayre_Fast_Effects.fx]\r\nfxaa_enabled=0\r\nsharp_enabled=0\r\nao_enabled=1\r\n"), "{preset}");
    }

    #[test]
    fn a_players_preset_keeps_everything_but_the_technique_lines() {
        let theirs = "Techniques=Old@Old.fx\r\nTechniqueSorting=Old@Old.fx\r\nKeyCAS@CAS.fx=0,0,0,0\r\n\r\n[CAS.fx]\r\nSharpening=0.6\r\nTechniques=not the top-level line\r\n";
        let preset = with_techniques(theirs, &techniques(false, true));
        assert_eq!(preset, format!("Techniques={SHARPEN}\r\nTechniqueSorting={SHARPEN}\r\nKeyCAS@CAS.fx=0,0,0,0\r\n\r\n[CAS.fx]\r\nSharpening=0.6\r\nTechniques=not the top-level line\r\n"));
        assert_eq!(with_techniques("[CAS.fx]\r\nSharpening=0.6\r\n", &[SHARPEN]), format!("Techniques={SHARPEN}\r\nTechniqueSorting={SHARPEN}\r\n[CAS.fx]\r\nSharpening=0.6\r\n"));
    }
}
