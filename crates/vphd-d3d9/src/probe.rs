//! Trace-mode recorder of what the game creates, locks and draws.
//!
//! `vphd.log` gets every texture created (2D, cube and volume) with its size, levels, usage,
//! format, pool and address; every lock of a texture or surface with its rectangle, flags and
//! result; and the elements of every vertex declaration a draw uses.
//!
//! `trace\frames_<tick>.tsv` holds the frames as differences. Each frame has an `F` row: its
//! number, the tick, its draw calls, its distinct calls, and the vertex shader constants c0..c7
//! of its first draw at full frame size (the camera). Each call a frame makes a different number
//! of times than the frame before gets a `C` row with both counts and its details. A draw is
//! identified by the call, the render target, the vertex and index buffers with their offsets,
//! the primitive type and count, the stride, the vertex declaration or FVF, both shaders, the
//! textures bound at stages 0 to 7, and for user-pointer draws the bytes of its vertices and
//! indices; its row adds the render target's size, each texture's size and format, the vertex
//! buffer's usage and pool, and c0..c7, whose fourth column of c0..c3 is the clip position of
//! the drawn object's pivot. Other per-frame calls (render target changes, StretchRect) are
//! identified by their full text. From an empty frame the rows rebuild every frame's calls and
//! how many times each was made; the order of the calls within a frame is not recorded, and a
//! call's row contains the constants of its first instance in the frame where its count changed.
//! `dump_last_frame` writes one frame complete: every call in order, each draw instance with its
//! own constants.

use core::ffi::c_void;
use core::mem::{offset_of, transmute};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write as _;
use std::sync::{LazyLock, Mutex, MutexGuard};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D9::*;
use windows::core::{HRESULT, Interface};

type SurfaceLockFn = unsafe extern "system" fn(*mut c_void, *mut D3DLOCKED_RECT, *const RECT, u32) -> HRESULT;
type DrawUpFn = unsafe extern "system" fn(*mut c_void, D3DPRIMITIVETYPE, u32, *const c_void, u32) -> HRESULT;
type DrawIndexedUpFn =
    unsafe extern "system" fn(*mut c_void, D3DPRIMITIVETYPE, u32, u32, u32, *const c_void, D3DFORMAT, *const c_void, u32) -> HRESULT;
type DrawFn = unsafe extern "system" fn(*mut c_void, D3DPRIMITIVETYPE, u32, u32) -> HRESULT;
type DrawIndexedFn = unsafe extern "system" fn(*mut c_void, D3DPRIMITIVETYPE, i32, u32, u32, u32, u32) -> HRESULT;

const STAGES: usize = 8;

static O_SURFACE_LOCK: AtomicUsize = AtomicUsize::new(0);
static O_DRAW_UP: AtomicUsize = AtomicUsize::new(0);
static O_DRAW_INDEXED_UP: AtomicUsize = AtomicUsize::new(0);
static O_DRAW: AtomicUsize = AtomicUsize::new(0);
static O_DRAW_INDEXED: AtomicUsize = AtomicUsize::new(0);
static LOCKS_HOOKED: AtomicBool = AtomicBool::new(false);
/// The textures the game last bound at stages 0 to 7.
static BOUND: [AtomicUsize; STAGES] = [const { AtomicUsize::new(0) }; STAGES];

/// A texture as created: width, height (an edge for cubes), depth, levels, usage, format, pool.
#[derive(Clone, Copy)]
struct TextureInfo {
    w: u32,
    h: u32,
    depth: u32,
    levels: u32,
    usage: u32,
    format: u32,
    pool: i32,
}

static TEXTURES: LazyLock<Mutex<HashMap<usize, TextureInfo>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Vertex declarations already logged, by address and elements.
static DECLARATIONS: LazyLock<Mutex<HashMap<usize, Vec<u8>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    match m.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn hash_of(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// Hooks the device's draw calls.
pub unsafe fn hook_device(device: *mut c_void) {
    use crate::render::replace;
    unsafe {
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, DrawPrimitiveUP), vphd_draw_up_entry as *const () as usize, &O_DRAW_UP);
        replace(
            device,
            offset_of!(IDirect3DDevice9_Vtbl, DrawIndexedPrimitiveUP),
            draw_indexed_up as *const () as usize,
            &O_DRAW_INDEXED_UP,
        );
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, DrawPrimitive), draw as *const () as usize, &O_DRAW);
        replace(device, offset_of!(IDirect3DDevice9_Vtbl, DrawIndexedPrimitive), draw_indexed as *const () as usize, &O_DRAW_INDEXED);
    }
}

/// Notes and records the texture the game bound at `stage`.
pub fn bound(stage: u32, texture: *mut c_void) {
    if let Some(slot) = BOUND.get(stage as usize) {
        slot.store(texture as usize, Ordering::Release);
    }
    let mut f = locked(&FRAMES);
    let key = hash_of(("SetTexture", stage, texture as usize));
    f.sequence.push((key, None));
    let entry = f.current.entry(key).or_insert_with(|| (0, Detail::Bind { stage, texture: texture as usize }));
    entry.0 += 1;
}

/// Pixel shaders' sampler declarations, by address: bit `s` is set when the shader declares
/// sampler `s`.
static SAMPLERS: LazyLock<Mutex<HashMap<usize, u8>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The stages below 8 whose textures a pixel shader samples, from the sampler declarations in
/// its bytecode; shader model 1 samples t0 to t3 without declaring them.
fn sampled_stages(shader: &IDirect3DPixelShader9) -> u8 {
    let key = shader.as_raw() as usize;
    if let Some(mask) = locked(&SAMPLERS).get(&key) {
        return *mask;
    }
    let mut size = 0u32;
    let mut mask = 0xFFu8;
    if let Err(e) = unsafe { shader.GetFunction(core::ptr::null_mut(), &mut size) } {
        crate::log::line(&format!("GetFunction size on pixel shader {key:#x} failed: {e}; all stages taken as sampled"));
    } else {
        let mut tokens = vec![0u32; size as usize / 4];
        match unsafe { shader.GetFunction(tokens.as_mut_ptr().cast(), &mut size) } {
            Ok(()) => {
                mask = declared_samplers(&tokens);
                save_disassembly(key, &tokens);
            }
            Err(e) => crate::log::line(&format!("GetFunction on pixel shader {key:#x} failed: {e}; all stages taken as sampled")),
        }
    }
    locked(&SAMPLERS).insert(key, mask);
    mask
}

