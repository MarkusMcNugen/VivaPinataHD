//! In-memory changes to Viva Pinata.exe v1.0, applied from `DllMain` before any game code runs:
//! the settings limit on the render size, the in-game resolution list, the launcher check, an
//! optional render size forced to a multiple of the desktop for supersampling, the fur shell
//! count, the distance of the near and far shadow maps, and how far models keep their detail.
//!
//! The executable has no relocation table and always loads at 0x400000. Every site is checked
//! against the bytes of the unmodified build (or of the same change already applied to the file)
//! before anything is written; one mismatch leaves the whole process untouched.

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, VirtualProtect};
use windows::core::PCWSTR;

const IMAGE_BASE: usize = 0x40_0000;
/// Settings minimum and maximum rows: `videoscreenresx` then `videoscreenresy`.
const MIN_RES: usize = 0xA4_6860;
const MAX_RES: usize = 0xA4_68F0;
/// `mov esi, imm32` and `cmp esi, imm32` bounding the loop over the resolution list.
const LIST_START_IMM: usize = 0x4A_1307;
const LIST_END_IMM: usize = 0x4A_133A;
/// The two `je` instructions behind the "start from the launcher" check.
const LAUNCHER_JE: [usize; 2] = [0x8C_1C64, 0x8C_1C71];
const LAUNCHER_ORIGINAL: [[u8; 6]; 2] = [[0x0F, 0x84, 0x4C, 0x02, 0x00, 0x00], [0x0F, 0x84, 0x3F, 0x02, 0x00, 0x00]];
const NOPS: [u8; 6] = [0x90; 6];

