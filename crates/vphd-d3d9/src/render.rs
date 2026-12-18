//! Direct3D 9 hooks: supersampled rendering and forced anisotropic filtering.
//!
//! When the game asks for a fullscreen device larger than the output size, the real device is
//! created at the output size and the game draws into an internal render-target texture at the
//! size it asked for. `Present` reduces that texture onto the real back buffer with linear
//! `StretchRect`s that each shrink an axis at most twice, through render targets at twice the
//! output size, four times it and so on as far as the ratio needs: at exactly 2:1 one pass
//! averages each 2x2 block, at 4:1 two passes each 4x4 block, and at 3:1 all nine samples behind
//! a pixel count, weighted 3/8, 1/4 and 3/8 along each axis.

use core::cell::UnsafeCell;
use core::ffi::c_void;
use core::mem::{offset_of, transmute};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use windows::Win32::Foundation::{HANDLE, HWND, RECT, S_OK};
use windows::Win32::Graphics::Direct3D9::*;
use windows::Win32::Graphics::Gdi::RGNDATA;
use windows::core::{BOOL, Error, HRESULT, Interface};

const D3DERR_INVALIDCALL: HRESULT = HRESULT(0x8876_086C_u32 as i32);
const STAGES: usize = 16;
const MIN_POINT: u32 = 1;

type CreateDeviceFn =
    unsafe extern "system" fn(*mut c_void, u32, D3DDEVTYPE, HWND, u32, *mut D3DPRESENT_PARAMETERS, *mut *mut c_void) -> HRESULT;
type ModeCountFn = unsafe extern "system" fn(*mut c_void, u32, D3DFORMAT) -> u32;
type EnumModesFn = unsafe extern "system" fn(*mut c_void, u32, D3DFORMAT, u32, *mut D3DDISPLAYMODE) -> HRESULT;
type ResetFn = unsafe extern "system" fn(*mut c_void, *mut D3DPRESENT_PARAMETERS) -> HRESULT;
type TestCooperativeLevelFn = unsafe extern "system" fn(*mut c_void) -> HRESULT;

const D3DERR_DEVICELOST: HRESULT = HRESULT(0x8876_0868_u32 as i32);
const D3DERR_DEVICENOTRESET: HRESULT = HRESULT(0x8876_0869_u32 as i32);
type PresentFn = unsafe extern "system" fn(*mut c_void, *const RECT, *const RECT, HWND, *const RGNDATA) -> HRESULT;
type GetBackBufferFn = unsafe extern "system" fn(*mut c_void, u32, u32, D3DBACKBUFFER_TYPE, *mut *mut c_void) -> HRESULT;
type GetSwapChainFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
type GetDisplayModeFn = unsafe extern "system" fn(*mut c_void, u32, *mut D3DDISPLAYMODE) -> HRESULT;
type SetSamplerStateFn = unsafe extern "system" fn(*mut c_void, u32, D3DSAMPLERSTATETYPE, u32) -> HRESULT;
type SetTextureFn = unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> HRESULT;
type CreatePixelShaderFn = unsafe extern "system" fn(*mut c_void, *const u32, *mut *mut c_void) -> HRESULT;
type SetPixelShaderFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;
type ScPresentFn = unsafe extern "system" fn(*mut c_void, *const RECT, *const RECT, HWND, *const RGNDATA, u32) -> HRESULT;
type ScGetBackBufferFn = unsafe extern "system" fn(*mut c_void, u32, D3DBACKBUFFER_TYPE, *mut *mut c_void) -> HRESULT;
type ScGetDisplayModeFn = unsafe extern "system" fn(*mut c_void, *mut D3DDISPLAYMODE) -> HRESULT;
type ScGetPresentParametersFn = unsafe extern "system" fn(*mut c_void, *mut D3DPRESENT_PARAMETERS) -> HRESULT;
type CreateTextureFn =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32, D3DFORMAT, D3DPOOL, *mut *mut c_void, *mut HANDLE) -> HRESULT;
type CreateCubeTextureFn =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, D3DFORMAT, D3DPOOL, *mut *mut c_void, *mut HANDLE) -> HRESULT;
type CreateVolumeTextureFn =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32, u32, D3DFORMAT, D3DPOOL, *mut *mut c_void, *mut HANDLE) -> HRESULT;
type CreateSurfaceFn =
    unsafe extern "system" fn(*mut c_void, u32, u32, D3DFORMAT, D3DMULTISAMPLE_TYPE, u32, BOOL, *mut *mut c_void, *mut HANDLE) -> HRESULT;
type StretchRectFn =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const RECT, *mut c_void, *const RECT, D3DTEXTUREFILTERTYPE) -> HRESULT;
type SetRenderTargetFn = unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> HRESULT;
type SetViewportFn = unsafe extern "system" fn(*mut c_void, *const D3DVIEWPORT9) -> HRESULT;

/// Side of the game's two R32F shadow maps and their D24S8 depth buffer.
const SHADOW_SIZE: u32 = 1344;
/// Whether render target 0 is one of the enlarged shadow maps.
static SHADOW_BOUND: AtomicBool = AtomicBool::new(false);
/// Whether render target 0 has the full frame size: the game draws its 3D scene into a texture
/// of that size before post-processing, and the finished frame into the internal target.
static MAIN_BOUND: AtomicBool = AtomicBool::new(false);

/// Render target 0's surface and its width and height packed high and low; kept in trace mode.
static RT0: AtomicUsize = AtomicUsize::new(0);
static RT0_SIZE: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Whether the game is drawing at full frame size (scene or final frame); kept in trace mode.
pub(crate) fn main_target_bound() -> bool {
    MAIN_BOUND.load(Ordering::Acquire)
}

/// Render target 0's surface and size; kept in trace mode.
pub(crate) fn target() -> (usize, (u32, u32)) {
    let size = RT0_SIZE.load(Ordering::Acquire);
    (RT0.load(Ordering::Acquire), ((size >> 32) as u32, size as u32))
}

/// The width and height of `surface`, or `None` when it is null or unreadable.
fn surface_dims(surface: *mut c_void) -> Option<(u32, u32)> {
    let s = unsafe { IDirect3DSurface9::from_raw_borrowed(&surface) }?;
    let mut d = D3DSURFACE_DESC::default();
    match unsafe { s.GetDesc(&mut d) } {
        Ok(()) => Some((d.Width, d.Height)),
        Err(e) => {
            resource_trace(|| format!("GetDesc on a render target failed: {e}"));
            None
        }
    }
}

macro_rules! originals {
    ($($name:ident),* $(,)?) => { $(static $name: AtomicUsize = AtomicUsize::new(0);)* };
}
originals!(
    O_CREATE_DEVICE, O_MODE_COUNT, O_ENUM_MODES, O_RESET, O_PRESENT, O_GET_BACK_BUFFER, O_GET_SWAP_CHAIN,
    O_GET_DISPLAY_MODE, O_SET_SAMPLER_STATE, O_SET_TEXTURE, O_SC_PRESENT, O_SC_GET_BACK_BUFFER, O_SC_GET_DISPLAY_MODE,
    O_SC_GET_PRESENT_PARAMETERS, O_CREATE_TEXTURE, O_CREATE_RENDER_TARGET, O_CREATE_DEPTH_STENCIL, O_STRETCH_RECT,
    O_SET_RENDER_TARGET, O_SET_VIEWPORT, O_CREATE_CUBE_TEXTURE, O_CREATE_VOLUME_TEXTURE, O_TEST_COOPERATIVE_LEVEL,
    O_CREATE_PIXEL_SHADER, O_SET_PIXEL_SHADER, O_ADAPTER_DISPLAY_MODE, O_GET_VIEWPORT,
);
type AdapterDisplayModeFn = unsafe extern "system" fn(*mut c_void, u32, *mut D3DDISPLAYMODE) -> HRESULT;
type GetViewportFn = unsafe extern "system" fn(*mut c_void, *mut D3DVIEWPORT9) -> HRESULT;

/// Loads an original method address saved by `replace`.
macro_rules! original {
    ($slot:ident as $ty:ty) => {
        transmute::<usize, $ty>($slot.load(Ordering::Acquire))
    };
}

/// Most render targets a reduction passes through: enough for 32:1.
const MAX_STEPS: usize = 4;

/// Set by test mode's `set reduce_in_steps 0`: the frame goes to the back buffer in one pass.
static ONE_PASS: AtomicBool = AtomicBool::new(false);