/// The assembly text of shader bytecode, from d3dx9_33's `D3DXDisassembleShader`.
pub(crate) fn disassemble(tokens: &[u32]) -> Result<String, String> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let d3dx = unsafe { GetModuleHandleW(windows::core::w!("d3dx9_33.dll")) }.map_err(|e| format!("d3dx9_33.dll: {e}"))?;
    let Some(f) = (unsafe { GetProcAddress(d3dx, windows::core::PCSTR(c"D3DXDisassembleShader".as_ptr().cast())) }) else {
        return Err("D3DXDisassembleShader not found".into());
    };
    type Disassemble = unsafe extern "system" fn(*const u32, i32, *const u8, *mut *mut c_void) -> HRESULT;
    let disassemble: Disassemble = unsafe { transmute(f) };
    let mut buffer: *mut c_void = core::ptr::null_mut();
    let hr = unsafe { disassemble(tokens.as_ptr(), 0, core::ptr::null(), &mut buffer) };
    if hr.is_err() || buffer.is_null() {
        return Err(format!("D3DXDisassembleShader: {:#010x}", hr.0));
    }
    let table = unsafe { *(buffer as *const *const usize) };
    let release: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { transmute(*table.add(2)) };
    let pointer: unsafe extern "system" fn(*mut c_void) -> *const u8 = unsafe { transmute(*table.add(3)) };
    let size: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { transmute(*table.add(4)) };
    let bytes = unsafe { core::slice::from_raw_parts(pointer(buffer), size(buffer) as usize) };
    let text = String::from_utf8_lossy(bytes).trim_end_matches('\0').to_string();
    unsafe { release(buffer) };
    Ok(text)
}

/// Writes the disassembly of the pixel shader at `key` to `trace\shaders\ps_<key>.txt`.
fn save_disassembly(key: usize, tokens: &[u32]) {
    let saved = disassemble(tokens).and_then(|text| {
        let base = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA unset")?;
        let dir = std::path::Path::new(&base).join("VivaPinataHD").join("trace").join("shaders");
        std::fs::create_dir_all(&dir).map_err(|e| format!("creating {} failed: {e}", dir.display()))?;
        let path = dir.join(format!("ps_{key:08x}.txt"));
        std::fs::write(&path, text).map_err(|e| format!("writing {} failed: {e}", path.display()))
    });
    if let Err(e) = saved {
        crate::log::line(&format!("pixel shader {key:#x} disassembly not saved: {e}"));
    }
}

/// The sampler declarations in pixel shader bytecode as a mask of stages below 8.
fn declared_samplers(tokens: &[u32]) -> u8 {
    let Some(&version) = tokens.first() else { return 0xFF };
    if (version >> 8) & 0xFF < 2 {
        return 0x0F;
    }
    let mut mask = 0u8;
    let mut i = 1;
    while i < tokens.len() {
        let token = tokens[i];
        if token == 0x0000_FFFF {
            break;
        }
        let opcode = token & 0xFFFF;
        let length = if opcode == 0xFFFE { (token >> 16) & 0x7FFF } else { (token >> 24) & 0x0F } as usize;
        if opcode == 0x1F
            && let Some(&dest) = tokens.get(i + 2)
        {
            let register_type = ((dest >> 28) & 0x7) | ((dest >> 8) & 0x18);
            let number = dest & 0x7FF;
            if register_type == 10 && number < 8 {
                mask |= 1 << number;
            }
        }
        i += 1 + length;
    }
    mask
}

/// Records and logs a texture the game created; hooks surface locking on the first one.
#[allow(clippy::too_many_arguments)]
pub fn texture_created(kind: &str, texture: *mut c_void, w: u32, h: u32, depth: u32, levels: u32, usage: u32, format: D3DFORMAT, pool: D3DPOOL) {
    if texture.is_null() {
        return;
    }
    crate::log::line(&format!(
        "{kind} texture {w}x{h}x{depth} levels {levels} usage {usage:#x} fmt {} pool {} at {:#x}",
        format.0,
        pool.0,
        texture as usize
    ));
    locked(&TEXTURES).insert(texture as usize, TextureInfo { w, h, depth, levels, usage, format: format.0, pool: pool.0 });
    if kind == "2d" && !LOCKS_HOOKED.swap(true, Ordering::AcqRel) {
        unsafe { hook_surface_locks(texture) };
    }
}

fn texture_text(texture: usize) -> String {
    if texture == 0 {
        return "-".into();
    }
    match locked(&TEXTURES).get(&texture) {
        Some(t) => format!(
            "{texture:#x} {}x{}x{} l{} u{:#x} f{} p{}",
            t.w, t.h, t.depth, t.levels, t.usage, t.format, t.pool
        ),
        None => format!("{texture:#x} (not seen created)"),
    }
}