/// Bytes to write at a virtual address of the game.
type Patch = (usize, Vec<u8>);
/// Fur shell layers drawn at the highest fur detail; the fur detail callback at 0x6F4EA0 sets
/// 8 here at medium detail and leaves the value at high detail.
const FUR_SHELLS: usize = 0xBB_C7DC;
const FUR_SHELLS_GAME: u32 = 16;
/// Largest render size the settings accept with this mod.
pub const MAX_RENDER: (u32, u32) = (7680, 4320);
/// The pooled 512.0 the far shadow map's radius is loaded from; nine instructions read it.
const FAR_SHADOW_RADIUS: usize = 0xA9_9E44;
const FAR_SHADOW_RADIUS_GAME: f32 = 512.0;
/// The three `fld dword ptr [FAR_SHADOW_RADIUS]` that set the far shadow radius at 0xC054FC
/// (at start-up, at level start and in the shadow reset); the other six are unrelated math.
const FAR_SHADOW_LOADS: [usize; 3] = [0x73_49F8, 0x84_AA8C, 0x94_0EAC];
/// The far shadow radius those loads read once patched, as `f32` bits.
static FAR_SHADOW: AtomicU32 = AtomicU32::new(0);
/// The pooled 90.0 the near shadow map's radius is loaded from; six instructions read it.
const NEAR_SHADOW_RADIUS: usize = 0xA7_E764;
const NEAR_SHADOW_RADIUS_GAME: f32 = 90.0;
/// The three `fld dword ptr [NEAR_SHADOW_RADIUS]` that set the near shadow radius at 0xC054F8
/// (at start-up, at level start and in the shadow reset); the other three are unrelated.
const NEAR_SHADOW_LOADS: [usize; 3] = [0x73_49EC, 0x84_AA80, 0x94_0E96];
/// The near shadow radius those loads read once patched, as `f32` bits.
static NEAR_SHADOW: AtomicU32 = AtomicU32::new(0);
/// The far and near shadow radii the game draws with, as `f32`: the loads above set them at
/// start-up, at level start and in the shadow reset.
const FAR_SHADOW_LIVE: usize = 0xC0_54FC;
const NEAR_SHADOW_LIVE: usize = 0xC0_54F8;
/// The `call` to the game's `sqrtf` that measures a mesh's distance from the camera when
/// 0x7FBB70 picks the mesh's detail level and fade; no other code runs through it.
const DETAIL_SQRT_CALL: usize = 0x7F_BC66;
/// The game's `sqrtf`: cdecl, the argument on the stack, the result in `st(0)`.
const SQRTF: usize = 0x40_58B0;
/// What the distance `detail_sqrt` returns is divided by, as `f32` bits.
static DETAIL: AtomicU32 = AtomicU32::new(0);
/// `lea eax, [esp+0x2c]; push eax` in the name-label positioner (0x6BCD40): it pushes the
/// address of the label's position (x, y) for the user interface's set-position call at
/// 0x6BD126. The positioner converts x from render pixels to the interface's 1280x720 units but
/// leaves y in render pixels, so labels sit lower the larger the render size.
const LABEL_POSITION_PUSH: usize = 0x6B_D120;
const LABEL_POSITION_PUSH_GAME: [u8; 5] = [0x8D, 0x44, 0x24, 0x2C, 0x50];
/// The game's render height, an `i32`, and the pooled 720.0 the positioner divides it into.
const RENDER_HEIGHT: usize = 0xC2_B820;
const INTERFACE_HEIGHT: usize = 0xA9_0820;
/// `fild qword ptr [COUNTER_FREQUENCY]; fdivp st(1), st` in the game's frame timer (0x853BE0),
/// run once a frame: it divides the counter ticks since the last frame by the counter frequency,
/// and the `fst dword ptr [FRAME_SECONDS]` after it keeps the seconds. The frame limiter, the
/// 83 ms cap and the count of 60 Hz steps the game runs this frame all start from that value.
/// The flags still hold the limiter-flag compare the `je` after the store reads.
const FRAME_DIVIDE: usize = 0x85_3C94;
const FRAME_DIVIDE_GAME: [u8; 8] = [0xDF, 0x2D, 0x70, 0x92, 0xF9, 0x00, 0xDE, 0xF9];
const COUNTER_FREQUENCY: usize = 0xF9_9270;
const FRAME_SECONDS_STORE: [u8; 6] = [0xD9, 0x15, 0xE8, 0x3A, 0xBD, 0x00];
/// The game's shared random state: about 350 places step it as `state * 1664525 + 1013904223`,
/// and 0x418910 returns its address.
pub const RANDOM_STATE: usize = 0xC0_54F4;
/// Whether the frame timer reports 1/60 s instead of the time that has passed. While it does, the
/// frame timer also sets RANDOM_STATE from the frame's number, so a draw that comes on a different
/// frame in another run (an object streamed in later) moves the numbers of that frame only.
static FIXED_FRAME: AtomicBool = AtomicBool::new(false);
static FIXED_FRAME_SECONDS: f32 = 1.0 / 60.0;
/// Frames the frame timer has measured since test mode took it over.
static FRAMES_TIMED: AtomicU32 = AtomicU32::new(0);

// Called in place of LABEL_POSITION_PUSH: multiplies the label's y (at the game's esp+0x30, here
// esp+0x34 above the return address) by 720 / render height, then pushes the position's address
// as the game would and returns there. The FPU stack is empty at that point on every path.
core::arch::global_asm!(
    ".globl _vphd_label_y_entry",
    "_vphd_label_y_entry:",
    "fild dword ptr [{height}]",
    "fdivr dword ptr [{interface}]",
    "fmul dword ptr [esp + 0x34]",
    "fstp dword ptr [esp + 0x34]",
    "lea eax, [esp + 0x30]",
    "xchg eax, dword ptr [esp]",
    "jmp eax",
    height = const RENDER_HEIGHT,
    interface = const INTERFACE_HEIGHT,
);

// Called in place of FRAME_DIVIDE: divides as the game does, counts the frame, and while
// FIXED_FRAME is set replaces the quotient with 1/60 s and sets RANDOM_STATE to the frame count
// times 0x9E3779B1 plus 0x7F4A7C15. The flags and eax are saved across, and the FPU stack holds
// the one value the game's division leaves. `.byte 0xDE, 0xF9` is the game's own
// `fdivp st(1), st`, written as bytes because assemblers disagree on that mnemonic's direction.
core::arch::global_asm!(
    ".globl _vphd_frame_seconds_entry",
    "_vphd_frame_seconds_entry:",
    "fild qword ptr [{frequency}]",
    ".byte 0xDE, 0xF9",
    "pushfd",
    "lock inc dword ptr [{count}]",
    "cmp byte ptr [{fixed}], 0",
    "je 2f",
    "fstp st(0)",
    "fld dword ptr [{step}]",
    "push eax",
    "mov eax, dword ptr [{count}]",
    "imul eax, eax, -1640531535",
    "add eax, 0x7F4A7C15",
    "mov dword ptr [{random}], eax",
    "pop eax",
    "2:",
    "popfd",
    "ret",
    frequency = const COUNTER_FREQUENCY,
    count = sym FRAMES_TIMED,
    fixed = sym FIXED_FRAME,
    step = sym FIXED_FRAME_SECONDS,
    random = const RANDOM_STATE,
);