/// Reduces the frame to the back buffer in one `StretchRect` while `on`, and through the
/// reduction steps otherwise; returns how many steps the current render targets have.
pub(crate) fn reduce_in_one_pass(on: bool) -> usize {
    ONE_PASS.store(on, Ordering::Release);
    state().steps.iter().flatten().count()
}

/// The sizes a reduction from `internal` to `output` passes through, largest first: `output`
/// doubled along each axis, no further than `internal`, for as long as `internal` is more than
/// twice the last size. No pass then shrinks an axis more than twice, so every sample of the
/// internal frame counts in the back buffer.
fn reduction_steps(internal: (u32, u32), output: (u32, u32)) -> Vec<(u32, u32)> {
    let mut sizes = Vec::new();
    let mut size = output;
    while size.0 > 0 && size.1 > 0 && (internal.0 > 2 * size.0 || internal.1 > 2 * size.1) {
        size = ((2 * size.0).min(internal.0), (2 * size.1).min(internal.1));
        sizes.push(size);
    }
    sizes.reverse();
    sizes
}

/// Render targets in `format` at each of `sizes`.
fn reduction_targets(dev: &IDirect3DDevice9, sizes: &[(u32, u32)], format: D3DFORMAT) -> Result<[Option<IDirect3DSurface9>; MAX_STEPS], String> {
    if sizes.len() > MAX_STEPS {
        return Err(format!("{} steps, more than {MAX_STEPS}", sizes.len()));
    }
    let mut targets: [Option<IDirect3DSurface9>; MAX_STEPS] = Default::default();
    for (slot, &(w, h)) in targets.iter_mut().zip(sizes) {
        unsafe { dev.CreateRenderTarget(w, h, format, D3DMULTISAMPLE_NONE, 0, false, slot, core::ptr::null_mut()) }
            .map_err(|e| format!("CreateRenderTarget {w}x{h}: {e}"))?;
    }
    Ok(targets)
}

/// Supersampling and filtering state for the game's device.
struct State {
    active: bool,
    internal: (u32, u32),
    output: (u32, u32),
    game_pp: D3DPRESENT_PARAMETERS,
    target: Option<IDirect3DTexture9>,
    target_surface: Option<IDirect3DSurface9>,
    depth: Option<IDirect3DSurface9>,
    backbuffer: Option<IDirect3DSurface9>,
    /// Render targets the reduction passes through, largest first (`reduction_steps`).
    steps: [Option<IDirect3DSurface9>; MAX_STEPS],
    filter: D3DTEXTUREFILTERTYPE,
    stretch_failures: u32,
    /// The device can magnify with linear filtering in `StretchRect`.
    stretch_mag_linear: bool,
    min_requested: [u32; STAGES],
    min_applied: [u32; STAGES],
    mipmapped: [bool; STAGES],
}

struct StateCell(UnsafeCell<State>);
// Direct3D 9 device methods without D3DCREATE_MULTITHREADED are called from one thread, the
// game's render thread; every access to this state happens inside those calls.
unsafe impl Sync for StateCell {}
static STATE: StateCell = StateCell(UnsafeCell::new(unsafe { core::mem::zeroed() }));

#[allow(clippy::mut_from_ref)]
fn state() -> &'static mut State {
    unsafe { &mut *STATE.0.get() }
}

/// Logs a one-time event in trace mode.
fn trace(text: impl FnOnce() -> String) {
    if crate::config::get().trace {
        crate::log::line(&text());
    }
}

/// A vtable slot `replace` wrote: its address, its method index, the hook it was given, where
/// the hook keeps the method it forwards to, and the value from another module last left in it
/// (logged once).
struct Slot {
    address: usize,
    index: usize,
    hook: usize,
    save: &'static AtomicUsize,
    left: usize,
}

/// The base address of the module holding `address`.
fn module_base(address: usize) -> windows::core::Result<usize> {
    use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW};
    let mut module = windows::Win32::Foundation::HMODULE::default();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    unsafe { GetModuleHandleExW(flags, windows::core::PCWSTR(address as *const u16), &mut module) }?;
    Ok(module.0 as usize)
}

/// Whether the value `now`, found in the vtable slot at `slot` in place of this library's hook,
/// may be replaced by the hook again: it may when the module holding the vtable wrote it (the
/// system `d3d9.dll` rewrites some of its own slots during `Reset`), and not when it points into
/// another module, whose hook was installed over this library's and calls it; taking the slot
/// back would make each hook call the other forever. A module that cannot be found counts as
/// another module, and is logged.
fn may_take_back(slot: usize, now: usize) -> bool {
    match (module_base(slot), module_base(now)) {
        (Ok(owner), Ok(writer)) => owner == writer,
        (Err(e), _) => {
            crate::log::line(&format!("no module holds the vtable slot at {slot:#x} ({e}); what it holds is left in place"));
            false
        }
        (_, Err(e)) => {
            crate::log::line(&format!("no module holds {now:#x}, found in the vtable slot at {slot:#x} ({e}); it is left in place"));
            false
        }
    }
}

static SLOTS: std::sync::Mutex<Vec<Slot>> = std::sync::Mutex::new(Vec::new());

fn slots() -> std::sync::MutexGuard<'static, Vec<Slot>> {
    match SLOTS.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Replaces the vtable slot at `offset` in `object` with `hook`, saving the method it held. A
/// slot hooked before that now holds another module's hook (installed over this library's, so it
/// calls it) is left as it is and logged once (`may_take_back`).
pub(crate) unsafe fn replace(object: *mut c_void, offset: usize, hook: usize, save: &'static AtomicUsize) {
    let slot = unsafe { crate::hook::vtable_slot(object, offset) };
    let address = slot as usize;
    let mut known = slots();
    let recorded = known.iter().position(|s| s.address == address);
    let now = unsafe { slot.read() };
    if let Some(i) = recorded
        && now != hook
        && !may_take_back(address, now)
    {
        if known[i].left != now {
            known[i].left = now;
            crate::log::line(&format!(
                "vtable slot {} at {address:#x} holds {now:#x} in {}, a hook installed over this library's that calls it; left in place",
                known[i].index,
                module_of(now)
            ));
        }
        return;
    }
    if let Some(prev) = unsafe { crate::hook::swap_slot(slot, hook) } {
        save.store(prev, Ordering::Release);
        if recorded.is_none() {
            known.push(Slot { address, index: offset / size_of::<usize>(), hook, save, left: 0 });
        }
    }
}

/// The file name of the module holding `address`.
fn module_of(address: usize) -> String {
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
    };
    let mut module = windows::Win32::Foundation::HMODULE::default();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    match unsafe { GetModuleHandleExW(flags, windows::core::PCWSTR(address as *const u16), &mut module) } {
        Ok(()) => {
            let mut name = [0u16; 260];
            let n = unsafe { GetModuleFileNameW(Some(module), &mut name) } as usize;
            String::from_utf16_lossy(&name[..n])
        }
        Err(e) => format!("no module ({e})"),
    }
}

/// Puts this library's hook back into every hooked vtable slot that the module holding the
/// vtable rewrote (the system `d3d9.dll` rewrites `SetTexture` and `SetSamplerState` during
/// `Reset`), making what the slot held the method the hook forwards to, and logs each one with the
/// module it points into. A slot holding another module's hook is left in place, logged once.
fn restore_hooks(when: &str) {
    for slot in slots().iter_mut() {
        let now = unsafe { (slot.address as *const usize).read() };
        if now == slot.hook || now == slot.left {
            continue;
        }
        if !may_take_back(slot.address, now) {
            slot.left = now;
            crate::log::line(&format!(
                "{when}: vtable slot {} at {:#x} holds {now:#x} in {}, a hook installed over this library's that calls it; left in place",
                slot.index,
                slot.address,
                module_of(now)
            ));
            continue;
        }
        match unsafe { crate::hook::swap_slot(slot.address as *mut usize, slot.hook) } {
            Some(held) => {
                slot.save.store(held, Ordering::Release);
                crate::log::line(&format!(
                    "{when}: vtable slot {} at {:#x} had been rewritten to {held:#x} in {}; the hook is back and forwards there",
                    slot.index,
                    slot.address,
                    module_of(held)
                ));
            }
            None => crate::log::line(&format!("{when}: vtable slot {} at {:#x} holds {now:#x} and could not be hooked again", slot.index, slot.address)),
        }
    }
}