/// Hooks surface locking; texture locking is hooked by `text`, which reports to `note_lock`.
unsafe fn hook_surface_locks(texture: *mut c_void) {
    use crate::render::replace;
    let Some(t) = (unsafe { IDirect3DTexture9::from_raw_borrowed(&texture) }) else { return };
    match unsafe { t.GetSurfaceLevel(0) } {
        Ok(surface) => unsafe {
            replace(surface.as_raw(), offset_of!(IDirect3DSurface9_Vtbl, LockRect), surface_lock as *const () as usize, &O_SURFACE_LOCK)
        },
        Err(e) => crate::log::line(&format!("GetSurfaceLevel(0) on a new texture failed: {e}; locks through surfaces go unlogged")),
    }
}

unsafe extern "system" fn surface_lock(this: *mut c_void, out: *mut D3DLOCKED_RECT, rect: *const RECT, flags: u32) -> HRESULT {
    let hr = unsafe { transmute::<usize, SurfaceLockFn>(O_SURFACE_LOCK.load(Ordering::Acquire))(this, out, rect, flags) };
    let r = unsafe { rect.as_ref() }.map(|r| (r.left, r.top, r.right, r.bottom));
    crate::log::line(&format!(
        "lock surface {:#x} ({}) of {} rect {r:?} flags {flags:#x} -> {:#010x}",
        this as usize,
        surface_size(this),
        texture_text(container(this)),
        hr.0
    ));
    hr
}

/// The 2D texture `surface` belongs to, or 0.
fn container(surface: *mut c_void) -> usize {
    let Some(s) = (unsafe { IDirect3DSurface9::from_raw_borrowed(&surface) }) else { return 0 };
    let mut out: *mut c_void = core::ptr::null_mut();
    let hr = unsafe { (Interface::vtable(s).GetContainer)(surface, &IDirect3DTexture9::IID, &mut out) };
    if hr.is_err() || out.is_null() {
        return 0;
    }
    unsafe { IDirect3DTexture9::from_raw(out) }.as_raw() as usize
}

fn surface_size(surface: *mut c_void) -> String {
    let Some(s) = (unsafe { IDirect3DSurface9::from_raw_borrowed(&surface) }) else { return "null".into() };
    let mut d = D3DSURFACE_DESC::default();
    match unsafe { s.GetDesc(&mut d) } {
        Ok(()) => format!("{}x{} fmt {} usage {:#x} pool {}", d.Width, d.Height, d.Format.0, d.Usage, d.Pool.0),
        Err(e) => format!("GetDesc failed: {e}"),
    }
}

/// Logs a lock of a texture.
pub(crate) fn note_lock(texture: usize, via: String, rect: *const RECT, flags: u32, hr: HRESULT) {
    let r = unsafe { rect.as_ref() }.map(|r| (r.left, r.top, r.right, r.bottom));
    crate::log::line(&format!("lock {} {via} rect {r:?} flags {flags:#x} -> {:#010x}", texture_text(texture), hr.0));
}

fn vertices_for(kind: D3DPRIMITIVETYPE, primitives: u32) -> u32 {
    match kind {
        D3DPT_POINTLIST => primitives,
        D3DPT_LINELIST => primitives * 2,
        D3DPT_LINESTRIP => primitives + 1,
        D3DPT_TRIANGLELIST => primitives * 3,
        D3DPT_TRIANGLESTRIP | D3DPT_TRIANGLEFAN => primitives + 2,
        unknown => {
            crate::log::line(&format!("primitive type {} has no known vertex count", unknown.0));
            0
        }
    }
}

/// Everything a draw call is identified by, and the shader constants it ran with.
#[derive(Clone, Copy)]
struct Draw {
    call: &'static str,
    target: usize,
    target_size: (u32, u32),
    kind: i32,
    primitives: u32,
    vertices: usize,
    vertex_offset: u32,
    stride: u32,
    vertex_usage: u32,
    vertex_pool: i32,
    indices: usize,
    base: i32,
    min_vertex: u32,
    vertex_count: u32,
    start: u32,
    declaration: usize,
    fvf: u32,
    vertex_shader: usize,
    pixel_shader: usize,
    textures: [usize; STAGES],
    /// Bit `s` set: the pixel shader samples stage `s` (all set without a pixel shader).
    sampled: u8,
    data: u64,
    /// The game's return address for a `DrawPrimitiveUP`; 0 for other draws.
    caller: usize,
    constants: [f32; 32],
}

impl Draw {
    /// The hash of everything but the constants and the textures at stages the pixel shader
    /// does not sample; those bindings are recorded by their SetTexture rows.
    fn identity(&self) -> u64 {
        let used: [usize; STAGES] = core::array::from_fn(|i| if self.sampled & (1 << i) != 0 { self.textures[i] } else { 0 });
        hash_of((
            (self.call, self.target, self.target_size, self.kind, self.primitives),
            (self.vertices, self.vertex_offset, self.stride, self.vertex_usage, self.vertex_pool),
            (self.indices, self.base, self.min_vertex, self.vertex_count, self.start),
            (self.declaration, self.fvf, self.vertex_shader, self.pixel_shader, used, self.sampled, self.data, self.caller),
        ))
    }

    fn text(&self) -> String {
        let mut s = format!(
            "{} rt {:#x} {}x{} type {} prims {} vb {:#x}+{} stride {} vb-usage {:#x} vb-pool {} ib {:#x} base {} min {} verts {} start {} decl {:#x} fvf {:#x} vs {:#x} ps {:#x} data {:#x} caller {:#x} tex",
            self.call,
            self.target,
            self.target_size.0,
            self.target_size.1,
            self.kind,
            self.primitives,
            self.vertices,
            self.vertex_offset,
            self.stride,
            self.vertex_usage,
            self.vertex_pool,
            self.indices,
            self.base,
            self.min_vertex,
            self.vertex_count,
            self.start,
            self.declaration,
            self.fvf,
            self.vertex_shader,
            self.pixel_shader,
            self.data,
            self.caller
        );
        for (stage, texture) in self.textures.iter().enumerate() {
            if *texture != 0 {
                let unsampled = if self.sampled & (1 << stage) == 0 { " unsampled" } else { "" };
                s.push_str(&format!(" [{stage}{unsampled}] {}", texture_text(*texture)));
            }
        }
        s.push_str(" c");
        for v in self.constants {
            s.push_str(&format!(" {v:.4}"));
        }
        s
    }
}