unsafe extern "C" {
    fn vphd_label_y_entry();
    fn vphd_frame_seconds_entry();
}

/// Routes the game's frame timer through `vphd_frame_seconds_entry`, for test mode; frames keep
/// the time that has passed until a script turns `fixed_clock` on.
pub fn take_over_frame_timer() -> Result<String, String> {
    let divide: [u8; 8] = bytes_at(FRAME_DIVIDE);
    let store: [u8; 6] = bytes_at(FRAME_DIVIDE + 8);
    if divide != FRAME_DIVIDE_GAME || store != FRAME_SECONDS_STORE {
        return Err(format!("the frame timer's division at {FRAME_DIVIDE:#x} reads {divide:02x?} {store:02x?}"));
    }
    let mut call = vec![0xE8];
    call.extend(call_operand(FRAME_DIVIDE, vphd_frame_seconds_entry as *const () as usize));
    call.extend([0x90; 3]);
    write(FRAME_DIVIDE, &call)?;
    Ok(format!("the game's frame timer (division at {FRAME_DIVIDE:#x}) runs through the renderer, at the time that has passed until fixed_clock is set"))
}

/// Frames the game's frame timer has measured since `take_over_frame_timer`.
pub fn frames_timed() -> u32 {
    FRAMES_TIMED.load(Ordering::Relaxed)
}

/// Whether a script has set `fixed_clock`, so every frame is timed at 1/60 s.
pub fn fixed_clock() -> bool {
    FIXED_FRAME.load(Ordering::Acquire)
}

/// The camera distance a mesh's detail level and fade are chosen from, divided by the detail
/// distance setting, so every switch to fewer triangles, fade and cut-off lies that many times
/// farther out.
extern "C" fn detail_sqrt(squared: f32) -> f32 {
    squared.sqrt() / f32::from_bits(DETAIL.load(Ordering::Acquire))
}

/// Every common 4:3, 5:4, 16:10 and 16:9 mode up to 3840 wide, in the layout the game reads:
/// width, height pairs walked from the first to one past the last.
static RESOLUTIONS: [[u32; 2]; 28] = [
    [800, 600], [1024, 768], [1152, 720], [1152, 864], [1280, 720], [1280, 800], [1280, 960], [1280, 1024],
    [1360, 768], [1366, 768], [1400, 1050], [1440, 900], [1440, 1080], [1600, 900], [1600, 1200], [1680, 1050],
    [1920, 1080], [1920, 1200], [1920, 1440], [2048, 1536], [2560, 1440], [2560, 1600], [2560, 1920], [2880, 1800],
    [2880, 2160], [3200, 1800], [3840, 2160], [3840, 2400],
];

fn u32_at(va: usize) -> u32 {
    unsafe { (va as *const u32).read_unaligned() }
}

fn bytes_at<const N: usize>(va: usize) -> [u8; N] {
    unsafe { (va as *const [u8; N]).read_unaligned() }
}

/// Writes `data` at `va`, lifting the page protection for the write.
pub(crate) fn write(va: usize, data: &[u8]) -> Result<(), String> {
    let mut old = PAGE_PROTECTION_FLAGS(0);
    unsafe { VirtualProtect(va as *const c_void, data.len(), PAGE_EXECUTE_READWRITE, &mut old) }
        .map_err(|e| format!("VirtualProtect at {va:#x} failed: {e}"))?;
    unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), va as *mut u8, data.len()) };
    let mut restored = PAGE_PROTECTION_FLAGS(0);
    unsafe { VirtualProtect(va as *const c_void, data.len(), old, &mut restored) }
        .map_err(|e| format!("restoring protection at {va:#x} failed: {e}"))
}