/// The surface the player sees this frame: the real back buffer, which holds the reduced image
/// once `resolve` has run.
pub(crate) fn shown_surface(device: *mut c_void) -> windows::core::Result<IDirect3DSurface9> {
    let st = state();
    if st.active
        && let Some(back) = st.backbuffer.as_ref()
    {
        return Ok(back.clone());
    }
    let Some(dev) = (unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }) else {
        return Err(Error::from_hresult(windows::Win32::Foundation::E_POINTER));
    };
    unsafe { dev.GetBackBuffer(0, 0, D3DBACKBUFFER_TYPE_MONO) }
}

fn hresult(hr: HRESULT) -> windows::core::Result<()> {
    if hr.is_err() { Err(Error::from_hresult(hr)) } else { Ok(()) }
}

fn describe(pp: &D3DPRESENT_PARAMETERS) -> String {
    format!(
        "{}x{} fmt {} count {} msaa {} swap {} windowed {} autodepth {} fmt {} flags {:#x} refresh {} interval {:#x}",
        pp.BackBufferWidth,
        pp.BackBufferHeight,
        pp.BackBufferFormat.0,
        pp.BackBufferCount,
        pp.MultiSampleType.0,
        pp.SwapEffect.0,
        pp.Windowed.as_bool(),
        pp.EnableAutoDepthStencil.as_bool(),
        pp.AutoDepthStencilFormat.0,
        pp.Flags,
        pp.FullScreen_RefreshRateInHz,
        pp.PresentationInterval
    )
}

/// The game's `Direct3DCreate9`: creates the system object and hooks its device creation and
/// mode enumeration.
pub unsafe extern "system" fn direct3d_create9(sdk_version: u32) -> *mut c_void {
    let real: unsafe extern "system" fn(u32) -> *mut c_void = unsafe { transmute(crate::REAL_CREATE9.load(Ordering::Acquire)) };
    let d3d = unsafe { real(sdk_version) };
    crate::log::line(&format!("Direct3DCreate9({sdk_version}) -> {d3d:p}"));
    if !d3d.is_null() {
        unsafe {
            replace(d3d, offset_of!(IDirect3D9_Vtbl, CreateDevice), create_device as *const () as usize, &O_CREATE_DEVICE);
            replace(d3d, offset_of!(IDirect3D9_Vtbl, GetAdapterModeCount), get_adapter_mode_count as *const () as usize, &O_MODE_COUNT);
            replace(d3d, offset_of!(IDirect3D9_Vtbl, EnumAdapterModes), enum_adapter_modes as *const () as usize, &O_ENUM_MODES);
            replace(d3d, offset_of!(IDirect3D9_Vtbl, GetAdapterDisplayMode), get_adapter_display_mode as *const () as usize, &O_ADAPTER_DISPLAY_MODE);
        }
    }
    d3d
}

/// The system object's desktop mode, as Direct3D gives it. In trace mode every call is logged
/// with the mode and the game-code values on the stack.
unsafe extern "system" fn get_adapter_display_mode(this: *mut c_void, adapter: u32, mode: *mut D3DDISPLAYMODE) -> HRESULT {
    let hr = unsafe { original!(O_ADAPTER_DISPLAY_MODE as AdapterDisplayModeFn)(this, adapter, mode) };
    if crate::config::get().trace {
        let size = match unsafe { mode.as_ref() } {
            Some(m) => format!("{}x{}", m.Width, m.Height),
            None => "no mode".to_string(),
        };
        crate::log::line(&format!("GetAdapterDisplayMode({adapter}) -> {:#010x} {size}; game stack {:x?}", hr.0, crate::probe::game_stack()));
    }
    hr
}

/// The device's viewport, as Direct3D gives it; in trace mode every call goes to the frame
/// recorder with the viewport, the render target's size and the game-code values on the stack.
unsafe extern "system" fn trace_get_viewport(this: *mut c_void, viewport: *mut D3DVIEWPORT9) -> HRESULT {
    let hr = unsafe { original!(O_GET_VIEWPORT as GetViewportFn)(this, viewport) };
    let what = match unsafe { viewport.as_ref() } {
        Some(v) => format!("{}x{} at ({}, {})", v.Width, v.Height, v.X, v.Y),
        None => "no viewport".to_string(),
    };
    let (_, (tw, th)) = target();
    crate::probe::record_call(format!("GetViewport -> {:#010x} {what}, render target {tw}x{th}; game stack {:x?}", hr.0, crate::probe::game_stack()));
    hr
}

/// The desktop mode of `adapter`, or the configured output size with the desktop's refresh.
fn output_mode(d3d: *mut c_void, adapter: u32) -> Option<D3DDISPLAYMODE> {
    let obj = unsafe { IDirect3D9::from_raw_borrowed(&d3d) }?;
    let mut mode = D3DDISPLAYMODE::default();
    if let Err(e) = unsafe { obj.GetAdapterDisplayMode(adapter, &mut mode) } {
        crate::log::line(&format!("GetAdapterDisplayMode({adapter}) failed: {e}"));
        return None;
    }
    if let Some((w, h)) = crate::config::get().output {
        mode.Width = w;
        mode.Height = h;
    }
    Some(mode)
}

/// Every real mode of `adapter` in `format`, read through the unhooked enumeration.
fn real_modes(d3d: *mut c_void, adapter: u32, format: D3DFORMAT) -> Vec<D3DDISPLAYMODE> {
    let count = unsafe { original!(O_MODE_COUNT as ModeCountFn) };
    let enumerate = unsafe { original!(O_ENUM_MODES as EnumModesFn) };
    let n = unsafe { count(d3d, adapter, format) };
    let mut modes = Vec::with_capacity(n as usize);
    for i in 0..n {
        let mut m = D3DDISPLAYMODE::default();
        match hresult(unsafe { enumerate(d3d, adapter, format, i, &mut m) }) {
            Ok(()) => modes.push(m),
            Err(e) => crate::log::line(&format!("EnumAdapterModes({adapter}, {}, {i}) failed: {e}", format.0)),
        }
    }
    modes
}

/// Supersampled modes offered in addition to the real ones: twice the output size in each
/// direction, at every refresh rate the output size has, when the driver lacks that size.
fn extra_modes(d3d: *mut c_void, adapter: u32, format: D3DFORMAT) -> Vec<D3DDISPLAYMODE> {
    let Some(out) = output_mode(d3d, adapter) else { return Vec::new() };
    let real = real_modes(d3d, adapter, format);
    let (w, h) = (out.Width * 2, out.Height * 2);
    if real.iter().any(|m| m.Width == w && m.Height == h) {
        return Vec::new();
    }
    real.iter()
        .filter(|m| m.Width == out.Width && m.Height == out.Height)
        .map(|m| D3DDISPLAYMODE { Width: w, Height: h, RefreshRate: m.RefreshRate, Format: m.Format })
        .collect()
}

unsafe extern "system" fn get_adapter_mode_count(this: *mut c_void, adapter: u32, format: D3DFORMAT) -> u32 {
    let n = unsafe { original!(O_MODE_COUNT as ModeCountFn)(this, adapter, format) };
    n + extra_modes(this, adapter, format).len() as u32
}

unsafe extern "system" fn enum_adapter_modes(this: *mut c_void, adapter: u32, format: D3DFORMAT, index: u32, mode: *mut D3DDISPLAYMODE) -> HRESULT {
    let n = unsafe { original!(O_MODE_COUNT as ModeCountFn)(this, adapter, format) };
    if index < n {
        return unsafe { original!(O_ENUM_MODES as EnumModesFn)(this, adapter, format, index, mode) };
    }
    match (extra_modes(this, adapter, format).get((index - n) as usize), unsafe { mode.as_mut() }) {
        (Some(m), Some(out)) => {
            *out = *m;
            S_OK
        }
        _ => D3DERR_INVALIDCALL,
    }
}

/// Real presentation parameters for a fullscreen request larger than the output size, or `None`
/// when the request is shown as it is.
fn supersample_plan(d3d: *mut c_void, adapter: u32, game: &D3DPRESENT_PARAMETERS) -> Option<D3DPRESENT_PARAMETERS> {
    if game.Windowed.as_bool() {
        return None;
    }
    let out = output_mode(d3d, adapter)?;
    if game.BackBufferWidth <= out.Width && game.BackBufferHeight <= out.Height {
        return None;
    }
    let refresh = if real_modes(d3d, adapter, out.Format)
        .iter()
        .any(|m| m.Width == out.Width && m.Height == out.Height && m.RefreshRate == game.FullScreen_RefreshRateInHz)
    {
        game.FullScreen_RefreshRateInHz
    } else {
        out.RefreshRate
    };
    let mut real = *game;
    real.BackBufferWidth = out.Width;
    real.BackBufferHeight = out.Height;
    real.FullScreen_RefreshRateInHz = refresh;
    real.EnableAutoDepthStencil = BOOL(0);
    real.MultiSampleType = D3DMULTISAMPLE_NONE;
    real.MultiSampleQuality = 0;
    Some(real)
}