enum Detail {
    Draw(Box<Draw>),
    Text(String),
    Bind { stage: u32, texture: usize },
    Sampler { sampler: u32, kind: i32, value: u32 },
}

impl Detail {
    fn text(&self) -> String {
        match self {
            Detail::Draw(d) => d.text(),
            Detail::Text(t) => t.clone(),
            Detail::Bind { stage, texture } => format!("SetTexture {stage} {}", texture_text(*texture)),
            Detail::Sampler { sampler, kind, value } => format!("SetSamplerState {sampler} type {kind} value {value:#x}"),
        }
    }
}

/// Records a sampler state the game set.
pub fn record_sampler(sampler: u32, kind: i32, value: u32) {
    let mut f = locked(&FRAMES);
    let key = hash_of(("SetSamplerState", sampler, kind, value));
    f.sequence.push((key, None));
    let entry = f.current.entry(key).or_insert_with(|| (0, Detail::Sampler { sampler, kind, value }));
    entry.0 += 1;
}

#[derive(Default)]
struct Frames {
    number: u64,
    draw_calls: u64,
    camera: Option<[f32; 32]>,
    current: HashMap<u64, (u32, Detail)>,
    previous: HashMap<u64, (u32, Detail)>,
    /// Every call of the frame in progress in the order the game made it: its key in `current`
    /// and, for a draw, the shader constants that instance ran with.
    sequence: Vec<(u64, Option<[f32; 32]>)>,
    /// `sequence` of the frame last ended, whose calls are in `previous`.
    last_sequence: Vec<(u64, Option<[f32; 32]>)>,
    /// The vertex data of every `DrawPrimitiveUP` of the frame in progress, read as `f32`s, by
    /// the data's hash.
    vertices: HashMap<u64, Vec<f32>>,
    /// `vertices` of the frame last ended.
    last_vertices: HashMap<u64, Vec<f32>>,
    /// The game-code values on the stack (`game_stack`) when each `DrawPrimitiveUP` of the frame
    /// in progress was made, by its data hash.
    stacks: HashMap<u64, Vec<u32>>,
    /// `stacks` of the frame last ended.
    last_stacks: HashMap<u64, Vec<u32>>,
    file: Option<std::io::BufWriter<std::fs::File>>,
    unwritable: bool,
}

static FRAMES: LazyLock<Mutex<Frames>> = LazyLock::new(|| Mutex::new(Frames::default()));

/// The device state a draw runs with, apart from what the call itself passes.
fn draw_state(device: *mut c_void, call: &'static str, kind: D3DPRIMITIVETYPE, primitives: u32) -> Option<Draw> {
    let dev = unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }?;
    let vt = Interface::vtable(dev);
    let (target, target_size) = crate::render::target();
    let mut d = Draw {
        call,
        target,
        target_size,
        kind: kind.0,
        primitives,
        vertices: 0,
        vertex_offset: 0,
        stride: 0,
        vertex_usage: 0,
        vertex_pool: 0,
        indices: 0,
        base: 0,
        min_vertex: 0,
        vertex_count: 0,
        start: 0,
        declaration: 0,
        fvf: 0,
        vertex_shader: 0,
        pixel_shader: 0,
        textures: core::array::from_fn(|i| BOUND[i].load(Ordering::Acquire)),
        sampled: 0xFF,
        data: 0,
        caller: 0,
        constants: [0.0; 32],
    };
    let mut p: *mut c_void = core::ptr::null_mut();
    if unsafe { (vt.GetVertexShader)(device, &mut p) }.is_ok() && !p.is_null() {
        d.vertex_shader = unsafe { IDirect3DVertexShader9::from_raw(p) }.as_raw() as usize;
        if let Err(e) = unsafe { dev.GetVertexShaderConstantF(0, d.constants.as_mut_ptr(), 8) } {
            crate::log::line(&format!("GetVertexShaderConstantF for the frame recorder failed: {e}"));
        }
    }
    let mut p: *mut c_void = core::ptr::null_mut();
    if unsafe { (vt.GetPixelShader)(device, &mut p) }.is_ok() && !p.is_null() {
        let shader = unsafe { IDirect3DPixelShader9::from_raw(p) };
        d.pixel_shader = shader.as_raw() as usize;
        d.sampled = sampled_stages(&shader);
    }
    if let Err(e) = unsafe { dev.GetFVF(&mut d.fvf) } {
        crate::log::line(&format!("GetFVF for the frame recorder failed: {e}"));
    }
    let mut p: *mut c_void = core::ptr::null_mut();
    if unsafe { (vt.GetVertexDeclaration)(device, &mut p) }.is_ok() && !p.is_null() {
        let declaration = unsafe { IDirect3DVertexDeclaration9::from_raw(p) };
        d.declaration = declaration.as_raw() as usize;
        note_declaration(&declaration);
    }
    Some(d)
}

/// The vertex buffer bound at stream 0 with its offset, stride, usage and pool.
fn stream0(device: *mut c_void, d: &mut Draw) {
    let Some(dev) = (unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }) else { return };
    let mut p: *mut c_void = core::ptr::null_mut();
    let hr = unsafe { (Interface::vtable(dev).GetStreamSource)(device, 0, &mut p, &mut d.vertex_offset, &mut d.stride) };
    if hr.is_err() || p.is_null() {
        return;
    }
    let buffer = unsafe { IDirect3DVertexBuffer9::from_raw(p) };
    d.vertices = buffer.as_raw() as usize;
    let mut desc = D3DVERTEXBUFFER_DESC::default();
    match unsafe { buffer.GetDesc(&mut desc) } {
        Ok(()) => {
            d.vertex_usage = desc.Usage;
            d.vertex_pool = desc.Pool.0;
        }
        Err(e) => crate::log::line(&format!("GetDesc on a vertex buffer for the frame recorder failed: {e}")),
    }
}