fn desktop_size() -> Option<(u32, u32)> {
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    if unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool() {
        Some((mode.dmPelsWidth, mode.dmPelsHeight))
    } else {
        None
    }
}

/// The largest render size the game's settings accept once resolutions are unlocked. With
/// supersampling off it is the desktop size (or `MAX_RENDER`, when smaller or when the desktop
/// cannot be read), so the game clamps a larger size it saved while supersampling was on back to
/// the screen; with supersampling on it is `MAX_RENDER`, and the forced size bounds it.
fn render_limit(supersample: u32, desktop: Option<(u32, u32)>) -> (u32, u32) {
    match (supersample, desktop) {
        (1, Some((w, h))) => (w.min(MAX_RENDER.0), h.min(MAX_RENDER.1)),
        _ => MAX_RENDER,
    }
}

/// Why this process is not the supported game build, or `None` when every site checks out.
fn unsupported() -> Option<String> {
    let base = match unsafe { GetModuleHandleW(None) } {
        Ok(m) => m.0 as usize,
        Err(e) => return Some(format!("GetModuleHandleW(None) failed: {e}")),
    };
    if base != IMAGE_BASE {
        return Some(format!("executable loaded at {base:#x}, not {IMAGE_BASE:#x}"));
    }
    let mut name = [0u16; 512];
    let n = unsafe { GetModuleFileNameW(None, &mut name) } as usize;
    let exe = String::from_utf16_lossy(&name[..n]);
    if !exe.to_ascii_lowercase().ends_with("\\viva pinata.exe") {
        return Some(format!("{exe} is not Viva Pinata.exe"));
    }
    let max = (u32_at(MAX_RES), u32_at(MAX_RES + 4));
    if max != (1920, 1200) && max != MAX_RENDER {
        return Some(format!("render-size maximum reads {max:?}"));
    }
    let start = u32_at(LIST_START_IMM);
    if start != 0x9E_54A0 && start != 0xAB_2380 {
        return Some(format!("resolution list start reads {start:#x}"));
    }
    let end = u32_at(LIST_END_IMM);
    if end != 0x9E_54F0 && end != 0xAB_2460 {
        return Some(format!("resolution list end reads {end:#x}"));
    }
    for (i, va) in LAUNCHER_JE.into_iter().enumerate() {
        let b: [u8; 6] = bytes_at(va);
        if b != LAUNCHER_ORIGINAL[i] && b != NOPS {
            return Some(format!("launcher check at {va:#x} reads {b:02x?}"));
        }
    }
    if u32_at(FAR_SHADOW_RADIUS) != FAR_SHADOW_RADIUS_GAME.to_bits() {
        return Some(format!("far shadow radius at {FAR_SHADOW_RADIUS:#x} reads {:#x}", u32_at(FAR_SHADOW_RADIUS)));
    }
    for va in FAR_SHADOW_LOADS {
        let b: [u8; 6] = bytes_at(va);
        if b[..2] != [0xD9, 0x05] || u32_at(va + 2) as usize != FAR_SHADOW_RADIUS {
            return Some(format!("far shadow radius load at {va:#x} reads {b:02x?}"));
        }
    }
    if u32_at(NEAR_SHADOW_RADIUS) != NEAR_SHADOW_RADIUS_GAME.to_bits() {
        return Some(format!("near shadow radius at {NEAR_SHADOW_RADIUS:#x} reads {:#x}", u32_at(NEAR_SHADOW_RADIUS)));
    }
    for va in NEAR_SHADOW_LOADS {
        let b: [u8; 6] = bytes_at(va);
        if b[..2] != [0xD9, 0x05] || u32_at(va + 2) as usize != NEAR_SHADOW_RADIUS {
            return Some(format!("near shadow radius load at {va:#x} reads {b:02x?}"));
        }
    }
    let call: [u8; 5] = bytes_at(DETAIL_SQRT_CALL);
    if call_target(DETAIL_SQRT_CALL, call) != Some(SQRTF) {
        return Some(format!("detail distance call at {DETAIL_SQRT_CALL:#x} reads {call:02x?}"));
    }
    let push: [u8; 5] = bytes_at(LABEL_POSITION_PUSH);
    if push != LABEL_POSITION_PUSH_GAME {
        return Some(format!("name-label position push at {LABEL_POSITION_PUSH:#x} reads {push:02x?}"));
    }
    if u32_at(INTERFACE_HEIGHT) != 720.0f32.to_bits() {
        return Some(format!("interface height at {INTERFACE_HEIGHT:#x} reads {:#x}", u32_at(INTERFACE_HEIGHT)));
    }
    None
}