/// Creates the internal render target (and depth buffer when the game asked for one), binds
/// them, and keeps a reference to the real back buffer.
fn create_targets(device: *mut c_void) -> windows::core::Result<()> {
    let st = state();
    let Some(dev) = (unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }) else {
        return Err(Error::from_hresult(D3DERR_INVALIDCALL));
    };
    let (w, h) = st.internal;
    let format = st.game_pp.BackBufferFormat;
    let mut texture = None;
    unsafe { dev.CreateTexture(w, h, 1, D3DUSAGE_RENDERTARGET as u32, format, D3DPOOL_DEFAULT, &mut texture, core::ptr::null_mut()) }?;
    let texture = texture.ok_or_else(|| Error::from_hresult(D3DERR_INVALIDCALL))?;
    let surface = unsafe { texture.GetSurfaceLevel(0) }?;
    let depth = if st.game_pp.EnableAutoDepthStencil.as_bool() {
        let discard = st.game_pp.Flags & 2 != 0;
        let mut ds = None;
        unsafe {
            dev.CreateDepthStencilSurface(w, h, st.game_pp.AutoDepthStencilFormat, D3DMULTISAMPLE_NONE, 0, discard, &mut ds, core::ptr::null_mut())
        }?;
        ds
    } else {
        None
    };
    let mut raw: *mut c_void = core::ptr::null_mut();
    hresult(unsafe { original!(O_GET_BACK_BUFFER as GetBackBufferFn)(device, 0, 0, D3DBACKBUFFER_TYPE_MONO, &mut raw) })?;
    let backbuffer = unsafe { IDirect3DSurface9::from_raw(raw) };
    unsafe { dev.SetRenderTarget(0, &surface) }?;
    if let Some(ds) = &depth {
        unsafe { dev.SetDepthStencilSurface(ds) }?;
    }
    let mut caps = D3DCAPS9::default();
    unsafe { dev.GetDeviceCaps(&mut caps) }?;
    st.filter = if caps.StretchRectFilterCaps & 0x200 != 0 { D3DTEXF_LINEAR } else { D3DTEXF_POINT };
    let sizes = reduction_steps((w, h), st.output);
    let (steps, through) = match reduction_targets(dev, &sizes, format) {
        Ok(steps) => (steps, sizes),
        Err(e) => {
            crate::log::line(&format!("reduction targets {sizes:?} not made ({e}); the frame is reduced in one pass"));
            (Default::default(), Vec::new())
        }
    };
    st.target = Some(texture);
    st.target_surface = Some(surface);
    st.depth = depth;
    st.backbuffer = Some(backbuffer);
    st.steps = steps;
    st.stretch_failures = 0;
    st.active = true;
    crate::log::line(&format!(
        "supersampling on: internal {}x{} -> output {}x{}, filter {}, through {through:?}",
        w, h, st.output.0, st.output.1, st.filter.0
    ));
    Ok(())
}

fn release_targets() {
    let st = state();
    st.active = false;
    st.target_surface = None;
    st.target = None;
    st.depth = None;
    st.backbuffer = None;
    st.steps = Default::default();
    crate::input::deactivate();
}

fn reset_filter_tracking() {
    let st = state();
    st.min_requested = [MIN_POINT; STAGES];
    st.min_applied = [MIN_POINT; STAGES];
    st.mipmapped = [false; STAGES];
}

/// Applies a supersampling plan after a successful device creation or reset.
fn begin_supersampling(device: *mut c_void, game: D3DPRESENT_PARAMETERS, real: &D3DPRESENT_PARAMETERS, window: HWND) {
    let st = state();
    st.game_pp = game;
    st.internal = (game.BackBufferWidth, game.BackBufferHeight);
    st.output = (real.BackBufferWidth, real.BackBufferHeight);
    match create_targets(device) {
        Ok(()) => {
            if crate::config::get().translate_cursor {
                let sx = st.internal.0 as f32 / st.output.0 as f32;
                let sy = st.internal.1 as f32 / st.output.1 as f32;
                crate::input::activate(window, sx, sy);
            }
        }
        Err(e) => {
            crate::log::line(&format!("internal render target creation failed: {e}; rendering at output size"));
            release_targets();
        }
    }
}

unsafe fn hook_device(device: *mut c_void) {
    unsafe {
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, Reset), reset as *const () as usize, &O_RESET);
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, Present), present as *const () as usize, &O_PRESENT);
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, GetBackBuffer), get_back_buffer as *const () as usize, &O_GET_BACK_BUFFER);
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, GetSwapChain), get_swap_chain as *const () as usize, &O_GET_SWAP_CHAIN);
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, GetDisplayMode), get_display_mode as *const () as usize, &O_GET_DISPLAY_MODE);
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, SetSamplerState), set_sampler_state as *const () as usize, &O_SET_SAMPLER_STATE);
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, SetTexture), set_texture as *const () as usize, &O_SET_TEXTURE);
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, StretchRect), stretch_rect as *const () as usize, &O_STRETCH_RECT);
        let c = crate::config::get();
        if c.soft_shadows {
            replace(device, offset_of!(IDirect3DDevice9_Vtbl, CreatePixelShader), create_pixel_shader as *const () as usize, &O_CREATE_PIXEL_SHADER);
            if crate::autotest::active() {
                replace(device, offset_of!(IDirect3DDevice9_Vtbl, SetPixelShader), set_pixel_shader as *const () as usize, &O_SET_PIXEL_SHADER);
            }
        }
        if c.trace {
            replace(
                device,
                offset_of!(IDirect3DDevice9_Vtbl, CreateRenderTarget),
                trace_create_render_target as *const () as usize,
                &O_CREATE_RENDER_TARGET,
            );
            replace(device, offset_of!(IDirect3DDevice9_Vtbl, GetViewport), trace_get_viewport as *const () as usize, &O_GET_VIEWPORT);
        }
        if c.trace || crate::autotest::active() || crate::reshade::loaded() {
            crate::probe::hook_device(device);
        }
        if crate::autotest::active() {
            replace(
                device,
                offset_of!(IDirect3DDevice9_Vtbl, TestCooperativeLevel),
                test_cooperative_level as *const () as usize,
                &O_TEST_COOPERATIVE_LEVEL,
            );
        }
        if c.trace || c.sharp_text {
            replace(device, offset_of!(IDirect3DDevice9_Vtbl, CreateCubeTexture), create_cube_texture as *const () as usize, &O_CREATE_CUBE_TEXTURE);
            replace(
                device,
                offset_of!(IDirect3DDevice9_Vtbl, CreateVolumeTexture),
                create_volume_texture as *const () as usize,
                &O_CREATE_VOLUME_TEXTURE,
            );
        }
        if c.trace || c.shadow_scale > 1 || c.sharp_text || crate::reshade::loaded() {
            replace(device, offset_of!(IDirect3DDevice9_Vtbl, CreateTexture), create_texture as *const () as usize, &O_CREATE_TEXTURE);
            replace(
                device,
                offset_of!(IDirect3DDevice9_Vtbl, CreateDepthStencilSurface),
                create_depth_stencil as *const () as usize,
                &O_CREATE_DEPTH_STENCIL,
            );
            replace(device, offset_of!(IDirect3DDevice9_Vtbl, SetRenderTarget), set_render_target as *const () as usize, &O_SET_RENDER_TARGET);
            replace(device, offset_of!(IDirect3DDevice9_Vtbl, SetViewport), set_viewport as *const () as usize, &O_SET_VIEWPORT);
        }
    }
}

/// Logs a resource event in trace mode.
fn resource_trace(text: impl FnOnce() -> String) {
    if crate::config::get().trace {
        crate::log::line(&text());
    }
}

/// "WIDTHxHEIGHT fmt F usage U pool P" for a surface, or why it could not be read.
fn surface_text(surface: *mut c_void) -> String {
    let Some(s) = (unsafe { IDirect3DSurface9::from_raw_borrowed(&surface) }) else { return "null".into() };
    let mut d = D3DSURFACE_DESC::default();
    match unsafe { s.GetDesc(&mut d) } {
        Ok(()) => format!("{}x{} fmt {} usage {:#x} pool {} msaa {}", d.Width, d.Height, d.Format.0, d.Usage, d.Pool.0, d.MultiSampleType.0),
        Err(e) => format!("GetDesc failed: {e}"),
    }
}