fn indices(device: *mut c_void) -> usize {
    let Some(dev) = (unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }) else { return 0 };
    let mut p: *mut c_void = core::ptr::null_mut();
    let hr = unsafe { (Interface::vtable(dev).GetIndices)(device, &mut p) };
    if hr.is_err() || p.is_null() {
        return 0;
    }
    unsafe { IDirect3DIndexBuffer9::from_raw(p) }.as_raw() as usize
}

/// Logs a vertex declaration's elements the first time its address holds them.
fn note_declaration(declaration: &IDirect3DVertexDeclaration9) {
    let mut count = 0u32;
    if let Err(e) = unsafe { declaration.GetDeclaration(core::ptr::null_mut(), &mut count) } {
        crate::log::line(&format!("GetDeclaration count failed: {e}"));
        return;
    }
    let mut elements = vec![D3DVERTEXELEMENT9::default(); count as usize];
    if let Err(e) = unsafe { declaration.GetDeclaration(elements.as_mut_ptr(), &mut count) } {
        crate::log::line(&format!("GetDeclaration failed: {e}"));
        return;
    }
    let bytes: Vec<u8> = elements
        .iter()
        .flat_map(|e| [e.Stream.to_le_bytes().as_slice(), e.Offset.to_le_bytes().as_slice(), &[e.Type, e.Method, e.Usage, e.UsageIndex]].concat())
        .collect();
    let key = declaration.as_raw() as usize;
    if locked(&DECLARATIONS).get(&key) == Some(&bytes) {
        return;
    }
    locked(&DECLARATIONS).insert(key, bytes);
    let listed: Vec<String> = elements
        .iter()
        .map(|e| format!("stream {} offset {} type {} method {} usage {} index {}", e.Stream, e.Offset, e.Type, e.Method, e.Usage, e.UsageIndex))
        .collect();
    crate::log::line(&format!("declaration {key:#x}: {}", listed.join("; ")));
}

/// Vertex buffers test scripts asked for that no draw has matched yet: the next indexed draw with
/// a request's primitive count, vertex count and stride has its whole vertex buffer written to the
/// request's path, and its own indices to the path with the extension `idx`.
static VB_REQUESTS: Mutex<Vec<(u32, u32, u32, std::path::PathBuf)>> = Mutex::new(Vec::new());

/// Asks for the vertex buffer of the next indexed draw matching `primitives`, `vertex_count`
/// and `stride` to be written to `path`.
pub fn request_vertex_buffer(primitives: u32, vertex_count: u32, stride: u32, path: std::path::PathBuf) {
    locked(&VB_REQUESTS).push((primitives, vertex_count, stride, path));
}

/// The vertex buffer requests no draw has matched yet, one line each.
pub fn unmatched_vertex_buffer_requests() -> Vec<String> {
    locked(&VB_REQUESTS)
        .iter()
        .map(|(p, v, s, path)| format!("{p} primitives, {v} vertices, stride {s} for {}", path.display()))
        .collect()
}

fn copy_requested_vertex_buffer(d: &Draw) {
    if d.vertices == 0 {
        return;
    }
    let mut requests = locked(&VB_REQUESTS);
    let Some(at) = requests.iter().position(|(p, v, s, _)| (d.primitives, d.vertex_count, d.stride) == (*p, *v, *s)) else {
        return;
    };
    let (_, _, _, path) = requests.remove(at);
    drop(requests);
    let raw = d.vertices as *mut c_void;
    let Some(vb) = (unsafe { IDirect3DVertexBuffer9::from_raw_borrowed(&raw) }) else { return };
    let copied = (|| -> Result<usize, String> {
        let mut desc = D3DVERTEXBUFFER_DESC::default();
        unsafe { vb.GetDesc(&mut desc) }.map_err(|e| format!("GetDesc: {e}"))?;
        let mut data: *mut c_void = core::ptr::null_mut();
        unsafe { vb.Lock(0, 0, &mut data, D3DLOCK_READONLY as u32) }.map_err(|e| format!("Lock: {e}"))?;
        let bytes = unsafe { core::slice::from_raw_parts(data as *const u8, desc.Size as usize) }.to_vec();
        unsafe { vb.Unlock() }.map_err(|e| format!("Unlock: {e}"))?;
        std::fs::write(&path, &bytes).map_err(|e| format!("writing {}: {e}", path.display()))?;
        Ok(bytes.len())
    })();
    match copied {
        Ok(n) => crate::log::line(&format!("vertex buffer {:#x} ({n} bytes, stride {}) written to {}", d.vertices, d.stride, path.display())),
        Err(e) => crate::log::line(&format!("vertex buffer {:#x} not copied: {e}", d.vertices)),
    }
    let index_path = path.with_extension("idx");
    match copy_draw_indices(d, &index_path) {
        Ok(text) => crate::log::line(&format!("index buffer {:#x}: {text}, written to {}", d.indices, index_path.display())),
        Err(e) => crate::log::line(&format!("index buffer {:#x} not copied: {e}", d.indices)),
    }
}