/// Where the five bytes `call`, sitting at `site`, call to; `None` unless they are a
/// `call rel32`.
fn call_target(site: usize, call: [u8; 5]) -> Option<usize> {
    let rel = i32::from_le_bytes([call[1], call[2], call[3], call[4]]);
    (call[0] == 0xE8).then(|| (site + 5).wrapping_add_signed(rel as isize))
}

/// The operand that makes a `call rel32` at `site` call `target`.
fn call_operand(site: usize, target: usize) -> [u8; 4] {
    (target.wrapping_sub(site + 5) as u32).to_le_bytes()
}

/// Changes a setting while the game runs, for test scripts, and says what changed.
/// `detail_distance` (1 to 16) needs its patch in place, which a value above 1 in `vphd.ini`
/// puts there at start; it holds from the next frame. `shadow_distance` and
/// `shadow_near_distance` (1 to 4) set the radius the game draws with now; a later level start
/// or shadow reset reloads the radius `vphd.ini` gave. `fixed_clock` (0 or 1) needs the frame
/// timer taken over, as test mode does at start; 1 times every frame at 1/60 s.
pub fn live(name: &str, value: f32) -> Result<String, String> {
    match name {
        "detail_distance" => {
            if !(1.0..=16.0).contains(&value) {
                return Err(format!("detail_distance must be 1 to 16, not {value}"));
            }
            let target = detail_sqrt as extern "C" fn(f32) -> f32 as usize;
            if call_target(DETAIL_SQRT_CALL, bytes_at(DETAIL_SQRT_CALL)) != Some(target) {
                return Err("the detail distance patch is not in place: vphd.ini started the game with detail_distance 1".into());
            }
            DETAIL.store(value.to_bits(), Ordering::Release);
            Ok(format!("models keep their detail {value}x as far"))
        }
        "shadow_distance" | "shadow_near_distance" => {
            if !(1.0..=4.0).contains(&value) {
                return Err(format!("{name} must be 1 to 4, not {value}"));
            }
            let (at, game, which) = if name == "shadow_distance" {
                (FAR_SHADOW_LIVE, FAR_SHADOW_RADIUS_GAME, "far")
            } else {
                (NEAR_SHADOW_LIVE, NEAR_SHADOW_RADIUS_GAME, "sharp")
            };
            let radius = game * value;
            let was = f32::from_bits(u32_at(at));
            write(at, &radius.to_le_bytes())?;
            Ok(format!("{which} shadows are drawn to {radius} (they were drawn to {was})"))
        }
        "fixed_clock" => {
            let entry = vphd_frame_seconds_entry as *const () as usize;
            if call_target(FRAME_DIVIDE, bytes_at(FRAME_DIVIDE)) != Some(entry) {
                return Err("fixed_clock needs the game's frame timer taken over, which test mode does at start".into());
            }
            let fixed = value != 0.0;
            FIXED_FRAME.store(fixed, Ordering::Release);
            let frames = frames_timed();
            Ok(if fixed {
                format!("every frame is timed at 1/60 s (16.667 ms), whatever time has passed, so the game runs one 60 Hz step a frame, and the game's random state at {RANDOM_STATE:#x} is set from each frame's number; {frames} frames timed so far")
            } else {
                format!("every frame is timed at the time that has passed, as in the game; {frames} frames timed so far")
            })
        }
        other => Err(format!("{other} cannot change while the game runs")),
    }
}