/// Creates textures; the game's R32F shadow maps at `shadow_scale` times their size.
unsafe extern "system" fn create_texture(
    this: *mut c_void,
    w: u32,
    h: u32,
    levels: u32,
    usage: u32,
    format: D3DFORMAT,
    pool: D3DPOOL,
    out: *mut *mut c_void,
    shared: *mut HANDLE,
) -> HRESULT {
    let create = unsafe { original!(O_CREATE_TEXTURE as CreateTextureFn) };
    let scale = crate::config::get().shadow_scale;
    if scale > 1 && (w, h) == (SHADOW_SIZE, SHADOW_SIZE) && format == D3DFMT_R32F && usage & D3DUSAGE_RENDERTARGET as u32 != 0 {
        let hr = unsafe { create(this, w * scale, h * scale, levels, usage, format, pool, out, shared) };
        if hr.is_ok() {
            crate::log::line(&format!("shadow map {w}x{h} created at {}x{}", w * scale, h * scale));
            created(out, w * scale, h * scale, levels, usage, format, pool);
            return hr;
        }
        crate::log::line(&format!("shadow map at {}x{} failed ({hr:?}); keeping {w}x{h}", w * scale, h * scale));
    }
    let hr = unsafe { create(this, w, h, levels, usage, format, pool, out, shared) };
    if hr.is_ok() {
        created(out, w, h, levels, usage, format, pool);
    } else {
        resource_trace(|| format!("CreateTexture {w}x{h} levels {levels} usage {usage:#x} fmt {} pool {} failed: {:#010x}", format.0, pool.0, hr.0));
    }
    hr
}

/// Creates cube textures, reporting each to the sharp-text pages and, in trace mode, the recorder.
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn create_cube_texture(
    this: *mut c_void,
    edge: u32,
    levels: u32,
    usage: u32,
    format: D3DFORMAT,
    pool: D3DPOOL,
    out: *mut *mut c_void,
    shared: *mut HANDLE,
) -> HRESULT {
    let hr = unsafe { original!(O_CREATE_CUBE_TEXTURE as CreateCubeTextureFn)(this, edge, levels, usage, format, pool, out, shared) };
    if hr.is_ok() && !out.is_null() {
        let texture = unsafe { *out };
        crate::text::forget(texture);
        if crate::config::get().trace {
            crate::probe::texture_created("cube", texture, edge, edge, 6, levels, usage, format, pool);
        }
    } else {
        resource_trace(|| format!("CreateCubeTexture {edge} levels {levels} usage {usage:#x} fmt {} pool {} failed: {:#010x}", format.0, pool.0, hr.0));
    }
    hr
}

/// Creates volume textures, reporting each to the sharp-text pages and, in trace mode, the
/// recorder.
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn create_volume_texture(
    this: *mut c_void,
    w: u32,
    h: u32,
    depth: u32,
    levels: u32,
    usage: u32,
    format: D3DFORMAT,
    pool: D3DPOOL,
    out: *mut *mut c_void,
    shared: *mut HANDLE,
) -> HRESULT {
    let hr = unsafe { original!(O_CREATE_VOLUME_TEXTURE as CreateVolumeTextureFn)(this, w, h, depth, levels, usage, format, pool, out, shared) };
    if hr.is_ok() && !out.is_null() {
        let texture = unsafe { *out };
        crate::text::forget(texture);
        if crate::config::get().trace {
            crate::probe::texture_created("volume", texture, w, h, depth, levels, usage, format, pool);
        }
    } else {
        resource_trace(|| format!("CreateVolumeTexture {w}x{h}x{depth} levels {levels} usage {usage:#x} fmt {} pool {} failed: {:#010x}", format.0, pool.0, hr.0));
    }
    hr
}

/// Reports a 2D texture the device created to the sharp-text pages and, in trace mode, to the
/// recorder.
fn created(out: *mut *mut c_void, w: u32, h: u32, levels: u32, usage: u32, format: D3DFORMAT, pool: D3DPOOL) {
    if out.is_null() {
        return;
    }
    let texture = unsafe { *out };
    crate::text::texture_created(texture, w, h, levels, format, pool);
    if crate::config::get().trace {
        crate::probe::texture_created("2d", texture, w, h, 1, levels, usage, format, pool);
    }
}

unsafe extern "system" fn trace_create_render_target(
    this: *mut c_void,
    w: u32,
    h: u32,
    format: D3DFORMAT,
    msaa: D3DMULTISAMPLE_TYPE,
    quality: u32,
    lockable: BOOL,
    out: *mut *mut c_void,
    shared: *mut HANDLE,
) -> HRESULT {
    let hr = unsafe { original!(O_CREATE_RENDER_TARGET as CreateSurfaceFn)(this, w, h, format, msaa, quality, lockable, out, shared) };
    resource_trace(|| format!("CreateRenderTarget {w}x{h} fmt {} msaa {} lockable {} -> {:#010x}", format.0, msaa.0, lockable.as_bool(), hr.0));
    hr
}

/// Creates depth buffers; the shadow maps' D24S8 one at `shadow_scale` times its size.
unsafe extern "system" fn create_depth_stencil(
    this: *mut c_void,
    w: u32,
    h: u32,
    format: D3DFORMAT,
    msaa: D3DMULTISAMPLE_TYPE,
    quality: u32,
    discard: BOOL,
    out: *mut *mut c_void,
    shared: *mut HANDLE,
) -> HRESULT {
    let create = unsafe { original!(O_CREATE_DEPTH_STENCIL as CreateSurfaceFn) };
    let scale = crate::config::get().shadow_scale;
    if scale > 1 && (w, h) == (SHADOW_SIZE, SHADOW_SIZE) && format == D3DFMT_D24S8 {
        let hr = unsafe { create(this, w * scale, h * scale, format, msaa, quality, discard, out, shared) };
        if hr.is_ok() {
            crate::log::line(&format!("shadow depth buffer {w}x{h} created at {}x{}", w * scale, h * scale));
            return hr;
        }
        crate::log::line(&format!("shadow depth buffer at {}x{} failed ({hr:?}); keeping {w}x{h}", w * scale, h * scale));
    }
    if crate::reshade::loaded() && msaa == D3DMULTISAMPLE_NONE && (format == D3DFMT_D24S8 || format == D3DFMT_D24X8) && (w, h) == scene_size() && !out.is_null() {
        match readable_depth(this, w, h) {
            Ok(surface) => {
                unsafe { out.write(surface) };
                crate::log::line(&format!("the scene's {w}x{h} depth buffer is a readable INTZ texture, the bundled ReShade's depth"));
                return S_OK;
            }
            Err(e) => crate::log::line(&format!("a readable {w}x{h} depth buffer could not be made ({e}); ReShade's effects get no depth")),
        }
    }
    let hr = unsafe { create(this, w, h, format, msaa, quality, discard, out, shared) };
    if crate::config::get().trace {
        resource_trace(|| format!("CreateDepthStencilSurface {w}x{h} fmt {} msaa {} discard {} -> {:#010x}", format.0, msaa.0, discard.as_bool(), hr.0));
    }
    hr
}

/// The size the game draws its scene at: the supersampled size while supersampling, otherwise
/// its back buffer's.
fn scene_size() -> (u32, u32) {
    let st = state();
    if st.active { st.internal } else { (st.game_pp.BackBufferWidth, st.game_pp.BackBufferHeight) }
}

/// INTZ, the depth format drivers let shaders read.
const D3DFMT_INTZ: D3DFORMAT = D3DFORMAT(0x5A54_4E49);

/// A `w` x `h` depth buffer made as an INTZ texture, which the bundled ReShade can read as the
/// effects' depth; returns its surface with the reference the caller takes over, which keeps the
/// texture alive.
fn readable_depth(device: *mut c_void, w: u32, h: u32) -> Result<*mut c_void, String> {
    let create = unsafe { original!(O_CREATE_TEXTURE as CreateTextureFn) };
    let mut raw = core::ptr::null_mut();
    let hr = unsafe { create(device, w, h, 1, D3DUSAGE_DEPTHSTENCIL as u32, D3DFMT_INTZ, D3DPOOL_DEFAULT, &mut raw, core::ptr::null_mut()) };
    if hr.is_err() || raw.is_null() {
        return Err(format!("CreateTexture INTZ returned {:#010x}", hr.0));
    }
    let texture = unsafe { IDirect3DTexture9::from_raw(raw) };
    let surface = unsafe { texture.GetSurfaceLevel(0) }.map_err(|e| format!("GetSurfaceLevel: {e}"))?;
    Ok(surface.into_raw())
}