/// Writes the indices draw `d` used to `path` in draw order, each as a little-endian u32 vertex
/// number in its vertex buffer (the index plus the draw's base vertex). Returns what was read.
fn copy_draw_indices(d: &Draw, path: &std::path::Path) -> Result<String, String> {
    let raw = d.indices as *mut c_void;
    let Some(ib) = (unsafe { IDirect3DIndexBuffer9::from_raw_borrowed(&raw) }) else {
        return Err("the draw has no index buffer".into());
    };
    let mut desc = D3DINDEXBUFFER_DESC::default();
    unsafe { ib.GetDesc(&mut desc) }.map_err(|e| format!("GetDesc: {e}"))?;
    let size = match desc.Format {
        D3DFMT_INDEX16 => 2,
        D3DFMT_INDEX32 => 4,
        other => return Err(format!("index format {} is neither 16 nor 32 bits", other.0)),
    };
    let count = vertices_for(D3DPRIMITIVETYPE(d.kind), d.primitives) as usize;
    let first = d.start as usize * size;
    let end = first + count * size;
    if end > desc.Size as usize {
        return Err(format!("indices at bytes {first}..{end} pass the end of the {}-byte buffer", desc.Size));
    }
    let mut data: *mut c_void = core::ptr::null_mut();
    unsafe { ib.Lock(0, 0, &mut data, D3DLOCK_READONLY as u32) }.map_err(|e| format!("Lock: {e}"))?;
    let bytes = unsafe { core::slice::from_raw_parts((data as *const u8).add(first), count * size) }.to_vec();
    unsafe { ib.Unlock() }.map_err(|e| format!("Unlock: {e}"))?;
    let vertices: Vec<u8> = bytes
        .chunks_exact(size)
        .map(|c| if size == 2 { i64::from(u16::from_le_bytes([c[0], c[1]])) } else { i64::from(u32::from_le_bytes([c[0], c[1], c[2], c[3]])) })
        .flat_map(|i| ((i + i64::from(d.base)) as u32).to_le_bytes())
        .collect();
    std::fs::write(path, &vertices).map_err(|e| format!("writing {}: {e}", path.display()))?;
    Ok(format!("{count} {}-bit indices from index {} with base vertex {}, primitive type {}", size * 8, d.start, d.base, d.kind))
}

fn record_draw(d: Draw) {
    copy_requested_vertex_buffer(&d);
    let mut f = locked(&FRAMES);
    f.draw_calls += 1;
    if f.camera.is_none() && d.vertex_shader != 0 && crate::render::main_target_bound() {
        f.camera = Some(d.constants);
    }
    let key = d.identity();
    f.sequence.push((key, Some(d.constants)));
    let entry = f.current.entry(key).or_insert_with(|| (0, Detail::Draw(Box::new(d))));
    entry.0 += 1;
}

/// Records a per-frame call other than a draw, identified by its full text.
pub fn record_call(text: String) {
    let mut f = locked(&FRAMES);
    let key = hash_of(&text);
    f.sequence.push((key, None));
    let entry = f.current.entry(key).or_insert_with(|| (0, Detail::Text(text)));
    entry.0 += 1;
}

/// Ends a frame: writes its `F` row and a `C` row for each call made a different number of
/// times than in the frame before, then starts the next frame.
pub fn frame_end() {
    let mut f = locked(&FRAMES);
    f.number += 1;
    if f.file.is_none() && !f.unwritable {
        match open_recording() {
            Ok(file) => f.file = Some(file),
            Err(e) => {
                f.unwritable = true;
                crate::log::line(&format!("frame recorder: {e}; frames are not recorded"));
            }
        }
    }
    let mut rows = format!("F\t{}\t{}\t{}\t{}\t", f.number, crate::log::tick(), f.draw_calls, f.current.len());
    match f.camera {
        Some(c) => {
            for v in c {
                rows.push_str(&format!("{v:.4} "));
            }
        }
        None => rows.push('-'),
    }
    rows.push('\n');
    for (key, (count, detail)) in &f.current {
        let before = match f.previous.get(key) {
            Some((n, _)) => *n,
            None => 0,
        };
        if before != *count {
            rows.push_str(&format!("C\t{}\t{before}\t{count}\t{}\n", f.number, detail.text()));
        }
    }
    for (key, (count, detail)) in &f.previous {
        if !f.current.contains_key(key) {
            rows.push_str(&format!("C\t{}\t{count}\t0\t{}\n", f.number, detail.text()));
        }
    }
    let written = match f.file.as_mut() {
        Some(file) => file.write_all(rows.as_bytes()).and_then(|()| file.flush()),
        None => Ok(()),
    };
    if let Err(e) = written {
        f.file = None;
        f.unwritable = true;
        crate::log::line(&format!("frame recorder: writing failed: {e}; recording stopped"));
    }
    let current = std::mem::take(&mut f.current);
    f.previous = current;
    let sequence = std::mem::take(&mut f.sequence);
    f.last_sequence = sequence;
    let vertices = std::mem::take(&mut f.vertices);
    f.last_vertices = vertices;
    let stacks = std::mem::take(&mut f.stacks);
    f.last_stacks = stacks;
    f.draw_calls = 0;
    f.camera = None;
}

/// Writes the frame last ended to `path`: a header row, an `S` row for every call in the order
/// the game made it (each draw instance with the shader constants it ran with), an `I` row for
/// each distinct call with how many times the frame made it and its details, a `V` row with the
/// vertex data of each distinct `DrawPrimitiveUP` data hash as `f32`s, and a `K` row with the
/// game-code values on the stack when it was drawn; `S` and `I` rows share the call's key, and
/// `V` and `K` rows the `data` of `I` rows. Returns the number of calls.
pub fn dump_last_frame(path: &std::path::Path) -> Result<usize, String> {
    let (text, calls) = {
        let f = locked(&FRAMES);
        let mut text = format!("frame\t{}\tcalls\t{}\tdistinct\t{}\n", f.number, f.last_sequence.len(), f.previous.len());
        for (order, (key, constants)) in f.last_sequence.iter().enumerate() {
            text.push_str(&format!("S\t{order}\t{key:016x}"));
            if let Some(c) = constants {
                text.push_str("\tc");
                for v in c {
                    text.push_str(&format!(" {v:.4}"));
                }
            }
            text.push('\n');
        }
        for (key, (count, detail)) in &f.previous {
            text.push_str(&format!("I\t{key:016x}\t{count}\t{}\n", detail.text()));
        }
        for (hash, floats) in &f.last_vertices {
            text.push_str(&format!("V\t{hash:#x}\t"));
            for v in floats {
                text.push_str(&format!(" {v:.3}"));
            }
            text.push('\n');
        }
        for (hash, stack) in &f.last_stacks {
            text.push_str(&format!("K\t{hash:#x}\t"));
            for v in stack {
                text.push_str(&format!(" {v:#x}"));
            }
            text.push('\n');
        }
        (text, f.last_sequence.len())
    };
    std::fs::write(path, text).map_err(|e| format!("writing {} failed: {e}", path.display()))?;
    Ok(calls)
}