/// Applies the configured changes to the running game.
pub fn apply() {
    let c = crate::config::get();
    if let Some(why) = unsupported() {
        crate::log::line(&format!("game patches skipped: {why}"));
        return;
    }
    let mut steps: Vec<(String, Vec<Patch>)> = Vec::new();
    if c.fur_shells != FUR_SHELLS_GAME && u32_at(FUR_SHELLS) == FUR_SHELLS_GAME {
        steps.push((format!("fur shells {} (game: {FUR_SHELLS_GAME})", c.fur_shells), vec![(FUR_SHELLS, c.fur_shells.to_le_bytes().to_vec())]));
    }
    if c.unlock_resolutions {
        let start = RESOLUTIONS.as_ptr() as usize as u32;
        let end = start + (RESOLUTIONS.len() * 8) as u32;
        let limit = render_limit(c.supersample, desktop_size());
        steps.push((
            format!("render-size limit {}x{}, {} menu resolutions", limit.0, limit.1, RESOLUTIONS.len()),
            vec![
                (MAX_RES, limit.0.to_le_bytes().to_vec()),
                (MAX_RES + 4, limit.1.to_le_bytes().to_vec()),
                (LIST_START_IMM, start.to_le_bytes().to_vec()),
                (LIST_END_IMM, end.to_le_bytes().to_vec()),
            ],
        ));
    }
    let mut label_call = vec![0xE8];
    label_call.extend(call_operand(LABEL_POSITION_PUSH, vphd_label_y_entry as *const () as usize));
    steps.push(("name labels placed in the interface's units, as at 720p (game: their height in render pixels)".into(), vec![(LABEL_POSITION_PUSH, label_call)]));
    if c.launcher_bypass {
        steps.push(("launcher check off".into(), LAUNCHER_JE.iter().map(|&va| (va, NOPS.to_vec())).collect()));
    }
    if c.shadow_distance > 1.0 {
        let radius = FAR_SHADOW_RADIUS_GAME * c.shadow_distance;
        FAR_SHADOW.store(radius.to_bits(), Ordering::Release);
        let operand = (FAR_SHADOW.as_ptr() as usize as u32).to_le_bytes().to_vec();
        steps.push((
            format!("far shadows are drawn to {radius} (game: {FAR_SHADOW_RADIUS_GAME})"),
            FAR_SHADOW_LOADS.iter().map(|&va| (va + 2, operand.clone())).collect(),
        ));
    }
    if c.shadow_near_distance > 1.0 {
        let radius = NEAR_SHADOW_RADIUS_GAME * c.shadow_near_distance;
        NEAR_SHADOW.store(radius.to_bits(), Ordering::Release);
        let operand = (NEAR_SHADOW.as_ptr() as usize as u32).to_le_bytes().to_vec();
        steps.push((
            format!("sharp shadows are drawn to {radius} (game: {NEAR_SHADOW_RADIUS_GAME})"),
            NEAR_SHADOW_LOADS.iter().map(|&va| (va + 2, operand.clone())).collect(),
        ));
    }
    if c.detail_distance > 1.0 {
        DETAIL.store(c.detail_distance.to_bits(), Ordering::Release);
        let target = detail_sqrt as extern "C" fn(f32) -> f32 as usize;
        steps.push((
            format!("models keep their detail {}x as far (game: 1x)", c.detail_distance),
            vec![(DETAIL_SQRT_CALL + 1, call_operand(DETAIL_SQRT_CALL, target).to_vec())],
        ));
    }
    if c.supersample > 1 {
        match desktop_size() {
            Some((w, h)) => {
                let size = ((w * c.supersample).min(MAX_RENDER.0), (h * c.supersample).min(MAX_RENDER.1));
                steps.push((
                    format!("render size forced to {}x{} ({}x the {w}x{h} desktop)", size.0, size.1, c.supersample),
                    vec![
                        (MAX_RES, size.0.to_le_bytes().to_vec()),
                        (MAX_RES + 4, size.1.to_le_bytes().to_vec()),
                        (MIN_RES, size.0.to_le_bytes().to_vec()),
                        (MIN_RES + 4, size.1.to_le_bytes().to_vec()),
                    ],
                ));
            }
            None => crate::log::line("desktop mode unreadable; supersampling not forced"),
        }
    }
    let mut done = Vec::new();
    for (name, writes) in steps {
        if let Err(e) = writes.iter().try_for_each(|(va, data)| write(*va, data)) {
            crate::log::line(&format!("game patching stopped at \"{name}\": {e}; applied before it: {}", done.join("; ")));
            return;
        }
        done.push(name);
    }
    crate::log::line(&format!("game patches applied: {}", done.join("; ")));
}