/// Whether `surface` is one of the enlarged shadow maps.
fn is_shadow_map(surface: *mut c_void, scale: u32) -> bool {
    let Some(s) = (unsafe { IDirect3DSurface9::from_raw_borrowed(&surface) }) else { return false };
    let mut d = D3DSURFACE_DESC::default();
    match unsafe { s.GetDesc(&mut d) } {
        Ok(()) => (d.Width, d.Height) == (SHADOW_SIZE * scale, SHADOW_SIZE * scale) && d.Format == D3DFMT_R32F,
        Err(e) => {
            resource_trace(|| format!("GetDesc on a render target failed: {e}"));
            false
        }
    }
}

/// Sets viewports, scaled to the enlarged shadow map while one is render target 0.
unsafe extern "system" fn set_viewport(this: *mut c_void, viewport: *const D3DVIEWPORT9) -> HRESULT {
    let set = unsafe { original!(O_SET_VIEWPORT as SetViewportFn) };
    let scale = crate::config::get().shadow_scale;
    if SHADOW_BOUND.load(Ordering::Acquire)
        && let Some(v) = unsafe { viewport.as_ref() }
        && v.X + v.Width <= SHADOW_SIZE
        && v.Y + v.Height <= SHADOW_SIZE
    {
        let scaled = D3DVIEWPORT9 { X: v.X * scale, Y: v.Y * scale, Width: v.Width * scale, Height: v.Height * scale, MinZ: v.MinZ, MaxZ: v.MaxZ };
        return unsafe { set(this, &scaled) };
    }
    unsafe { set(this, viewport) }
}

/// The size `rect` covers on `surface`, or the whole surface when `rect` is null.
fn region_size(surface: *mut c_void, rect: *const RECT) -> Option<(i64, i64)> {
    if let Some(r) = unsafe { rect.as_ref() } {
        return Some((i64::from(r.right - r.left), i64::from(r.bottom - r.top)));
    }
    let s = unsafe { IDirect3DSurface9::from_raw_borrowed(&surface) }?;
    let mut d = D3DSURFACE_DESC::default();
    match unsafe { s.GetDesc(&mut d) } {
        Ok(()) => Some((i64::from(d.Width), i64::from(d.Height))),
        Err(e) => {
            crate::log::line(&format!("GetDesc on a StretchRect surface failed: {e}"));
            None
        }
    }
}

/// The game's `StretchRect`: a point-filtered enlargement becomes linear when
/// `smooth_post_upscale` is on and the device can magnify linearly.
unsafe extern "system" fn stretch_rect(
    this: *mut c_void,
    src: *mut c_void,
    src_rect: *const RECT,
    dst: *mut c_void,
    dst_rect: *const RECT,
    filter: D3DTEXTUREFILTERTYPE,
) -> HRESULT {
    let mut used = filter;
    if filter == D3DTEXF_POINT
        && crate::config::get().smooth_post_upscale
        && state().stretch_mag_linear
        && let (Some(s), Some(d)) = (region_size(src, src_rect), region_size(dst, dst_rect))
        && (d.0 > s.0 || d.1 > s.1)
    {
        used = D3DTEXF_LINEAR;
    }
    let hr = unsafe { original!(O_STRETCH_RECT as StretchRectFn)(this, src, src_rect, dst, dst_rect, used) };
    if crate::config::get().trace {
        crate::probe::record_call(format!(
            "StretchRect {:#x} [{}] {:?} -> {:#x} [{}] {:?} filter {} used {} -> {:#010x}",
            src as usize,
            surface_text(src),
            unsafe { src_rect.as_ref() }.map(|r| (r.left, r.top, r.right, r.bottom)),
            dst as usize,
            surface_text(dst),
            unsafe { dst_rect.as_ref() }.map(|r| (r.left, r.top, r.right, r.bottom)),
            filter.0,
            used.0,
            hr.0
        ));
    }
    hr
}

/// Records what the device's `StretchRect` can filter.
fn cache_caps(device: *mut c_void) {
    let Some(dev) = (unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }) else { return };
    let mut caps = D3DCAPS9::default();
    match unsafe { dev.GetDeviceCaps(&mut caps) } {
        Ok(()) => {
            state().stretch_mag_linear = caps.StretchRectFilterCaps & 0x0200_0000 != 0;
            crate::log::line(&format!(
                "StretchRect filter caps {:#x}: linear magnification {}",
                caps.StretchRectFilterCaps,
                state().stretch_mag_linear
            ));
        }
        Err(e) => crate::log::line(&format!("GetDeviceCaps failed: {e}; post-processing enlargements left as the game sets them")),
    }
}

/// Sets render targets, noting whether target 0 is now an enlarged shadow map.
unsafe extern "system" fn set_render_target(this: *mut c_void, index: u32, surface: *mut c_void) -> HRESULT {
    let hr = unsafe { original!(O_SET_RENDER_TARGET as SetRenderTargetFn)(this, index, surface) };
    if index == 0 && hr.is_ok() && crate::config::get().trace {
        let st = state();
        let frame = if st.active { st.internal } else { (st.game_pp.BackBufferWidth, st.game_pp.BackBufferHeight) };
        let size = surface_dims(surface);
        MAIN_BOUND.store(size == Some(frame), Ordering::Release);
        RT0.store(surface as usize, Ordering::Release);
        let packed = match size {
            Some((w, h)) => (u64::from(w) << 32) | u64::from(h),
            None => 0,
        };
        RT0_SIZE.store(packed, Ordering::Release);
    }
    let scale = crate::config::get().shadow_scale;
    if index == 0 && hr.is_ok() && scale > 1 {
        SHADOW_BOUND.store(is_shadow_map(surface, scale), Ordering::Release);
    }
    if crate::config::get().trace {
        crate::probe::record_call(format!("SetRenderTarget {index} {:#x} [{}] -> {:#010x}", surface as usize, surface_text(surface), hr.0));
    }
    hr
}

unsafe extern "system" fn create_device(
    this: *mut c_void,
    adapter: u32,
    device_type: D3DDEVTYPE,
    focus: HWND,
    flags: u32,
    pp: *mut D3DPRESENT_PARAMETERS,
    out: *mut *mut c_void,
) -> HRESULT {
    let create = unsafe { original!(O_CREATE_DEVICE as CreateDeviceFn) };
    let Some(game) = (unsafe { pp.as_ref() }).copied() else {
        return unsafe { create(this, adapter, device_type, focus, flags, pp, out) };
    };
    crate::log::line(&format!("CreateDevice adapter {adapter} type {} flags {flags:#x}: {}", device_type.0, describe(&game)));
    let plan = supersample_plan(this, adapter, &game);
    let mut real = plan.unwrap_or(game);
    let hr = unsafe { create(this, adapter, device_type, focus, flags, &mut real, out) };
    crate::log::line(&format!("CreateDevice -> {:#010x} real {}", hr.0, describe(&real)));
    if hr.is_err() || out.is_null() || unsafe { (*out).is_null() } {
        return hr;
    }
    let device = unsafe { *out };
    unsafe { hook_device(device) };
    cache_caps(device);
    reset_filter_tracking();
    let window = if game.hDeviceWindow.0.is_null() { focus } else { game.hDeviceWindow };
    crate::input::note_window(window);
    if plan.is_some() {
        let mut back = game;
        back.BackBufferCount = real.BackBufferCount;
        unsafe { *pp = back };
        begin_supersampling(device, game, &real, window);
    }
    hr
}

/// The adapter, focus window and `IDirect3D9` the device was created with.
fn creation_of(device: *mut c_void) -> windows::core::Result<(D3DDEVICE_CREATION_PARAMETERS, IDirect3D9)> {
    let Some(dev) = (unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }) else {
        return Err(Error::from_hresult(D3DERR_INVALIDCALL));
    };
    let mut params = D3DDEVICE_CREATION_PARAMETERS::default();
    unsafe { dev.GetCreationParameters(&mut params) }?;
    Ok((params, unsafe { dev.GetDirect3D() }?))
}

/// Reports a scripted device loss until the game resets; otherwise returns what the device returns.
unsafe extern "system" fn test_cooperative_level(this: *mut c_void) -> HRESULT {
    if crate::autotest::device_lost() {
        return D3DERR_DEVICENOTRESET;
    }
    unsafe { original!(O_TEST_COOPERATIVE_LEVEL as TestCooperativeLevelFn)(this) }
}