fn open_recording() -> Result<std::io::BufWriter<std::fs::File>, String> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA unset")?;
    let dir = std::path::Path::new(&base).join("VivaPinataHD").join("trace");
    std::fs::create_dir_all(&dir).map_err(|e| format!("creating {} failed: {e}", dir.display()))?;
    let path = dir.join(format!("frames_{}.tsv", crate::log::tick()));
    let file = std::fs::File::create(&path).map_err(|e| format!("creating {} failed: {e}", path.display()))?;
    crate::log::line(&format!("frame recorder: writing {}", path.display()));
    let mut w = std::io::BufWriter::with_capacity(1 << 20, file);
    w.write_all(b"F\tframe\ttick\tdraw calls\tdistinct calls\tc0..c7 of the first full-size draw\nC\tframe\tcount before\tcount now\tcall\n")
        .map_err(|e| format!("writing {} failed: {e}", path.display()))?;
    Ok(w)
}

/// Counts a draw toward test mode's frame and says whether the recorder records it: every draw
/// is recorded whenever trace mode is on.
fn counted() -> bool {
    crate::autotest::count_draw();
    crate::config::get().trace
}

/// The return address of the game's latest `DrawPrimitiveUP`, which `vphd_draw_up_entry` reads
/// from the stack on entry.
static DRAW_UP_CALLER: AtomicUsize = AtomicUsize::new(0);

// The device's DrawPrimitiveUP slot points here: the return address at [esp] is kept in
// DRAW_UP_CALLER, then draw_up runs with the stack as the game left it.
core::arch::global_asm!(
    ".globl _vphd_draw_up_entry",
    "_vphd_draw_up_entry:",
    "mov eax, dword ptr [esp]",
    "mov dword ptr [{caller}], eax",
    "jmp {draw_up}",
    caller = sym DRAW_UP_CALLER,
    draw_up = sym draw_up,
);

unsafe extern "C" {
    fn vphd_draw_up_entry();
}

/// The game's code section, `.text` of Viva Pinata.exe.
const GAME_CODE: core::ops::Range<u32> = 0x40_1000..0x98_1861;
/// The game's data section, `.data` of Viva Pinata.exe, initialized and zero-filled.
const GAME_DATA: core::ops::Range<usize> = 0xAB_3000..0xFA_656C;

/// Every address in the game's data section holding `value` as a `u32`, and every one holding
/// it as an `f32`.
pub fn find_in_game_data(value: u32) -> (Vec<usize>, Vec<usize>) {
    let as_float = (value as f32).to_bits();
    let (mut ints, mut floats) = (Vec::new(), Vec::new());
    let mut at = GAME_DATA.start;
    while at + 4 <= GAME_DATA.end {
        let v = unsafe { (at as *const u32).read_unaligned() };
        if v == value {
            ints.push(at);
        }
        if v == as_float {
            floats.push(at);
        }
        at += 4;
    }
    (ints, floats)
}

/// Every value on this thread's stack, from the current frame up to the stack's base, that lies
/// in the game's code section, nearest first: the return addresses of the game's call chain,
/// together with any other value that happens to fall in that range.
pub(crate) fn game_stack() -> Vec<u32> {
    let sp: usize;
    unsafe { core::arch::asm!("mov {}, esp", out(reg) sp) };
    game_stack_from(sp)
}

/// `game_stack` from the stack address `sp` of this thread up to the stack's base.
pub(crate) fn game_stack_from(sp: usize) -> Vec<u32> {
    let base: usize;
    unsafe { core::arch::asm!("mov {}, dword ptr fs:[4]", out(reg) base) };
    let mut out = Vec::new();
    let mut at = sp;
    while at + 4 <= base {
        let v = unsafe { (at as *const u32).read() };
        if GAME_CODE.contains(&v) {
            out.push(v);
        }
        at += 4;
    }
    out
}

/// Keeps the vertex data of a `DrawPrimitiveUP` of this frame, read as `f32`s, and the game-code
/// values on the stack, under the data's hash.
fn record_vertices(hash: u64, bytes: &[u8]) {
    let stack = game_stack();
    let mut f = locked(&FRAMES);
    f.vertices.entry(hash).or_insert_with(|| bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect());
    f.stacks.entry(hash).or_insert(stack);
}