/// Asks Windows for a 1 ms timer for the rest of the game's run when `precise_timer` is on, so
/// the game's frame pacing (0x8C1B26..0x8C1BB7: `Sleep` for the rest of a 60 fps frame, then a
/// busy wait) wakes on time instead of on the next 15.6 ms tick.
pub fn request_timer() {
    if !crate::config::get().precise_timer {
        return;
    }
    match unsafe { windows::Win32::Media::timeBeginPeriod(1) } {
        0 => crate::log::line("timer resolution 1 ms granted for the game's frame pacing"),
        refused => crate::log::line(&format!("timer resolution 1 ms refused ({refused}); the game paces frames on the default timer")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_detail_call_goes_to_sqrtf() {
        assert_eq!(call_target(DETAIL_SQRT_CALL, [0xE8, 0x45, 0x9C, 0xC0, 0xFF]), Some(SQRTF));
    }

    #[test]
    fn a_rewritten_call_goes_to_its_new_target() {
        for target in [SQRTF, 0x1000_0000, 0x7FFF_0000, DETAIL_SQRT_CALL + 5] {
            let [a, b, c, d] = call_operand(DETAIL_SQRT_CALL, target);
            assert_eq!(call_target(DETAIL_SQRT_CALL, [0xE8, a, b, c, d]), Some(target));
        }
    }

    #[test]
    fn only_a_call_rel32_has_a_target() {
        assert_eq!(call_target(DETAIL_SQRT_CALL, [0xE9, 0x45, 0x9C, 0xC0, 0xFF]), None);
    }

    #[test]
    fn a_live_change_outside_its_range_or_of_another_setting_is_refused() {
        for (name, value) in [("detail_distance", 0.5), ("detail_distance", 17.0), ("shadow_distance", 4.5), ("shadow_near_distance", 0.9), ("anisotropy", 4.0)] {
            match live(name, value) {
                Err(e) => assert!(e.contains(name), "{name} {value}: {e}"),
                Ok(what) => panic!("{name} {value} was taken: {what}"),
            }
        }
    }

    #[test]
    fn with_supersampling_off_the_render_size_stops_at_the_desktop() {
        assert_eq!(render_limit(1, Some((2560, 1440))), (2560, 1440), "a saved 5120x2880 comes back to the screen");
        assert_eq!(render_limit(1, Some((10240, 4320))), (7680, 4320), "a desktop past the renderer's limit");
        assert_eq!(render_limit(1, None), MAX_RENDER, "the desktop cannot be read");
        assert_eq!(render_limit(3, Some((2560, 1440))), MAX_RENDER, "supersampling forces its own size");
    }

    #[test]
    fn the_frame_timers_division_is_the_one_the_stub_repeats() {
        let [a, b, c, d] = (COUNTER_FREQUENCY as u32).to_le_bytes();
        assert_eq!(FRAME_DIVIDE_GAME, [0xDF, 0x2D, a, b, c, d, 0xDE, 0xF9], "fild qword ptr [frequency]; fdivp st(1), st");
        assert_eq!(FRAME_SECONDS_STORE[2..], 0xBD_3AE8u32.to_le_bytes(), "the store after it keeps the seconds at 0xBD3AE8");
    }

    #[test]
    fn the_frame_timer_stub_starts_with_the_games_division_then_saves_the_flags() {
        let stub: [u8; 9] = unsafe { (vphd_frame_seconds_entry as *const [u8; 9]).read_unaligned() };
        assert_eq!(stub[..8], FRAME_DIVIDE_GAME);
        assert_eq!(stub[8], 0x9C, "pushfd");
    }

    #[test]
    fn detail_sqrt_divides_the_distance_by_the_setting() {
        DETAIL.store(4.0f32.to_bits(), Ordering::Release);
        assert_eq!(detail_sqrt(900.0), 7.5);
    }
}