unsafe extern "system" fn reset(this: *mut c_void, pp: *mut D3DPRESENT_PARAMETERS) -> HRESULT {
    let reset_fn = unsafe { original!(O_RESET as ResetFn) };
    crate::autotest::device_reset();
    release_targets();
    crate::text::release_companions();
    let Some(game) = (unsafe { pp.as_ref() }).copied() else { return unsafe { reset_fn(this, pp) } };
    crate::log::line(&format!("Reset: {}", describe(&game)));
    let (plan, focus) = match creation_of(this) {
        Ok((params, d3d)) => (supersample_plan(d3d.as_raw(), params.AdapterOrdinal, &game), params.hFocusWindow),
        Err(e) => {
            crate::log::line(&format!("reading the device's creation parameters failed: {e}; reset at the requested size"));
            (None, HWND::default())
        }
    };
    let mut real = plan.unwrap_or(game);
    let hr = unsafe { reset_fn(this, &mut real) };
    crate::log::line(&format!("Reset -> {:#010x} real {}", hr.0, describe(&real)));
    restore_hooks("after Reset");
    reset_filter_tracking();
    if hr.is_ok() && plan.is_some() {
        let mut back = game;
        back.BackBufferCount = real.BackBufferCount;
        unsafe { *pp = back };
        let window = if game.hDeviceWindow.0.is_null() { focus } else { game.hDeviceWindow };
        begin_supersampling(this, game, &real, window);
    }
    hr
}

/// Reduces the internal render target onto the real back buffer, through the reduction steps
/// unless test mode asked for one pass.
fn resolve(device: *mut c_void) {
    let st = state();
    let (Some(src), Some(dst), Some(dev)) =
        (st.target_surface.as_ref(), st.backbuffer.as_ref(), unsafe { IDirect3DDevice9::from_raw_borrowed(&device) })
    else {
        return;
    };
    let steps = if ONE_PASS.load(Ordering::Acquire) { &st.steps[..0] } else { &st.steps[..] };
    let mut from = src;
    let mut failed = None;
    for to in steps.iter().flatten().chain([dst]) {
        if let Err(e) = unsafe { dev.StretchRect(from, core::ptr::null(), to, core::ptr::null(), st.filter) } {
            let size = match surface_dims(to.as_raw()) {
                Some((w, h)) => format!("{w}x{h}"),
                None => "unreadable".into(),
            };
            failed = Some((size, e));
            break;
        }
        from = to;
    }
    if let Some((size, e)) = failed {
        st.stretch_failures += 1;
        if st.stretch_failures <= 8 {
            crate::log::line(&format!("StretchRect to the {size} target failed ({e}); failure {}", st.stretch_failures));
        }
    }
}

unsafe extern "system" fn present(this: *mut c_void, src: *const RECT, dst: *const RECT, window: HWND, dirty: *const RGNDATA) -> HRESULT {
    let present_fn = unsafe { original!(O_PRESENT as PresentFn) };
    if crate::config::get().trace {
        crate::probe::frame_end();
    }
    restore_hooks("Present");
    crate::reshade::frame_presented();
    if !state().active {
        crate::autotest::frame(this);
        if crate::autotest::device_lost() {
            return D3DERR_DEVICELOST;
        }
        return crate::autotest::timed_present(|| unsafe { present_fn(this, src, dst, window, dirty) });
    }
    resolve(this);
    crate::autotest::frame(this);
    if crate::autotest::device_lost() {
        return D3DERR_DEVICELOST;
    }
    crate::autotest::timed_present(|| unsafe { present_fn(this, core::ptr::null(), core::ptr::null(), window, core::ptr::null()) })
}

unsafe extern "system" fn get_back_buffer(this: *mut c_void, chain: u32, index: u32, kind: D3DBACKBUFFER_TYPE, out: *mut *mut c_void) -> HRESULT {
    let st = state();
    if let (true, 0, 0, Some(surface), false) = (st.active, chain, index, st.target_surface.as_ref(), out.is_null()) {
        unsafe { *out = surface.clone().into_raw() };
        return S_OK;
    }
    unsafe { original!(O_GET_BACK_BUFFER as GetBackBufferFn)(this, chain, index, kind, out) }
}

unsafe extern "system" fn get_swap_chain(this: *mut c_void, index: u32, out: *mut *mut c_void) -> HRESULT {
    let hr = unsafe { original!(O_GET_SWAP_CHAIN as GetSwapChainFn)(this, index, out) };
    if hr.is_ok() && !out.is_null() && unsafe { !(*out).is_null() } {
        let chain = unsafe { *out };
        unsafe {
            replace(chain, offset_of!(IDirect3DSwapChain9_Vtbl, Present), sc_present as *const () as usize, &O_SC_PRESENT);
            replace(chain, offset_of!(IDirect3DSwapChain9_Vtbl, GetBackBuffer), sc_get_back_buffer as *const () as usize, &O_SC_GET_BACK_BUFFER);
            replace(chain, offset_of!(IDirect3DSwapChain9_Vtbl, GetDisplayMode), sc_get_display_mode as *const () as usize, &O_SC_GET_DISPLAY_MODE);
            replace(
                chain,
                offset_of!(IDirect3DSwapChain9_Vtbl, GetPresentParameters),
                sc_get_present_parameters as *const () as usize,
                &O_SC_GET_PRESENT_PARAMETERS,
            );
        }
        trace(|| format!("GetSwapChain({index}) hooked"));
    }
    hr
}

fn report_internal_size(mode: *mut D3DDISPLAYMODE) {
    let st = state();
    if let (true, Some(m)) = (st.active, unsafe { mode.as_mut() }) {
        m.Width = st.internal.0;
        m.Height = st.internal.1;
    }
}

unsafe extern "system" fn get_display_mode(this: *mut c_void, chain: u32, mode: *mut D3DDISPLAYMODE) -> HRESULT {
    let hr = unsafe { original!(O_GET_DISPLAY_MODE as GetDisplayModeFn)(this, chain, mode) };
    if hr.is_ok() {
        report_internal_size(mode);
    }
    hr
}

unsafe extern "system" fn sc_present(this: *mut c_void, src: *const RECT, dst: *const RECT, window: HWND, dirty: *const RGNDATA, flags: u32) -> HRESULT {
    let present_fn = unsafe { original!(O_SC_PRESENT as ScPresentFn) };
    if crate::config::get().trace {
        crate::probe::frame_end();
    }
    restore_hooks("Present");
    let active = state().active;
    if (active || crate::autotest::active())
        && let Some(chain) = unsafe { IDirect3DSwapChain9::from_raw_borrowed(&this) }
    {
        match unsafe { chain.GetDevice() } {
            Ok(dev) => {
                if active {
                    resolve(dev.as_raw());
                }
                crate::autotest::frame(dev.as_raw());
            }
            Err(e) => crate::log::line(&format!("IDirect3DSwapChain9::GetDevice failed: {e}")),
        }
    }
    if crate::autotest::device_lost() {
        return D3DERR_DEVICELOST;
    }
    if !active {
        return crate::autotest::timed_present(|| unsafe { present_fn(this, src, dst, window, dirty, flags) });
    }
    crate::autotest::timed_present(|| unsafe { present_fn(this, core::ptr::null(), core::ptr::null(), window, core::ptr::null(), flags) })
}

unsafe extern "system" fn sc_get_back_buffer(this: *mut c_void, index: u32, kind: D3DBACKBUFFER_TYPE, out: *mut *mut c_void) -> HRESULT {
    let st = state();
    if let (true, 0, Some(surface), false) = (st.active, index, st.target_surface.as_ref(), out.is_null()) {
        unsafe { *out = surface.clone().into_raw() };
        return S_OK;
    }
    unsafe { original!(O_SC_GET_BACK_BUFFER as ScGetBackBufferFn)(this, index, kind, out) }
}

unsafe extern "system" fn sc_get_display_mode(this: *mut c_void, mode: *mut D3DDISPLAYMODE) -> HRESULT {
    let hr = unsafe { original!(O_SC_GET_DISPLAY_MODE as ScGetDisplayModeFn)(this, mode) };
    if hr.is_ok() {
        report_internal_size(mode);
    }
    hr
}

unsafe extern "system" fn sc_get_present_parameters(this: *mut c_void, pp: *mut D3DPRESENT_PARAMETERS) -> HRESULT {
    let hr = unsafe { original!(O_SC_GET_PRESENT_PARAMETERS as ScGetPresentParametersFn)(this, pp) };
    let st = state();
    if let (true, true, Some(out)) = (hr.is_ok(), st.active, unsafe { pp.as_mut() }) {
        *out = st.game_pp;
    }
    hr
}