unsafe extern "system" fn draw_up(this: *mut c_void, kind: D3DPRIMITIVETYPE, primitives: u32, data: *const c_void, stride: u32) -> HRESULT {
    crate::reshade::before_draw_up(this, DRAW_UP_CALLER.load(Ordering::Acquire));
    if counted()
        && let Some(mut d) = draw_state(this, "DrawPrimitiveUP", kind, primitives)
    {
        d.stride = stride;
        d.caller = DRAW_UP_CALLER.load(Ordering::Acquire);
        if !data.is_null() {
            let len = (vertices_for(kind, primitives) * stride) as usize;
            let bytes = unsafe { core::slice::from_raw_parts(data as *const u8, len) };
            d.data = hash_of(bytes);
            record_vertices(d.data, bytes);
        }
        record_draw(d);
    }
    unsafe { transmute::<usize, DrawUpFn>(O_DRAW_UP.load(Ordering::Acquire))(this, kind, primitives, data, stride) }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn draw_indexed_up(
    this: *mut c_void,
    kind: D3DPRIMITIVETYPE,
    min_vertex: u32,
    vertex_count: u32,
    primitives: u32,
    index_data: *const c_void,
    index_format: D3DFORMAT,
    data: *const c_void,
    stride: u32,
) -> HRESULT {
    if counted()
        && let Some(mut d) = draw_state(this, "DrawIndexedPrimitiveUP", kind, primitives)
    {
        d.stride = stride;
        d.min_vertex = min_vertex;
        d.vertex_count = vertex_count;
        let index_size = if index_format == D3DFMT_INDEX32 { 4 } else { 2 };
        let vertex_bytes = if data.is_null() {
            &[][..]
        } else {
            unsafe { core::slice::from_raw_parts((data as *const u8).add((min_vertex * stride) as usize), (vertex_count * stride) as usize) }
        };
        let index_bytes = if index_data.is_null() {
            &[][..]
        } else {
            unsafe { core::slice::from_raw_parts(index_data as *const u8, (vertices_for(kind, primitives) * index_size) as usize) }
        };
        d.data = hash_of((vertex_bytes, index_bytes, index_format.0));
        record_draw(d);
    }
    unsafe {
        transmute::<usize, DrawIndexedUpFn>(O_DRAW_INDEXED_UP.load(Ordering::Acquire))(
            this,
            kind,
            min_vertex,
            vertex_count,
            primitives,
            index_data,
            index_format,
            data,
            stride,
        )
    }
}

unsafe extern "system" fn draw(this: *mut c_void, kind: D3DPRIMITIVETYPE, start: u32, primitives: u32) -> HRESULT {
    if counted()
        && let Some(mut d) = draw_state(this, "DrawPrimitive", kind, primitives)
    {
        d.start = start;
        stream0(this, &mut d);
        record_draw(d);
    }
    unsafe { transmute::<usize, DrawFn>(O_DRAW.load(Ordering::Acquire))(this, kind, start, primitives) }
}

unsafe extern "system" fn draw_indexed(
    this: *mut c_void,
    kind: D3DPRIMITIVETYPE,
    base: i32,
    min_vertex: u32,
    vertex_count: u32,
    start: u32,
    primitives: u32,
) -> HRESULT {
    if counted()
        && let Some(mut d) = draw_state(this, "DrawIndexedPrimitive", kind, primitives)
    {
        d.base = base;
        d.min_vertex = min_vertex;
        d.vertex_count = vertex_count;
        d.start = start;
        stream0(this, &mut d);
        d.indices = indices(this);
        record_draw(d);
    }
    unsafe { transmute::<usize, DrawIndexedFn>(O_DRAW_INDEXED.load(Ordering::Acquire))(this, kind, base, min_vertex, vertex_count, start, primitives) }
}

#[cfg(test)]
mod tests {
    use super::{Detail, FRAMES, declared_samplers, dump_last_frame, locked};
    use std::collections::HashMap;

    #[test]
    fn a_dump_lists_every_call_in_order_and_each_distinct_call_once() -> Result<(), String> {
        {
            let mut f = locked(&FRAMES);
            f.number = 7;
            let mut first = [0.0f32; 32];
            first[3] = 1.5;
            f.last_sequence = vec![(1, None), (2, Some(first)), (2, Some([0.0; 32])), (1, None)];
            f.previous = HashMap::from([(1, (2, Detail::Text("SetRenderTarget 0".into()))), (2, (2, Detail::Text("draw".into())))]);
        }
        let path = std::env::temp_dir().join(format!("vphd_dump_test_{}.tsv", std::process::id()));
        let calls = dump_last_frame(&path)?;
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        assert_eq!(calls, 4);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "frame\t7\tcalls\t4\tdistinct\t2");
        assert_eq!(lines[1], "S\t0\t0000000000000001");
        assert!(lines[2].starts_with("S\t1\t0000000000000002\tc 0.0000 0.0000 0.0000 1.5000 "), "{}", lines[2]);
        assert!(lines[3].starts_with("S\t2\t0000000000000002\tc 0.0000 0.0000 0.0000 0.0000 "), "{}", lines[3]);
        assert_eq!(lines[4], "S\t3\t0000000000000001");
        let mut distinct: Vec<&str> = lines[5..].to_vec();
        distinct.sort_unstable();
        assert_eq!(distinct, ["I\t0000000000000001\t2\tSetRenderTarget 0", "I\t0000000000000002\t2\tdraw"]);
        Ok(())
    }

    /// `dcl_2d s<n>`: the opcode with two parameters, a 2D sampler usage, a sampler register.
    fn dcl_sampler(n: u32) -> [u32; 3] {
        [0x0200_001F, 0x9000_0000, 0xA000_0800 | n]
    }

    #[test]
    fn sampler_declarations_give_their_stages() {
        let mut tokens = vec![0xFFFF_0200, 0x0002_FFFE, 0x1234_5678, 0x9ABC_DEF0];
        tokens.extend(dcl_sampler(0));
        tokens.extend(dcl_sampler(2));
        tokens.extend([0x0300_0042, 0x800F_0800, 0xB0E4_0000, 0xA0E4_0800, 0x0000_FFFF]);
        assert_eq!(declared_samplers(&tokens), 0b101);
    }

    #[test]
    fn shader_model_1_samples_the_first_four_stages() {
        assert_eq!(declared_samplers(&[0xFFFF_0101, 0x0000_FFFF]), 0x0F);
    }
}