/// Sets stage `stage`'s minification filter to what the game asked for, upgraded to anisotropic
/// when the bound texture has mipmaps and the game asked for linear.
fn sync_min_filter(device: *mut c_void, stage: usize) -> HRESULT {
    let st = state();
    let aniso = crate::config::get().anisotropy;
    let requested = st.min_requested[stage];
    let wanted = if aniso > 1 && requested == D3DTEXF_LINEAR.0 as u32 && st.mipmapped[stage] { D3DTEXF_ANISOTROPIC.0 as u32 } else { requested };
    if wanted == st.min_applied[stage] {
        return S_OK;
    }
    let set = unsafe { original!(O_SET_SAMPLER_STATE as SetSamplerStateFn) };
    let hr = unsafe { set(device, stage as u32, D3DSAMP_MINFILTER, wanted) };
    if hr.is_err() {
        return hr;
    }
    st.min_applied[stage] = wanted;
    if wanted == D3DTEXF_ANISOTROPIC.0 as u32 {
        return unsafe { set(device, stage as u32, D3DSAMP_MAXANISOTROPY, aniso) };
    }
    hr
}

unsafe extern "system" fn set_sampler_state(this: *mut c_void, sampler: u32, kind: D3DSAMPLERSTATETYPE, value: u32) -> HRESULT {
    let set = unsafe { original!(O_SET_SAMPLER_STATE as SetSamplerStateFn) };
    if crate::config::get().trace {
        crate::probe::record_sampler(sampler, kind.0, value);
    }
    if kind == D3DSAMP_MIPFILTER && value == D3DTEXF_POINT.0 as u32 && crate::config::get().smooth_mips {
        return unsafe { set(this, sampler, kind, D3DTEXF_LINEAR.0 as u32) };
    }
    let aniso = crate::config::get().anisotropy;
    let stage = sampler as usize;
    if aniso <= 1 || stage >= STAGES {
        return unsafe { set(this, sampler, kind, value) };
    }
    if kind == D3DSAMP_MINFILTER {
        state().min_requested[stage] = value;
        return sync_min_filter(this, stage);
    }
    if kind == D3DSAMP_MAXANISOTROPY && state().min_applied[stage] == D3DTEXF_ANISOTROPIC.0 as u32 {
        return unsafe { set(this, sampler, kind, value.max(aniso)) };
    }
    unsafe { set(this, sampler, kind, value) }
}

/// Creates the game's pixel shader, softened (`shadows::soften`) when it is a shadowed one; in
/// test mode also the game's own, paired with the softened one for `set soft_shadows 0`.
unsafe extern "system" fn create_pixel_shader(this: *mut c_void, function: *const u32, out: *mut *mut c_void) -> HRESULT {
    let create = unsafe { original!(O_CREATE_PIXEL_SHADER as CreatePixelShaderFn) };
    let Some(soft) = crate::shadows::soften(function) else { return unsafe { create(this, function, out) } };
    let hr = unsafe { create(this, soft.as_ptr(), out) };
    if hr.is_err() || out.is_null() {
        crate::log::line(&format!("the device refused a softened pixel shader ({hr:?}); the game's is used"));
        return unsafe { create(this, function, out) };
    }
    if crate::autotest::active() {
        let mut original: *mut c_void = core::ptr::null_mut();
        let made = unsafe { create(this, function, &mut original) };
        if made.is_ok() && !original.is_null() {
            crate::shadows::pair(unsafe { out.read() }, original);
        } else {
            crate::log::line(&format!("making the game's pixel shader beside a softened one failed ({made:?})"));
        }
    }
    hr
}

/// Binds the pixel shader `shadows::shown` gives for `shader` (test mode's `set soft_shadows`).
unsafe extern "system" fn set_pixel_shader(this: *mut c_void, shader: *mut c_void) -> HRESULT {
    unsafe { original!(O_SET_PIXEL_SHADER as SetPixelShaderFn)(this, crate::shadows::shown(shader)) }
}

unsafe extern "system" fn set_texture(this: *mut c_void, stage: u32, texture: *mut c_void) -> HRESULT {
    let bound = crate::textures::shown(crate::text::substitute(this, texture));
    let hr = unsafe { original!(O_SET_TEXTURE as SetTextureFn)(this, stage, bound) };
    if hr.is_ok() && crate::config::get().trace {
        crate::probe::bound(stage, texture);
    }
    let index = stage as usize;
    if hr.is_err() || index >= STAGES || crate::config::get().anisotropy <= 1 {
        return hr;
    }
    state().mipmapped[index] =
        unsafe { IDirect3DBaseTexture9::from_raw_borrowed(&bound) }.is_some_and(|t| unsafe { t.GetLevelCount() } > 1);
    let synced = sync_min_filter(this, index);
    if synced.is_err() {
        crate::log::line(&format!("re-applying the minification filter on stage {index} failed: {:#010x}", synced.0));
    }
    hr
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "system" fn original_method() -> u32 {
        1
    }

    extern "system" fn rewritten_method() -> u32 {
        2
    }

    extern "system" fn this_librarys_hook() -> u32 {
        3
    }

    /// A one-slot vtable in this module's writable data, and an object pointing at it.
    static mut VTABLE: [usize; 1] = [0];
    static mut OBJECT: [usize; 1] = [0];
    static SAVED: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn a_hook_installed_over_this_librarys_is_left_in_place_and_its_own_module_is_taken_back() {
        let (vtable, object) = (&raw mut VTABLE, &raw mut OBJECT);
        unsafe {
            (*vtable)[0] = original_method as *const () as usize;
            (*object)[0] = vtable as usize;
        }
        let hook = this_librarys_hook as *const () as usize;
        let read = move || unsafe { vtable.cast::<usize>().read() };
        unsafe { replace(object.cast(), 0, hook, &SAVED) };
        assert_eq!((read(), SAVED.load(Ordering::Acquire)), (hook, original_method as *const () as usize));
        let kernel32 = unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(windows::core::w!("kernel32.dll")) };
        let foreign = match kernel32 {
            Ok(module) => match unsafe { windows::Win32::System::LibraryLoader::GetProcAddress(module, windows::core::s!("GetTickCount")) } {
                Some(f) => f as usize,
                None => panic!("kernel32 has no GetTickCount"),
            },
            Err(e) => panic!("kernel32.dll: {e}"),
        };
        unsafe { (*vtable)[0] = foreign };
        unsafe { replace(object.cast(), 0, hook, &SAVED) };
        restore_hooks("test");
        assert_eq!((read(), SAVED.load(Ordering::Acquire)), (foreign, original_method as *const () as usize), "another module's hook stays");
        unsafe { (*vtable)[0] = rewritten_method as *const () as usize };
        restore_hooks("test");
        assert_eq!((read(), SAVED.load(Ordering::Acquire)), (hook, rewritten_method as *const () as usize), "the vtable's own module's rewrite is taken back");
    }

    #[test]
    fn a_reduction_shrinks_an_axis_at_most_twice_per_pass() {
        assert!(reduction_steps((5120, 2880), (2560, 1440)).is_empty());
        assert!(reduction_steps((3840, 2160), (2560, 1440)).is_empty());
        assert!(reduction_steps((5120, 2880), (0, 0)).is_empty());
        assert_eq!(reduction_steps((7680, 4320), (2560, 1440)), [(5120, 2880)]);
        assert_eq!(reduction_steps((7680, 4320), (1920, 1080)), [(3840, 2160)]);
        assert_eq!(reduction_steps((7680, 4320), (1280, 720)), [(5120, 2880), (2560, 1440)]);
        assert_eq!(reduction_steps((7680, 2880), (2560, 1440)), [(5120, 2880)]);
        for (internal, output) in [((7680, 4320), (640, 480)), ((7680, 4320), (800, 600)), ((5760, 3240), (1920, 1080)), ((7680, 4320), (240, 135))] {
            let steps = reduction_steps(internal, output);
            assert!(steps.len() <= MAX_STEPS, "{internal:?} to {output:?}: {steps:?}");
            let mut sizes = vec![internal];
            sizes.extend(&steps);
            sizes.push(output);
            assert!(sizes.windows(2).all(|w| w[0].0 <= 2 * w[1].0 && w[0].1 <= 2 * w[1].1), "{sizes:?}");
        }
    }
}
