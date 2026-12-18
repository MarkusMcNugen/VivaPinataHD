//! Test mode: the game played from a script instead of by a person.
//!
//! Switched on only by the `VPHD_AUTOTEST` environment variable, which names the script; a normal
//! launch never sets it. In test mode the game makes no sound: the entry points of the system's
//! `dsound.dll` (by function and through COM) and `winmm.dll` (`waveOutOpen`, `PlaySound`) jump to
//! refusals, so no caller in the process can open a sound device however it found them. The game
//! reads a virtual Xbox 360 controller for player 1 that the script drives (players 2 to 4 read as
//! unplugged, so a real controller cannot interfere), and the script saves screenshots of what the
//! player would see. The script advances once per presented frame.
//! Screenshots go to `VPHD_AUTOTEST_OUT`, else `%LOCALAPPDATA%\VivaPinataHD\autotest`.
//!
//! Script lines, a `;` starting a comment:
//! - `wait <frames>`
//! - `pad <frames> [a b x y start back lb rb ls rs up down left right] [lx= ly= rx= ry= lt= rt=]
//!   [every=<frames> name=<prefix>]`: presses the listed buttons and sets the sticks (-1 to 1) and
//!   triggers (0 to 1) for that many frames, then lets go. With `every` and `name` it also saves
//!   `<prefix>_<n>.png` every that many frames.
//! - `shot <name>`: saves the frame about to be shown as `<name>.png`; `{frame}` in a screenshot
//!   name becomes the frame number. The game waits only while the picture is copied; the PNG is
//!   encoded on another thread, and the game ends only once every picture is written.
//! - `dump <name>`: writes the calls of that same frame to `<name>.tsv` beside the screenshots,
//!   every call in the order the game made it with each draw's shader constants (needs
//!   `trace = 1`); `{frame}` as for `shot`.
//! - `vbdump <primitives> <vertices> <stride> <name>`: the next indexed draw with that primitive
//!   count, vertex count and stride writes its whole vertex buffer to `<name>.bin` and its own
//!   indices, as u32 vertex numbers in that buffer, to `<name>.idx` (needs `trace = 1`). Each
//!   request waits for its own draw; the log lists those still waiting when the game ends.
//! - `set <setting> <value>`: changes `detail_distance`, `shadow_distance` or
//!   `shadow_near_distance` while the game runs, for pictures of the same view before and after;
//!   `set render_sleep 0` turns the render thread's sleeps of 2 ms or more into a yield and
//!   `set render_sleep 1` lets them sleep again, to measure the frame rate without them;
//!   `set hd_textures 0` draws the game's own textures where HD files replaced them and
//!   `set hd_textures 1` the HD ones again, for pictures of the same view both ways;
//!   `set soft_shadows 0` draws the game's own shadowed pixel shaders where softened ones replaced
//!   them and `set soft_shadows 1` the softened ones again;
//!   `set reduce_in_steps 0` reduces the supersampled frame to the back buffer in one pass and
//!   `set reduce_in_steps 1` through its reduction steps again;
//!   `set effects 0` leaves the bundled ReShade's effects out of the frames the renderer shows and
//!   photographs and `set effects 1` draws them before the interface again, for pictures of one
//!   moment with and without them;
//!   `set fixed_clock 1` times every frame at exactly 1/60 s, so the game runs one 60 Hz step of
//!   its camera, characters and everything else it moves per frame and a script moves the camera
//!   alike in every run however fast frames come, and `set fixed_clock 0` times frames by the
//!   time that has passed again. While it is on, the script's frames are the frames the game
//!   times rather than the frames it shows, so a step lands on the same game frame in every run
//!   even when a loading screen shows more frames in one run than another. The game code that
//!   keeps its own time beside the frame timer (a second frame timer, a stopwatch and an expiry
//!   list) then reads clocks that advance 1/60 s per timed frame too, and each frame starts the
//!   game's shared random state from the frame's number, so a draw that lands on another frame
//!   in another run (an object that streamed in later) moves that frame's numbers only. Test mode
//!   takes over the game's frame timer at start; the frame reports count the frames it timed.
//! - `until_draws <count> <frames>`: waits for a frame with at least `count` draw calls; after
//!   `frames` frames without one the game ends with exit code 2.
//! - `repeat <times>` ... `end`
//! - `log <text>`
//! - `lose_device`: the next `Present` reports the device lost, and `TestCooperativeLevel` keeps
//!   reporting it until the game calls `Reset`, as when another program takes the screen.
//! - `clock_report`: logs every place in the game's code that called `QueryPerformanceCounter`,
//!   `GetTickCount` or `rand` since the last report, with its number of calls, most first, and
//!   starts the counts again.
//! - `cursor <x> <y>`: puts a virtual mouse cursor at that pixel of the output picture (the
//!   screenshots' coordinates); `GetCursorPos` reports it to the game from then on and the game's
//!   window gets a mouse move there. The real cursor does not move.
//! - `click` and `rclick`: a left or right click at the virtual cursor, posted to the game's window
//!   as button down and, three frames later, button up.
//! - `rdrag <dx> <dy> <frames>`: holds the right button and moves the virtual cursor by that many
//!   pixels over that many frames, as window messages and as motion in the DirectInput mouse
//!   state the game polls.
//! - `wheel <notches> <frames>`: turns the mouse wheel that many notches over that many frames,
//!   positive away from the player, as wheel motion in the DirectInput mouse state and as a
//!   wheel message at the virtual cursor for each notch.
//! - `quit`: ends the game with exit code 0.
//!
//! The game ends with exit code 3 when it cannot be silenced or given the controller, and 4 when
//! the script cannot be read.

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use windows::Win32::Graphics::Direct3D9::{
    D3DFMT_A8R8G8B8, D3DFMT_X8R8G8B8, D3DLOCK_READONLY, D3DLOCKED_RECT, D3DPOOL_SYSTEMMEM, D3DSURFACE_DESC, IDirect3DDevice9,
    IDirect3DSurface9,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId, TerminateProcess};
use windows::core::{HRESULT, Interface, PCSTR, PCWSTR, w};

use crate::hook::Import;

/// A controller state as `XINPUT_GAMEPAD` holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    lx: i16,
    ly: i16,
    rx: i16,
    ry: i16,
}

impl Pad {
    const NEUTRAL: Pad = Pad { buttons: 0, left_trigger: 0, right_trigger: 0, lx: 0, ly: 0, rx: 0, ry: 0 };
}

/// `XINPUT_STATE`.
#[repr(C)]
struct XInputState {
    packet: u32,
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    lx: i16,
    ly: i16,
    rx: i16,
    ry: i16,
}

const BUTTONS: [(&str, u16); 14] = [
    ("up", 0x0001),
    ("down", 0x0002),
    ("left", 0x0004),
    ("right", 0x0008),
    ("start", 0x0010),
    ("back", 0x0020),
    ("ls", 0x0040),
    ("rs", 0x0080),
    ("lb", 0x0100),
    ("rb", 0x0200),
    ("a", 0x1000),
    ("b", 0x2000),
    ("x", 0x4000),
    ("y", 0x8000),
];

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Wait(u32),
    Pad { frames: u32, pad: Pad, every: u32, name: String },
    Shot(String),
    UntilDraws { count: u32, frames: u32 },
    Log(String),
    LoseDevice,
    ClockReport,
    Cursor { x: i32, y: i32 },
    Click { right: bool },
    Drag { dx: i32, dy: i32, frames: u32 },
    Wheel { notches: i32, frames: u32 },
    Dump(String),
    /// Log every address in the game's data section holding the number, as a `u32` and as an
    /// `f32`.
    Find(u32),
    /// Log every address in writable memory where two adjacent `f32`s are within the tolerance of
    /// the two numbers.
    FindFloats { x: f32, y: f32, tolerance: f32 },
    /// Put a breakpoint of the kind on each address the last `findf` found (the processor's four
    /// at most), logging every hit until `unwatch`.
    WatchFound(crate::watch::Kind),
    /// Put a breakpoint of the kind on each of up to four addresses given in hexadecimal.
    Watch(Vec<usize>, crate::watch::Kind),
    Unwatch,
    Set { name: String, value: f32 },
    VertexBuffer { primitives: u32, vertices: u32, stride: u32, name: String },
    Quit,
}

/// How much of `total` a movement spread evenly over `frames` frames has made by frame `step`.
fn part(total: i32, step: u32, frames: u32) -> i32 {
    (total as i64 * step.min(frames) as i64 / frames.max(1) as i64) as i32
}

/// The share of `total` that falls on frame `step` of `frames`; the shares of frames 1 to
/// `frames` add up to `total`.
fn share(total: i32, step: u32, frames: u32) -> i32 {
    if step == 0 { 0 } else { part(total, step, frames) - part(total, step - 1, frames) }
}

/// One notch of a mouse wheel in DirectInput's units.
const WHEEL_DELTA: i32 = 120;

fn signed(args: &[&str], i: usize, line: usize) -> Result<i32, String> {
    let Some(text) = args.get(i) else { return Err(format!("line {line}: argument {} missing", i + 1)) };
    text.parse().map_err(|e| format!("line {line}: \"{text}\" is not a whole number: {e}"))
}

/// Moves the virtual cursor to `(x, y)` without posting anything.
fn place_cursor(x: i32, y: i32) {
    CURSOR.store((x as u32 as u64) << 32 | y as u32 as u64, Ordering::Release);
    CURSOR_SET.store(true, Ordering::Release);
}

/// The virtual cursor in the output picture's pixels (the screenshots' coordinates), packed as
/// x in the high and y in the low 32 bits; `CURSOR_SET` says whether a script placed it.
static CURSOR: AtomicU64 = AtomicU64::new(0);
static CURSOR_SET: AtomicBool = AtomicBool::new(false);

/// Where the script put the virtual cursor, which `GetCursorPos` reports in test mode.
pub fn virtual_cursor() -> Option<(i32, i32)> {
    if !active() || !CURSOR_SET.load(Ordering::Acquire) {
        return None;
    }
    let packed = CURSOR.load(Ordering::Acquire);
    Some(((packed >> 32) as u32 as i32, packed as u32 as i32))
}

/// Posts a mouse message at the virtual cursor to the game's window, as the window would receive
/// it from a real mouse: client coordinates of the output picture.
fn post_mouse(message: u32, buttons: usize) -> Result<(), String> {
    let Some(window) = crate::input::game_window() else { return Err("the game's window is not known yet".into()) };
    let Some((x, y)) = virtual_cursor() else { return Err("no virtual cursor".into()) };
    let at = ((y as i16 as u16 as u32) << 16 | (x as i16 as u16 as u32)) as i32 as isize;
    unsafe { PostMessageW(Some(window), message, WPARAM(buttons), LPARAM(at)) }.map_err(|e| format!("PostMessageW {message:#x}: {e}"))
}

const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MOUSEWHEEL: u32 = 0x020A;
const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
/// Frames a scripted click holds the button down.
const CLICK_FRAMES: u32 = 3;

/// A script being played.
struct Run {
    steps: Vec<Step>,
    index: usize,
    /// Frames the current step has run.
    elapsed: u32,
    frame: u64,
    out: PathBuf,
    /// Where the virtual cursor was when the current right drag began.
    drag_from: Option<(i32, i32)>,
    /// When the last heartbeat was logged.
    beat: Option<std::time::Instant>,
    /// Frames the game had timed at the last `Present`.
    timed_seen: u32,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static RUN: Mutex<Option<Run>> = Mutex::new(None);
static PAD: Mutex<Pad> = Mutex::new(Pad::NEUTRAL);
static PACKET: AtomicU32 = AtomicU32::new(1);
static DRAWS: AtomicU32 = AtomicU32::new(0);
/// Where a scripted device loss stands: `LOSS_NONE`, `LOSS_NEXT_PRESENT` (the next `Present`
/// reports the device lost) or `LOSS_REPORTED` (lost until the game calls `Reset`).
static DEVICE_LOSS: AtomicU32 = AtomicU32::new(LOSS_NONE);
const LOSS_NONE: u32 = 0;
const LOSS_NEXT_PRESENT: u32 = 1;
const LOSS_REPORTED: u32 = 2;
static BINK_REFUSED: AtomicBool = AtomicBool::new(false);

const ERROR_SUCCESS: u32 = 0;
const ERROR_BAD_ARGUMENTS: u32 = 160;
const ERROR_DEVICE_NOT_CONNECTED: u32 = 1167;
const DSERR_NODRIVER: HRESULT = HRESULT(0x8878_0078_u32 as i32);
const CLASS_E_CLASSNOTAVAILABLE: HRESULT = HRESULT(0x8004_0111_u32 as i32);
const MMSYSERR_NODRIVER: u32 = 6;
const D3DXIFF_PNG: u32 = 3;

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    match m.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Whether a script is playing the game.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

/// Counts one draw call toward the current frame.
pub fn count_draw() {
    DRAWS.fetch_add(1, Ordering::Relaxed);
}

/// Time spent in the real `Present` since the last heartbeat, in nanoseconds.
static PRESENT_NANOS: AtomicU64 = AtomicU64::new(0);
/// The thread that calls `Present`, recorded each frame.
static RENDER_THREAD: AtomicU32 = AtomicU32::new(0);
/// Milliseconds the render thread asked `Sleep` and `SleepEx` for since the last heartbeat, and
/// in how many calls; and how many calls other threads made.
static SLEEP_RENDER_MS: AtomicU64 = AtomicU64::new(0);
static SLEEP_RENDER_CALLS: AtomicU32 = AtomicU32::new(0);
static SLEEP_OTHER_CALLS: AtomicU32 = AtomicU32::new(0);
static O_SLEEP: AtomicUsize = AtomicUsize::new(0);
static O_SLEEP_EX: AtomicUsize = AtomicUsize::new(0);
/// The game's frame limiter (0x853C6D): enabled when the flag is nonzero, aiming at the target
/// frame rate; the frame time it hands the game, in seconds.
const LIMITER_FLAG: usize = 0xBD_3B08;
const LIMITER_TARGET: usize = 0xBD_3B0C;
const FRAME_SECONDS: usize = 0xBD_3AE8;

/// Set by a script's `set render_sleep 0`: the render thread's sleeps of 2 ms or more become a
/// yield (`Sleep(0)`), to measure the frame rate without the game's per-frame sleep.
static SKIP_RENDER_SLEEP: AtomicBool = AtomicBool::new(false);
/// Render-thread sleeps turned into a yield since the last heartbeat.
static SLEEP_SKIPPED: AtomicU32 = AtomicU32::new(0);

/// Counts a sleep and returns the milliseconds to sleep for.
fn note_sleep(ms: u32) -> u32 {
    if unsafe { GetCurrentThreadId() } != RENDER_THREAD.load(Ordering::Acquire) {
        SLEEP_OTHER_CALLS.fetch_add(1, Ordering::Relaxed);
        return ms;
    }
    SLEEP_RENDER_MS.fetch_add(u64::from(ms), Ordering::Relaxed);
    SLEEP_RENDER_CALLS.fetch_add(1, Ordering::Relaxed);
    if ms >= 2 && SKIP_RENDER_SLEEP.load(Ordering::Acquire) {
        SLEEP_SKIPPED.fetch_add(1, Ordering::Relaxed);
        return 0;
    }
    ms
}

/// Where the render thread's sleeps return to (the instruction after each call), with how many
/// calls and milliseconds each made; sleeps from callers beyond the table count in the overflow.
const CALLER_SLOTS: usize = 16;
static SLEEP_CALLER: [AtomicUsize; CALLER_SLOTS] = [const { AtomicUsize::new(0) }; CALLER_SLOTS];
static SLEEP_CALLER_CALLS: [AtomicU32; CALLER_SLOTS] = [const { AtomicU32::new(0) }; CALLER_SLOTS];
static SLEEP_CALLER_MS: [AtomicU64; CALLER_SLOTS] = [const { AtomicU64::new(0) }; CALLER_SLOTS];
static SLEEP_CALLER_OVERFLOW: AtomicU32 = AtomicU32::new(0);

/// Counts a sleep the game asked for from `caller` and returns the milliseconds to sleep for.
extern "system" fn note_sleep_from(ms: u32, caller: usize) -> u32 {
    if unsafe { GetCurrentThreadId() } == RENDER_THREAD.load(Ordering::Acquire) {
        let slot = (0..CALLER_SLOTS).find(|&i| match SLEEP_CALLER[i].compare_exchange(0, caller, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => true,
            Err(held) => held == caller,
        });
        match slot {
            Some(i) => {
                SLEEP_CALLER_CALLS[i].fetch_add(1, Ordering::Relaxed);
                SLEEP_CALLER_MS[i].fetch_add(u64::from(ms), Ordering::Relaxed);
            }
            None => {
                SLEEP_CALLER_OVERFLOW.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    note_sleep(ms)
}

/// The render thread's sleep callers so far, as text.
fn sleep_callers() -> String {
    let mut listed: Vec<String> = (0..CALLER_SLOTS)
        .filter_map(|i| match SLEEP_CALLER[i].load(Ordering::Acquire) {
            0 => None,
            caller => {
                let calls = SLEEP_CALLER_CALLS[i].load(Ordering::Relaxed);
                let ms = SLEEP_CALLER_MS[i].load(Ordering::Relaxed);
                Some(format!("{caller:#x} {calls} calls {:.1} ms each", ms as f64 / f64::from(calls.max(1))))
            }
        })
        .collect();
    listed.push(format!("{} beyond the table", SLEEP_CALLER_OVERFLOW.load(Ordering::Relaxed)));
    listed.join(", ")
}

/// `Sleep` and `SleepEx` as the game's imports reach them: the return address and the
/// milliseconds go to `note_sleep_from`, whose return value replaces the milliseconds before the jump
/// to the real function with the caller's frame untouched.
#[unsafe(naked)]
unsafe extern "system" fn sleep() {
    core::arch::naked_asm!(
        "mov eax, [esp]",
        "push eax",
        "push dword ptr [esp + 8]",
        "call {note}",
        "mov [esp + 4], eax",
        "jmp dword ptr [{real}]",
        note = sym note_sleep_from,
        real = sym O_SLEEP,
    )
}

#[unsafe(naked)]
unsafe extern "system" fn sleep_ex() {
    core::arch::naked_asm!(
        "mov eax, [esp]",
        "push eax",
        "push dword ptr [esp + 8]",
        "call {note}",
        "mov [esp + 4], eax",
        "jmp dword ptr [{real}]",
        note = sym note_sleep_from,
        real = sym O_SLEEP_EX,
    )
}

/// The game's code that calls `QueryPerformanceCounter`, `GetTickCount` or `rand` through its
/// imports: each return address (with `TICK_CALLER` set for `GetTickCount`, `RAND_CALLER` for
/// `rand`) and its calls since the last `clock_report`. A caller that finds every slot taken
/// counts in the overflow.
const CLOCK_SLOTS: usize = 512;
const TICK_CALLER: usize = 0x8000_0000;
static CLOCK_CALLER: [AtomicUsize; CLOCK_SLOTS] = [const { AtomicUsize::new(0) }; CLOCK_SLOTS];
static CLOCK_CALLS: [AtomicU32; CLOCK_SLOTS] = [const { AtomicU32::new(0) }; CLOCK_SLOTS];
static CLOCK_OVERFLOW: AtomicU32 = AtomicU32::new(0);
static O_QPC: AtomicUsize = AtomicUsize::new(0);
static O_TICK: AtomicUsize = AtomicUsize::new(0);

/// Counts one clock call from `caller`, in the slot its address hashes to or the next free one.
extern "C" fn note_clock(caller: usize) {
    let start = (caller as u32).wrapping_mul(0x9E37_79B1) as usize >> 23;
    for probe in 0..CLOCK_SLOTS {
        let i = (start + probe) & (CLOCK_SLOTS - 1);
        let held = match CLOCK_CALLER[i].compare_exchange(0, caller, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => caller,
            Err(held) => held,
        };
        if held == caller {
            CLOCK_CALLS[i].fetch_add(1, Ordering::Relaxed);
            return;
        }
    }
    CLOCK_OVERFLOW.fetch_add(1, Ordering::Relaxed);
}

/// The game code whose clock readings follow the game's frames while `fixed_clock` is on, by
/// return address: the timer at 0x48CB10, which measures its own frame time every frame and hands
/// it to 0x48E5D0; the stopwatch at 0x673F40..0x674010 (elapsed ticks, elapsed seconds, start)
/// that the code at 0x64CE4A..0x6556CA reads; and the expiry list at 0x607D95. Every other caller,
/// the render thread's pacing loop among them, reads the real clocks.
const FRAME_FOLLOWING_COUNTER: [usize; 4] = [0x48_CB32, 0x67_3F71, 0x67_3FB1, 0x67_4004];
const FRAME_FOLLOWING_TICK: [usize; 1] = [0x60_7DA6];
/// The real counter, counter frequency, tick count and frames timed when `fixed_clock` was set:
/// a frame-following reading is these plus the frames timed since, at 1/60 s each.
static FOLLOW_COUNTER: AtomicU64 = AtomicU64::new(0);
static FOLLOW_FREQUENCY: AtomicU64 = AtomicU64::new(0);
static FOLLOW_TICK: AtomicU32 = AtomicU32::new(0);
static FOLLOW_FRAMES: AtomicU32 = AtomicU32::new(0);

/// Starts the frame-following clocks from the real ones now.
fn start_following_clocks() -> Result<(), String> {
    let (mut counter, mut frequency) = (0i64, 0i64);
    unsafe { windows::Win32::System::Performance::QueryPerformanceCounter(&mut counter) }.map_err(|e| format!("QueryPerformanceCounter: {e}"))?;
    unsafe { windows::Win32::System::Performance::QueryPerformanceFrequency(&mut frequency) }.map_err(|e| format!("QueryPerformanceFrequency: {e}"))?;
    FOLLOW_COUNTER.store(counter as u64, Ordering::Release);
    FOLLOW_FREQUENCY.store(frequency as u64, Ordering::Release);
    FOLLOW_TICK.store(unsafe { windows::Win32::System::SystemInformation::GetTickCount() }, Ordering::Release);
    FOLLOW_FRAMES.store(crate::patch::frames_timed(), Ordering::Release);
    Ok(())
}

/// Frames timed since the frame-following clocks started.
fn followed_frames() -> u64 {
    u64::from(crate::patch::frames_timed().wrapping_sub(FOLLOW_FRAMES.load(Ordering::Acquire)))
}

/// `QueryPerformanceCounter` for a caller at `caller`: counted, and a frame-following reading
/// while `fixed_clock` is on and the caller is listed, else the real counter.
extern "C" fn counter_for(caller: usize, out: *mut i64) -> i32 {
    note_clock(caller);
    if crate::patch::fixed_clock() && FRAME_FOLLOWING_COUNTER.contains(&caller) {
        let ticks = followed_frames() * FOLLOW_FREQUENCY.load(Ordering::Acquire) / 60;
        unsafe { out.write(FOLLOW_COUNTER.load(Ordering::Acquire).wrapping_add(ticks) as i64) };
        return 1;
    }
    let real: extern "system" fn(*mut i64) -> i32 = unsafe { core::mem::transmute(O_QPC.load(Ordering::Acquire)) };
    real(out)
}

/// `GetTickCount` for a caller at `caller`, as `counter_for` treats the counter.
extern "C" fn tick_for(caller: usize) -> u32 {
    note_clock(caller | TICK_CALLER);
    if crate::patch::fixed_clock() && FRAME_FOLLOWING_TICK.contains(&caller) {
        return FOLLOW_TICK.load(Ordering::Acquire).wrapping_add((followed_frames() * 1000 / 60) as u32);
    }
    let real: extern "system" fn() -> u32 = unsafe { core::mem::transmute(O_TICK.load(Ordering::Acquire)) };
    real()
}

/// Marks a `rand` caller in the clock table, beside `TICK_CALLER`; game code lies below it.
const RAND_CALLER: usize = 0x4000_0000;
static O_RAND: AtomicUsize = AtomicUsize::new(0);

/// `rand` as the game's imports reach it: the return address goes to `note_clock`, marked with
/// `RAND_CALLER`, then the C runtime's `rand` runs with the caller's frame untouched.
#[unsafe(naked)]
unsafe extern "C" fn rand() {
    core::arch::naked_asm!(
        "mov eax, [esp]",
        "or eax, {rand_caller}",
        "push eax",
        "call {note}",
        "add esp, 4",
        "jmp dword ptr [{real}]",
        rand_caller = const RAND_CALLER,
        note = sym note_clock,
        real = sym O_RAND,
    )
}

/// `QueryPerformanceCounter` as the game's imports reach it: the return address and the output
/// pointer go to `counter_for`, whose result is returned with the argument popped.
#[unsafe(naked)]
unsafe extern "system" fn query_performance_counter() {
    core::arch::naked_asm!(
        "mov eax, [esp]",
        "push dword ptr [esp + 4]",
        "push eax",
        "call {counter_for}",
        "add esp, 8",
        "ret 4",
        counter_for = sym counter_for,
    )
}

/// `GetTickCount` as the game's imports reach it: the return address goes to `tick_for`, whose
/// result is returned.
#[unsafe(naked)]
unsafe extern "system" fn get_tick_count() {
    core::arch::naked_asm!(
        "mov eax, [esp]",
        "push eax",
        "call {tick_for}",
        "add esp, 4",
        "ret",
        tick_for = sym tick_for,
    )
}

/// Every clock caller with calls since the last report, most calls first, as text; the counts
/// start again from zero.
fn clock_report() -> String {
    let mut rows: Vec<(u32, usize)> = (0..CLOCK_SLOTS)
        .filter_map(|i| match CLOCK_CALLER[i].load(Ordering::Acquire) {
            0 => None,
            caller => Some((CLOCK_CALLS[i].swap(0, Ordering::Relaxed), caller)),
        })
        .filter(|&(calls, _)| calls > 0)
        .collect();
    rows.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut listed: Vec<String> = rows
        .iter()
        .map(|&(calls, caller)| {
            let clock = if caller & TICK_CALLER != 0 {
                "GetTickCount"
            } else if caller & RAND_CALLER != 0 {
                "rand"
            } else {
                "QueryPerformanceCounter"
            };
            format!("{:#x} {clock} {calls}", caller & !(TICK_CALLER | RAND_CALLER))
        })
        .collect();
    listed.push(format!("{} beyond the table", CLOCK_OVERFLOW.swap(0, Ordering::Relaxed)));
    listed.join(", ")
}

/// Calls the real `Present` through `present` and, in test mode, adds the time it took (the GPU
/// finishing the frame and the wait for the display) to the heartbeat's account.
pub fn timed_present(present: impl FnOnce() -> HRESULT) -> HRESULT {
    if !active() {
        return present();
    }
    let start = std::time::Instant::now();
    let hr = present();
    PRESENT_NANOS.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
    hr
}

/// The input sources the game can ask, in the order `POLLS` counts them.
const POLL_NAMES: [&str; 9] = [
    "XInputGetState for player 1",
    "XInputGetState for players 2-4",
    "GetAsyncKeyState",
    "GetKeyState",
    "GetKeyboardState",
    "GetCursorPos",
    "DirectInput8Create",
    "mouse GetDeviceState",
    "mouse GetDeviceData",
];
pub const POLL_CURSOR: usize = 5;
/// How often the game asked each input source since test mode started.
static POLLS: [AtomicU32; 9] = [const { AtomicU32::new(0) }; 9];
/// The functions the counting hooks pass through to, as `POLL_NAMES` orders them.
static REAL: [AtomicUsize; 9] = [const { AtomicUsize::new(0) }; 9];

/// Counts one question the game asked an input source; `index` follows `POLL_NAMES`.
pub fn note_poll(index: usize) {
    if active()
        && let Some(count) = POLLS.get(index)
    {
        count.fetch_add(1, Ordering::Relaxed);
    }
}

fn real(index: usize) -> usize {
    REAL[index].load(Ordering::Acquire)
}

unsafe extern "system" fn get_async_key_state(key: i32) -> i16 {
    note_poll(2);
    let f: unsafe extern "system" fn(i32) -> i16 = unsafe { core::mem::transmute(real(2)) };
    unsafe { f(key) }
}

unsafe extern "system" fn get_key_state(key: i32) -> i16 {
    note_poll(3);
    let f: unsafe extern "system" fn(i32) -> i16 = unsafe { core::mem::transmute(real(3)) };
    unsafe { f(key) }
}

unsafe extern "system" fn get_keyboard_state(keys: *mut u8) -> i32 {
    note_poll(4);
    let f: unsafe extern "system" fn(*mut u8) -> i32 = unsafe { core::mem::transmute(real(4)) };
    unsafe { f(keys) }
}

unsafe extern "system" fn direct_input8_create(instance: *mut c_void, version: u32, iid: *const c_void, out: *mut *mut c_void, outer: *mut c_void) -> HRESULT {
    note_poll(6);
    let f: unsafe extern "system" fn(*mut c_void, u32, *const c_void, *mut *mut c_void, *mut c_void) -> HRESULT = unsafe { core::mem::transmute(real(6)) };
    let hr = unsafe { f(instance, version, iid, out, outer) };
    crate::log::line(&format!("test mode: the game made a DirectInput8 object (version {version:#x}) -> {:#010x}", hr.0));
    if let (true, Some(&object)) = (hr.is_ok(), unsafe { out.as_ref() })
        && !object.is_null()
    {
        unsafe { crate::render::replace(object, 3 * size_of::<usize>(), create_device as *const () as usize, &O_CREATE_DEVICE) };
    }
    hr
}

static O_CREATE_DEVICE: AtomicUsize = AtomicUsize::new(0);
static O_GET_DEVICE_STATE: AtomicUsize = AtomicUsize::new(0);
static O_GET_DEVICE_DATA: AtomicUsize = AtomicUsize::new(0);
/// The DirectInput system mouse device the game made.
static MOUSE: AtomicUsize = AtomicUsize::new(0);
/// Mouse motion the script has made and the game has not read yet, in DirectInput counts.
static PENDING_DX: AtomicI32 = AtomicI32::new(0);
static PENDING_DY: AtomicI32 = AtomicI32::new(0);
/// Wheel turns the script has made and the game has not read yet, 120 to a notch.
static PENDING_DZ: AtomicI32 = AtomicI32::new(0);
/// Whether the scripted right button is down, as DirectInput reports it.
static RIGHT_HELD: AtomicBool = AtomicBool::new(false);

/// `GUID_SysMouse`, {6F1D2B60-D5A0-11CF-BFC7-444553540000}, as its 16 bytes.
const GUID_SYS_MOUSE: [u8; 16] = [0x60, 0x2B, 0x1D, 0x6F, 0xA0, 0xD5, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00];

unsafe extern "system" fn create_device(this: *mut c_void, guid: *const [u8; 16], out: *mut *mut c_void, outer: *mut c_void) -> HRESULT {
    let f: unsafe extern "system" fn(*mut c_void, *const [u8; 16], *mut *mut c_void, *mut c_void) -> HRESULT =
        unsafe { core::mem::transmute(O_CREATE_DEVICE.load(Ordering::Acquire)) };
    let hr = unsafe { f(this, guid, out, outer) };
    let which = unsafe { guid.as_ref() }.copied();
    crate::log::line(&format!("test mode: DirectInput device {which:02x?} -> {:#010x}", hr.0));
    if let (true, Some(GUID_SYS_MOUSE), Some(&device)) = (hr.is_ok(), which, unsafe { out.as_ref() })
        && !device.is_null()
    {
        MOUSE.store(device as usize, Ordering::Release);
        unsafe {
            crate::render::replace(device, 9 * size_of::<usize>(), get_device_state as *const () as usize, &O_GET_DEVICE_STATE);
            crate::render::replace(device, 10 * size_of::<usize>(), get_device_data as *const () as usize, &O_GET_DEVICE_DATA);
        }
    }
    hr
}

/// The mouse's polled state (`DIMOUSESTATE`: x, y and wheel motion, then the buttons) with the
/// script's motion, wheel and right button added; other devices' state as DirectInput gives it.
unsafe extern "system" fn get_device_state(this: *mut c_void, size: u32, data: *mut c_void) -> HRESULT {
    let f: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> HRESULT = unsafe { core::mem::transmute(O_GET_DEVICE_STATE.load(Ordering::Acquire)) };
    let hr = unsafe { f(this, size, data) };
    if this as usize == MOUSE.load(Ordering::Acquire) {
        note_poll(7);
        if hr.is_ok() && size >= 16 && !data.is_null() {
            let state = data as *mut i32;
            unsafe {
                state.write(state.read() + PENDING_DX.swap(0, Ordering::AcqRel));
                state.add(1).write(state.add(1).read() + PENDING_DY.swap(0, Ordering::AcqRel));
                state.add(2).write(state.add(2).read() + PENDING_DZ.swap(0, Ordering::AcqRel));
                if RIGHT_HELD.load(Ordering::Acquire) {
                    (data as *mut u8).add(13).write(0x80);
                }
            }
        }
    }
    hr
}

unsafe extern "system" fn get_device_data(this: *mut c_void, object_size: u32, objects: *mut c_void, count: *mut u32, flags: u32) -> HRESULT {
    if this as usize == MOUSE.load(Ordering::Acquire) {
        note_poll(8);
    }
    let f: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut u32, u32) -> HRESULT = unsafe { core::mem::transmute(O_GET_DEVICE_DATA.load(Ordering::Acquire)) };
    unsafe { f(this, object_size, objects, count, flags) }
}

/// Routes the game's keyboard and DirectInput imports through counting pass-throughs.
fn count_input() -> Result<(), String> {
    let counted = [
        (2, "user32.dll", "GetAsyncKeyState", get_async_key_state as *const () as usize),
        (3, "user32.dll", "GetKeyState", get_key_state as *const () as usize),
        (4, "user32.dll", "GetKeyboardState", get_keyboard_state as *const () as usize),
        (6, "DINPUT8.dll", "DirectInput8Create", direct_input8_create as *const () as usize),
    ];
    for (index, dll, name, hook) in counted {
        match route(dll, Import::Name(name), hook) {
            Some(was) => REAL[index].store(was, Ordering::Release),
            None => return Err(format!("the import {name} could not be rerouted")),
        }
    }
    Ok(())
}

fn poll_report() -> String {
    POLL_NAMES.iter().zip(&POLLS).map(|(name, n)| format!("{name} {}", n.load(Ordering::Relaxed))).collect::<Vec<_>>().join(", ")
}

/// Whether the device should read as lost now: from the `Present` after a scripted
/// `lose_device` until the game calls `Reset`.
pub fn device_lost() -> bool {
    match DEVICE_LOSS.compare_exchange(LOSS_NEXT_PRESENT, LOSS_REPORTED, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => true,
        Err(state) => state == LOSS_REPORTED,
    }
}

/// The game called `Reset`: a scripted device loss is over.
pub fn device_reset() {
    if DEVICE_LOSS.swap(LOSS_NONE, Ordering::AcqRel) == LOSS_REPORTED {
        crate::log::line("test mode: the game reset its device after the scripted loss");
    }
}

/// Ends the game with `code` once every screenshot is written, logging why and every `vbdump` no
/// draw matched.
fn end(code: u32, why: &str) -> ! {
    let encoders = std::mem::take(&mut *locked(&ENCODERS));
    if !encoders.is_empty() {
        crate::log::line(&format!("test mode: waiting for {} screenshot(s) still being written", encoders.len()));
    }
    for encoder in encoders {
        join_encoder(encoder);
    }
    for request in crate::probe::unmatched_vertex_buffer_requests() {
        crate::log::line(&format!("test mode: no draw matched the vbdump of {request}"));
    }
    crate::log::line(&format!("test mode: {why}; ending the game with exit code {code}"));
    if let Err(e) = unsafe { TerminateProcess(GetCurrentProcess(), code) } {
        crate::log::line(&format!("TerminateProcess failed: {e}"));
    }
    std::process::exit(code as i32)
}

fn number(args: &[&str], i: usize, line: usize) -> Result<u32, String> {
    let Some(text) = args.get(i) else { return Err(format!("line {line}: argument {} missing", i + 1)) };
    text.parse().map_err(|e| format!("line {line}: \"{text}\" is not a whole number: {e}"))
}

fn float_arg(args: &[&str], i: usize, line: usize) -> Result<f32, String> {
    let Some(text) = args.get(i) else { return Err(format!("line {line}: argument {} missing", i + 1)) };
    text.parse().map_err(|e| format!("line {line}: \"{text}\" is not a number: {e}"))
}

fn fraction(text: &str, range: core::ops::RangeInclusive<f32>, line: usize) -> Result<f32, String> {
    match text.parse::<f32>() {
        Ok(v) if range.contains(&v) => Ok(v),
        Ok(v) => Err(format!("line {line}: {v} is outside {} to {}", range.start(), range.end())),
        Err(e) => Err(format!("line {line}: \"{text}\" is not a number: {e}")),
    }
}

fn stick(v: f32) -> i16 {
    (v * 32767.0).round() as i16
}

fn trigger(v: f32) -> u8 {
    (v * 255.0).round() as u8
}

fn pad_step(args: &[&str], line: usize) -> Result<Step, String> {
    let frames = number(args, 0, line)?;
    let mut pad = Pad::NEUTRAL;
    let (mut every, mut name) = (0, String::new());
    for &arg in &args[1..] {
        if let Some((key, value)) = arg.split_once('=') {
            match key {
                "lx" => pad.lx = stick(fraction(value, -1.0..=1.0, line)?),
                "ly" => pad.ly = stick(fraction(value, -1.0..=1.0, line)?),
                "rx" => pad.rx = stick(fraction(value, -1.0..=1.0, line)?),
                "ry" => pad.ry = stick(fraction(value, -1.0..=1.0, line)?),
                "lt" => pad.left_trigger = trigger(fraction(value, 0.0..=1.0, line)?),
                "rt" => pad.right_trigger = trigger(fraction(value, 0.0..=1.0, line)?),
                "every" => every = value.parse().map_err(|e| format!("line {line}: every \"{value}\": {e}"))?,
                "name" => name = value.to_string(),
                other => return Err(format!("line {line}: unknown setting {other}")),
            }
        } else {
            match BUTTONS.iter().find(|(button, _)| *button == arg) {
                Some((_, bit)) => pad.buttons |= bit,
                None => return Err(format!("line {line}: unknown button {arg}")),
            }
        }
    }
    if (every == 0) != name.is_empty() {
        return Err(format!("line {line}: every and name go together"));
    }
    Ok(Step::Pad { frames, pad, every, name })
}

/// The steps of a script, with every `repeat` written out.
fn parse(text: &str) -> Result<Vec<Step>, String> {
    let mut blocks: Vec<(u32, Vec<Step>)> = vec![(1, Vec::new())];
    for (n, raw) in text.lines().enumerate() {
        let at = n + 1;
        let line = match raw.split_once(';') {
            Some((code, _)) => code,
            None => raw,
        }
        .trim();
        let mut words = line.split_whitespace();
        let Some(command) = words.next() else { continue };
        let args: Vec<&str> = words.collect();
        let step = match command {
            "wait" => Step::Wait(number(&args, 0, at)?),
            "pad" => pad_step(&args, at)?,
            "shot" => match args.as_slice() {
                [name] => Step::Shot((*name).to_string()),
                _ => return Err(format!("line {at}: shot takes one name")),
            },
            "dump" => match args.as_slice() {
                [name] => Step::Dump((*name).to_string()),
                _ => return Err(format!("line {at}: dump takes one name")),
            },
            "find" => match args.as_slice() {
                [value] => Step::Find(value.parse().map_err(|e| format!("line {at}: \"{value}\" is not a whole number: {e}"))?),
                _ => return Err(format!("line {at}: find takes one whole number")),
            },
            "findf" => Step::FindFloats { x: float_arg(&args, 0, at)?, y: float_arg(&args, 1, at)?, tolerance: float_arg(&args, 2, at)? },
            "watch_found" => Step::WatchFound(crate::watch::Kind::Write),
            "watch_found_access" => Step::WatchFound(crate::watch::Kind::Access),
            "watch" | "watch_access" | "watch_exec" => {
                let kind = match command {
                    "watch_access" => crate::watch::Kind::Access,
                    "watch_exec" => crate::watch::Kind::Execute,
                    _ => crate::watch::Kind::Write,
                };
                let mut addresses = Vec::new();
                for text in &args {
                    let digits = text.trim_start_matches("0x");
                    addresses.push(usize::from_str_radix(digits, 16).map_err(|e| format!("line {at}: \"{text}\" is not a hexadecimal address: {e}"))?);
                }
                if addresses.is_empty() || addresses.len() > crate::watch::MAX_WATCHED {
                    return Err(format!("line {at}: {command} takes 1 to {} addresses", crate::watch::MAX_WATCHED));
                }
                Step::Watch(addresses, kind)
            }
            "unwatch" => Step::Unwatch,
            "vbdump" => match args.as_slice() {
                [_, _, _, name] => Step::VertexBuffer {
                    primitives: number(&args, 0, at)?,
                    vertices: number(&args, 1, at)?,
                    stride: number(&args, 2, at)?,
                    name: (*name).to_string(),
                },
                _ => return Err(format!("line {at}: vbdump takes primitives, vertices, stride and a name")),
            },
            "set" => match args.as_slice() {
                [name, value] => Step::Set {
                    name: (*name).to_string(),
                    value: value.parse().map_err(|e| format!("line {at}: \"{value}\" is not a number: {e}"))?,
                },
                _ => return Err(format!("line {at}: set takes a setting and a value")),
            },
            "until_draws" => Step::UntilDraws { count: number(&args, 0, at)?, frames: number(&args, 1, at)? },
            "log" => Step::Log(line["log".len()..].trim().to_string()),
            "lose_device" => Step::LoseDevice,
            "clock_report" => Step::ClockReport,
            "cursor" => Step::Cursor { x: number(&args, 0, at)? as i32, y: number(&args, 1, at)? as i32 },
            "click" => Step::Click { right: false },
            "rclick" => Step::Click { right: true },
            "rdrag" => Step::Drag { dx: signed(&args, 0, at)?, dy: signed(&args, 1, at)?, frames: number(&args, 2, at)?.max(1) },
            "wheel" => Step::Wheel { notches: signed(&args, 0, at)?, frames: number(&args, 1, at)?.max(1) },
            "quit" => Step::Quit,
            "repeat" => {
                blocks.push((number(&args, 0, at)?, Vec::new()));
                continue;
            }
            "end" => {
                let (Some((times, body)), true) = (blocks.pop(), !blocks.is_empty()) else {
                    return Err(format!("line {at}: end without repeat"));
                };
                let Some((_, outer)) = blocks.last_mut() else { return Err(format!("line {at}: end without repeat")) };
                for _ in 0..times {
                    outer.extend(body.iter().cloned());
                }
                continue;
            }
            other => return Err(format!("line {at}: unknown command {other}")),
        };
        let Some((_, steps)) = blocks.last_mut() else { return Err(format!("line {at}: no block")) };
        steps.push(step);
    }
    match blocks.pop() {
        Some((_, steps)) if blocks.is_empty() => Ok(steps),
        _ => Err("repeat without end".into()),
    }
}

fn set_pad(pad: Pad) {
    *locked(&PAD) = pad;
    PACKET.fetch_add(1, Ordering::AcqRel);
}

unsafe extern "system" fn xinput_get_state(user: u32, state: *mut XInputState) -> u32 {
    if user != 0 {
        note_poll(1);
        return ERROR_DEVICE_NOT_CONNECTED;
    }
    note_poll(0);
    let Some(out) = (unsafe { state.as_mut() }) else { return ERROR_BAD_ARGUMENTS };
    let pad = *locked(&PAD);
    *out = XInputState {
        packet: PACKET.load(Ordering::Acquire),
        buttons: pad.buttons,
        left_trigger: pad.left_trigger,
        right_trigger: pad.right_trigger,
        lx: pad.lx,
        ly: pad.ly,
        rx: pad.rx,
        ry: pad.ry,
    };
    ERROR_SUCCESS
}

unsafe extern "system" fn xinput_set_state(user: u32, _vibration: *mut c_void) -> u32 {
    if user == 0 { ERROR_SUCCESS } else { ERROR_DEVICE_NOT_CONNECTED }
}

/// Logs the first refusal of one kind of sound output.
fn refused(what: &str, seen: &AtomicBool) {
    if !seen.swap(true, Ordering::AcqRel) {
        crate::log::line(&format!("test mode: {what} refused"));
    }
}

fn clear(out: *mut *mut c_void) {
    if let Some(slot) = unsafe { out.as_mut() } {
        *slot = core::ptr::null_mut();
    }
}

static DIRECT_SOUND_REFUSED: AtomicBool = AtomicBool::new(false);
static FULL_DUPLEX_REFUSED: AtomicBool = AtomicBool::new(false);
static CLASS_OBJECT_REFUSED: AtomicBool = AtomicBool::new(false);
static WAVE_OUT_REFUSED: AtomicBool = AtomicBool::new(false);
static PLAY_SOUND_REFUSED: AtomicBool = AtomicBool::new(false);

/// `DirectSoundCreate` and `DirectSoundCreate8`.
unsafe extern "system" fn no_direct_sound(_device: *const c_void, out: *mut *mut c_void, _outer: *mut c_void) -> HRESULT {
    clear(out);
    refused("DirectSoundCreate", &DIRECT_SOUND_REFUSED);
    DSERR_NODRIVER
}

/// `DirectSoundFullDuplexCreate`.
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn no_full_duplex(
    _capture: *const c_void,
    _render: *const c_void,
    _capture_desc: *const c_void,
    _render_desc: *const c_void,
    _window: *mut c_void,
    _level: u32,
    duplex: *mut *mut c_void,
    capture: *mut *mut c_void,
    render: *mut *mut c_void,
    _outer: *mut c_void,
) -> HRESULT {
    for out in [duplex, capture, render] {
        clear(out);
    }
    refused("DirectSoundFullDuplexCreate", &FULL_DUPLEX_REFUSED);
    DSERR_NODRIVER
}

/// `dsound.dll`'s `DllGetClassObject`, through which COM makes DirectSound objects.
unsafe extern "system" fn no_class_object(_clsid: *const c_void, _iid: *const c_void, out: *mut *mut c_void) -> HRESULT {
    clear(out);
    refused("DirectSound through COM", &CLASS_OBJECT_REFUSED);
    CLASS_E_CLASSNOTAVAILABLE
}

/// `waveOutOpen`.
unsafe extern "system" fn no_wave_out(_out: *mut c_void, _device: u32, _format: *const c_void, _callback: usize, _instance: usize, _flags: u32) -> u32 {
    refused("waveOutOpen", &WAVE_OUT_REFUSED);
    MMSYSERR_NODRIVER
}

/// `PlaySoundA` and `PlaySoundW`.
unsafe extern "system" fn no_play_sound(_sound: *const c_void, _module: *mut c_void, _flags: u32) -> i32 {
    refused("PlaySound", &PLAY_SOUND_REFUSED);
    0
}

/// `sndPlaySoundA` and `sndPlaySoundW`.
unsafe extern "system" fn no_snd_play_sound(_sound: *const c_void, _flags: u32) -> i32 {
    refused("PlaySound", &PLAY_SOUND_REFUSED);
    0
}

unsafe extern "system" fn bink_set_sound_system(_open: *mut c_void, _param: usize) -> i32 {
    refused("BinkSetSoundSystem", &BINK_REFUSED);
    0
}

/// Makes the function `name` that `dll` exports jump to `stub`, for every caller in the process
/// however it found the function; the jump overwrites the function's first five bytes.
fn divert(dll: PCWSTR, name: &core::ffi::CStr, stub: usize) -> Result<usize, String> {
    let module = match unsafe { GetModuleHandleW(dll) } {
        Ok(m) => m,
        Err(not_loaded) => match unsafe { LoadLibraryW(dll) } {
            Ok(m) => m,
            Err(e) => return Err(format!("{}: not loaded ({not_loaded}) and not loadable ({e})", unsafe { dll.display() })),
        },
    };
    let Some(f) = (unsafe { GetProcAddress(module, PCSTR(name.as_ptr().cast())) }) else {
        return Err(format!("{} does not export {}", unsafe { dll.display() }, name.to_string_lossy()));
    };
    let at = f as usize;
    let mut jump = [0xE9u8, 0, 0, 0, 0];
    jump[1..].copy_from_slice(&(stub.wrapping_sub(at + 5) as u32).to_le_bytes());
    crate::patch::write(at, &jump)?;
    Ok(at)
}

/// Turns every way the process could play sound into a refusal and proves it on DirectSound.
fn silence() -> Result<(), String> {
    let sound = [
        (w!("dsound.dll"), c"DirectSoundCreate", no_direct_sound as *const () as usize),
        (w!("dsound.dll"), c"DirectSoundCreate8", no_direct_sound as *const () as usize),
        (w!("dsound.dll"), c"DirectSoundFullDuplexCreate", no_full_duplex as *const () as usize),
        (w!("dsound.dll"), c"DllGetClassObject", no_class_object as *const () as usize),
        (w!("winmm.dll"), c"waveOutOpen", no_wave_out as *const () as usize),
        (w!("winmm.dll"), c"PlaySoundA", no_play_sound as *const () as usize),
        (w!("winmm.dll"), c"PlaySoundW", no_play_sound as *const () as usize),
        (w!("winmm.dll"), c"sndPlaySoundA", no_snd_play_sound as *const () as usize),
        (w!("winmm.dll"), c"sndPlaySoundW", no_snd_play_sound as *const () as usize),
    ];
    let (mut create8, mut wave_out_open) = (0, 0);
    for (dll, name, stub) in sound {
        let at = divert(dll, name, stub)?;
        if name == c"DirectSoundCreate8" {
            create8 = at;
        } else if name == c"waveOutOpen" {
            wave_out_open = at;
        }
    }
    type WaveOutOpen = unsafe extern "system" fn(*mut c_void, u32, *const c_void, usize, usize, u32) -> u32;
    let open: WaveOutOpen = unsafe { core::mem::transmute(wave_out_open) };
    const WAVE_MAPPER: u32 = 0xFFFF_FFFF;
    const WAVE_FORMAT_QUERY: u32 = 0x0001;
    const BYTES_PER_SECOND: u32 = 44100 * 4;
    let format: [u16; 9] = [1, 2, 44100, 0, (BYTES_PER_SECOND & 0xFFFF) as u16, (BYTES_PER_SECOND >> 16) as u16, 4, 16, 0];
    let result = unsafe { open(core::ptr::null_mut(), WAVE_MAPPER, format.as_ptr().cast(), 0, 0, WAVE_FORMAT_QUERY) };
    if result != MMSYSERR_NODRIVER {
        return Err(format!("waveOutOpen still returns {result} after the diversion."));
    }
    WAVE_OUT_REFUSED.store(false, Ordering::Release);
    let create: unsafe extern "system" fn(*const c_void, *mut *mut c_void, *mut c_void) -> HRESULT = unsafe { core::mem::transmute(create8) };
    let mut device = core::ptr::null_mut();
    let hr = unsafe { create(core::ptr::null(), &mut device, core::ptr::null_mut()) };
    if hr != DSERR_NODRIVER || !device.is_null() {
        return Err(format!("DirectSoundCreate8 still returns {:#010x} after the diversion.", hr.0));
    }
    DIRECT_SOUND_REFUSED.store(false, Ordering::Release);
    if route("binkw32.dll", Import::Name("_BinkSetSoundSystem@8"), bink_set_sound_system as *const () as usize).is_none() {
        return Err("the import _BinkSetSoundSystem@8 could not be rerouted".into());
    }
    Ok(())
}

/// Points one of the game's imports at `hook`, returning what it held; `None` when it could not.
fn route(dll: &str, which: Import, hook: usize) -> Option<usize> {
    unsafe { crate::hook::patch(dll, which, hook) }
}

/// Starts test mode when `VPHD_AUTOTEST` names a script: silences the game, gives it the virtual
/// controller and loads the script. Ends the game when any of that fails.
pub fn install() {
    let Some(script) = std::env::var_os("VPHD_AUTOTEST") else { return };
    let script = PathBuf::from(script);
    let steps = match std::fs::read_to_string(&script) {
        Ok(text) => match parse(&text) {
            Ok(steps) => steps,
            Err(e) => end(4, &format!("script {} not understood: {e}", script.display())),
        },
        Err(e) => end(4, &format!("script {} not read: {e}", script.display())),
    };
    let out = match (std::env::var_os("VPHD_AUTOTEST_OUT"), std::env::var_os("LOCALAPPDATA")) {
        (Some(dir), _) => PathBuf::from(dir),
        (None, Some(local)) => PathBuf::from(local).join("VivaPinataHD").join("autotest"),
        (None, None) => end(4, "neither VPHD_AUTOTEST_OUT nor LOCALAPPDATA is set"),
    };
    if let Err(e) = std::fs::create_dir_all(&out) {
        end(4, &format!("screenshot folder {} not made: {e}", out.display()));
    }
    if let Err(e) = silence() {
        end(3, &format!("the game could not be silenced: {e}"));
    }
    let controller = [
        ("XINPUT1_3.dll #2 (XInputGetState)", route("XINPUT1_3.dll", Import::Ordinal(2), xinput_get_state as *const () as usize)),
        ("XINPUT1_3.dll #3 (XInputSetState)", route("XINPUT1_3.dll", Import::Ordinal(3), xinput_set_state as *const () as usize)),
    ];
    for (name, held) in &controller {
        if held.is_none() {
            end(3, &format!("the import {name} could not be rerouted"));
        }
    }
    if let Err(e) = count_input() {
        end(3, &format!("the game's input could not be counted: {e}"));
    }
    match crate::patch::take_over_frame_timer() {
        Ok(what) => crate::log::line(&format!("test mode: {what}")),
        Err(e) => end(3, &format!("the game's frame timer could not be taken over: {e}")),
    }
    for (name, hook, slot) in [("Sleep", sleep as *const () as usize, &O_SLEEP), ("SleepEx", sleep_ex as *const () as usize, &O_SLEEP_EX)] {
        match route("kernel32.dll", Import::Name(name), hook) {
            Some(was) => slot.store(was, Ordering::Release),
            None => crate::log::line(&format!("test mode: the import {name} could not be rerouted; its sleeps are not counted")),
        }
    }
    for (name, hook, slot) in [
        ("QueryPerformanceCounter", query_performance_counter as *const () as usize, &O_QPC),
        ("GetTickCount", get_tick_count as *const () as usize, &O_TICK),
    ] {
        match route("kernel32.dll", Import::Name(name), hook) {
            Some(was) => slot.store(was, Ordering::Release),
            None => end(3, &format!("the import {name} could not be rerouted, so clock_report could not count it")),
        }
    }
    match route("MSVCR80.dll", Import::Name("rand"), rand as *const () as usize) {
        Some(was) => O_RAND.store(was, Ordering::Release),
        None => end(3, "the import rand could not be rerouted, so clock_report could not count it"),
    }
    crate::log::line(&format!(
        "test mode: script {} with {} steps, screenshots to {}; sound off, controller 1 scripted",
        script.display(),
        steps.len(),
        out.display()
    ));
    *locked(&RUN) = Some(Run { steps, index: 0, elapsed: 0, frame: 0, out, drag_from: None, beat: None, timed_seen: 0 });
    ACTIVE.store(true, Ordering::Release);
}

/// Screenshot encoders that have not been joined. Each is joined, and a panic in it logged, once
/// it has ended or when the game ends, so no picture is cut short.
static ENCODERS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

/// Copies the surface the player sees this frame and writes it as a PNG at `path`. An 8-bit RGB
/// surface is encoded on another thread, so the game waits only for the copy; any other format is
/// saved through D3DX before this returns.
fn save_shot(device: *mut c_void, path: &Path, frame: u64) -> Result<(), String> {
    let Some(dev) = (unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }) else { return Err("no device".into()) };
    let shown = crate::render::shown_surface(device).map_err(|e| format!("shown surface: {e}"))?;
    let mut desc = D3DSURFACE_DESC::default();
    unsafe { shown.GetDesc(&mut desc) }.map_err(|e| format!("GetDesc: {e}"))?;
    let mut copy = None;
    unsafe { dev.CreateOffscreenPlainSurface(desc.Width, desc.Height, desc.Format, D3DPOOL_SYSTEMMEM, &mut copy, core::ptr::null_mut()) }
        .map_err(|e| format!("CreateOffscreenPlainSurface {}x{} format {}: {e}", desc.Width, desc.Height, desc.Format.0))?;
    let Some(copy) = copy else { return Err("CreateOffscreenPlainSurface gave no surface".into()) };
    unsafe { dev.GetRenderTargetData(&shown, &copy) }.map_err(|e| format!("GetRenderTargetData: {e}"))?;
    if desc.Format != D3DFMT_A8R8G8B8 && desc.Format != D3DFMT_X8R8G8B8 {
        save_with_d3dx(&copy, path)?;
        crate::log::line(&format!("test mode frame {frame}: saved {} through D3DX (surface format {})", path.display(), desc.Format.0));
        return Ok(());
    }
    let (width, height) = (desc.Width, desc.Height);
    let row_bytes = width as usize * 3;
    let mut rgb = vec![0u8; row_bytes * height as usize];
    let mut rect = D3DLOCKED_RECT::default();
    unsafe { copy.LockRect(&mut rect, core::ptr::null(), D3DLOCK_READONLY as u32) }.map_err(|e| format!("LockRect: {e}"))?;
    for (y, out) in rgb.chunks_exact_mut(row_bytes).enumerate() {
        let row = unsafe { core::slice::from_raw_parts((rect.pBits as *const u8).add(y * rect.Pitch as usize), width as usize * 4) };
        for (to, from) in out.as_chunks_mut::<3>().0.iter_mut().zip(row.as_chunks::<4>().0) {
            *to = [from[2], from[1], from[0]];
        }
    }
    unsafe { copy.UnlockRect() }.map_err(|e| format!("UnlockRect: {e}"))?;
    let path = path.to_path_buf();
    let encoder = std::thread::spawn(move || match write_png(&path, width, height, &rgb) {
        Ok(()) => crate::log::line(&format!("test mode frame {frame}: saved {}", path.display())),
        Err(e) => crate::log::line(&format!("test mode frame {frame}: writing {} failed: {e}", path.display())),
    });
    let mut encoders = locked(&ENCODERS);
    join_finished(&mut encoders);
    encoders.push(encoder);
    Ok(())
}

/// Writes `rgb`, rows of 8-bit red, green and blue, as a PNG at `path`.
fn write_png(path: &Path, width: u32, height: u32, rgb: &[u8]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("creating the file: {e}"))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|e| format!("PNG header: {e}"))?;
    writer.write_image_data(rgb).map_err(|e| format!("PNG pixels: {e}"))?;
    writer.finish().map_err(|e| format!("PNG end: {e}"))
}

/// Joins the encoders that have ended, logging any that panicked.
fn join_finished(encoders: &mut Vec<std::thread::JoinHandle<()>>) {
    let (ended, running): (Vec<_>, Vec<_>) = std::mem::take(encoders).into_iter().partition(|e| e.is_finished());
    *encoders = running;
    for encoder in ended {
        join_encoder(encoder);
    }
}

fn join_encoder(encoder: std::thread::JoinHandle<()>) {
    match encoder.join() {
        Ok(()) => {}
        Err(panic) => crate::log::line(&format!("test mode: a screenshot encoder panicked: {}", panic_text(panic.as_ref()))),
    }
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    match (panic.downcast_ref::<&str>(), panic.downcast_ref::<String>()) {
        (Some(text), _) => (*text).to_string(),
        (None, Some(text)) => text.clone(),
        (None, None) => "a panic without a message".into(),
    }
}

/// Saves a system-memory copy of the shown surface as a PNG at `path` through D3DX.
fn save_with_d3dx(copy: &IDirect3DSurface9, path: &Path) -> Result<(), String> {
    let d3dx = unsafe { GetModuleHandleW(w!("d3dx9_33.dll")) }.map_err(|e| format!("d3dx9_33.dll: {e}"))?;
    let Some(save) = (unsafe { GetProcAddress(d3dx, PCSTR(c"D3DXSaveSurfaceToFileW".as_ptr().cast())) }) else {
        return Err("D3DXSaveSurfaceToFileW not found".into());
    };
    type SaveFn = unsafe extern "system" fn(PCWSTR, u32, *mut c_void, *const c_void, *const c_void) -> HRESULT;
    let save: SaveFn = unsafe { core::mem::transmute(save) };
    let wide: Vec<u16> = path.as_os_str().encode_wide_nul();
    let hr = unsafe { save(PCWSTR(wide.as_ptr()), D3DXIFF_PNG, copy.as_raw(), core::ptr::null(), core::ptr::null()) };
    if hr.is_err() {
        return Err(format!("D3DXSaveSurfaceToFileW: {:#010x}", hr.0));
    }
    Ok(())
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

fn shoot(device: *mut c_void, run: &Run, name: &str) {
    let name = name.replace("{frame}", &format!("{:06}", run.frame));
    let path = run.out.join(format!("{name}.png"));
    match save_shot(device, &path, run.frame) {
        Ok(()) => crate::log::line(&format!("test mode frame {}: took the picture for {}", run.frame, path.display())),
        Err(e) => crate::log::line(&format!("test mode frame {}: screenshot {name} failed: {e}", run.frame)),
    }
}

/// Plays the script for one presented frame; called by `Present` once the frame is final.
pub fn frame(device: *mut c_void) {
    if !active() {
        return;
    }
    let draws = DRAWS.swap(0, Ordering::AcqRel);
    RENDER_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
    let mut guard = locked(&RUN);
    let Some(run) = guard.as_mut() else { return };
    run.frame += 1;
    if run.frame % 300 == 0 {
        let now = std::time::Instant::now();
        let timing = match run.beat.replace(now) {
            Some(then) => {
                let seconds = now.duration_since(then).as_secs_f64();
                let in_present = PRESENT_NANOS.swap(0, Ordering::Relaxed) as f64 / 1e6 / 300.0;
                let slept = SLEEP_RENDER_MS.swap(0, Ordering::Relaxed) as f64 / 300.0;
                let calls = SLEEP_RENDER_CALLS.swap(0, Ordering::Relaxed);
                let other = SLEEP_OTHER_CALLS.swap(0, Ordering::Relaxed);
                let skipped = SLEEP_SKIPPED.swap(0, Ordering::Relaxed);
                let (flag, target, frame) = unsafe {
                    (
                        (LIMITER_FLAG as *const u32).read_volatile(),
                        (LIMITER_TARGET as *const u32).read_volatile(),
                        (FRAME_SECONDS as *const f32).read_volatile(),
                    )
                };
                format!(
                    "{:.1} fps over the last 300 frames, {in_present:.1} ms of each {:.1} ms frame in Present, the render thread asked to sleep {slept:.1} ms per frame in {calls} calls ({skipped} turned into a yield), other threads made {other} sleep calls; limiter flag {flag} target {target} frame time {:.1} ms; render-thread sleeps return to {}; ",
                    300.0 / seconds,
                    seconds * 1000.0 / 300.0,
                    frame * 1000.0,
                    sleep_callers()
                )
            }
            None => {
                PRESENT_NANOS.store(0, Ordering::Relaxed);
                String::new()
            }
        };
        crate::log::line(&format!("test mode frame {}: {timing}frames the game timed so far {}; input asked so far: {}", run.frame, crate::patch::frames_timed(), poll_report()));
    }
    let timed = crate::patch::frames_timed();
    let game_frames = timed.wrapping_sub(run.timed_seen);
    run.timed_seen = timed;
    let script_frames = if crate::patch::fixed_clock() { game_frames } else { 1 };
    for _ in 0..script_frames {
        play(device, run, draws);
    }
}

/// Plays the script for one frame of its clock: a presented frame, or while `fixed_clock` is on a
/// frame the game timed, so each step lands on the same game frame in every run however many
/// frames a loading screen shows.
fn play(device: *mut c_void, run: &mut Run, draws: u32) {
    while let Some(step) = run.steps.get(run.index).cloned() {
        let first = run.elapsed == 0;
        match step {
            Step::Wait(frames) => {
                if run.elapsed >= frames {
                    run.index += 1;
                    run.elapsed = 0;
                    continue;
                }
            }
            Step::Pad { frames, pad, every, name } => {
                if first {
                    set_pad(pad);
                    crate::log::line(&format!("test mode frame {}: pad {pad:?} for {frames} frames", run.frame));
                }
                if run.elapsed >= frames {
                    set_pad(Pad::NEUTRAL);
                    run.index += 1;
                    run.elapsed = 0;
                    continue;
                }
                if every > 0 && run.elapsed.is_multiple_of(every) {
                    shoot(device, run, &format!("{name}_{:03}", run.elapsed / every));
                }
            }
            Step::Shot(name) => {
                shoot(device, run, &name);
                run.index += 1;
                continue;
            }
            Step::Find(value) => {
                let (ints, floats) = crate::probe::find_in_game_data(value);
                crate::log::line(&format!("test mode frame {}: find {value} in the game's data: as u32 at {ints:x?}; as f32 at {floats:x?}", run.frame));
                run.index += 1;
                continue;
            }
            Step::FindFloats { x, y, tolerance } => {
                let found = crate::watch::find_float_pair(x, y, tolerance);
                let values: Vec<String> = found
                    .iter()
                    .map(|a| {
                        let (fx, fy) = unsafe { ((*a as *const f32).read_volatile(), ((*a + 4) as *const f32).read_volatile()) };
                        format!("{a:#x} ({fx}, {fy})")
                    })
                    .collect();
                crate::log::line(&format!("test mode frame {}: findf {x} {y} within {tolerance}: {} found: {}", run.frame, found.len(), values.join(", ")));
                run.index += 1;
                continue;
            }
            Step::WatchFound(kind) => {
                let found = crate::watch::found();
                let (watched, left) = found.split_at(found.len().min(crate::watch::MAX_WATCHED));
                match crate::watch::watch(watched, kind) {
                    Ok((threads, errors)) => crate::log::line(&format!(
                        "test mode frame {}: watching {kind:?} at {watched:x?} in {threads} threads; not watched (the processor has {} debug registers): {left:x?}; thread errors: {errors:?}",
                        run.frame,
                        crate::watch::MAX_WATCHED
                    )),
                    Err(e) => crate::log::line(&format!("test mode frame {}: watch_found failed: {e}", run.frame)),
                }
                run.index += 1;
                continue;
            }
            Step::Watch(addresses, kind) => {
                match crate::watch::watch(&addresses, kind) {
                    Ok((threads, errors)) => crate::log::line(&format!("test mode frame {}: watching {kind:?} at {addresses:x?} in {threads} threads; thread errors: {errors:?}", run.frame)),
                    Err(e) => crate::log::line(&format!("test mode frame {}: watch failed: {e}", run.frame)),
                }
                run.index += 1;
                continue;
            }
            Step::Unwatch => {
                match crate::watch::watch(&[], crate::watch::Kind::Write) {
                    Ok((threads, errors)) => crate::log::line(&format!("test mode frame {}: write breakpoints cleared in {threads} threads; thread errors: {errors:?}", run.frame)),
                    Err(e) => crate::log::line(&format!("test mode frame {}: unwatch failed: {e}", run.frame)),
                }
                run.index += 1;
                continue;
            }
            Step::Dump(name) => {
                let name = name.replace("{frame}", &format!("{:06}", run.frame));
                let path = run.out.join(format!("{name}.tsv"));
                if crate::config::get().trace {
                    match crate::probe::dump_last_frame(&path) {
                        Ok(calls) => crate::log::line(&format!("test mode frame {}: wrote the frame's {calls} calls to {}", run.frame, path.display())),
                        Err(e) => crate::log::line(&format!("test mode frame {}: dump {name} failed: {e}", run.frame)),
                    }
                } else {
                    crate::log::line(&format!("test mode frame {}: dump {name} needs trace = 1 in vphd.ini; nothing written", run.frame));
                }
                run.index += 1;
                continue;
            }
            Step::VertexBuffer { primitives, vertices, stride, name } => {
                let name = name.replace("{frame}", &format!("{:06}", run.frame));
                crate::probe::request_vertex_buffer(primitives, vertices, stride, run.out.join(format!("{name}.bin")));
                crate::log::line(&format!("test mode frame {}: the next indexed draw of {primitives} primitives, {vertices} vertices, stride {stride} copies its vertex buffer to {name}.bin and its indices to {name}.idx (needs trace = 1)", run.frame));
                run.index += 1;
                continue;
            }
            Step::Set { name, value } if name == "render_sleep" => {
                SKIP_RENDER_SLEEP.store(value == 0.0, Ordering::Release);
                let what = if value == 0.0 { "the render thread's sleeps of 2 ms or more become a yield" } else { "the render thread sleeps as the game asks" };
                crate::log::line(&format!("test mode frame {}: set render_sleep {value}: {what}", run.frame));
                run.index += 1;
                continue;
            }
            Step::Set { name, value } if name == "hd_textures" => {
                let originals = value == 0.0;
                let (kept, not_kept) = crate::textures::show_originals(originals);
                let what = if originals { "the game's own textures are drawn where HD files replaced them" } else { "the HD textures are drawn" };
                crate::log::line(&format!(
                    "test mode frame {}: set hd_textures {value}: {what}; {kept} HD textures hold their original, {not_kept} could not be given one",
                    run.frame
                ));
                run.index += 1;
                continue;
            }
            Step::Set { name, value } if name == "soft_shadows" => {
                let hard = value == 0.0;
                let paired = crate::shadows::show_hard(hard);
                let what = if hard { "the game's own shadowed pixel shaders are drawn" } else { "the softened shadowed pixel shaders are drawn" };
                crate::log::line(&format!("test mode frame {}: set soft_shadows {value}: {what}; {paired} softened shaders have their original", run.frame));
                run.index += 1;
                continue;
            }
            Step::Set { name, value } if name == "reduce_in_steps" => {
                let one_pass = value == 0.0;
                let steps = crate::render::reduce_in_one_pass(one_pass);
                let what = if one_pass { "the frame is reduced to the back buffer in one pass" } else { "the frame is reduced through its steps" };
                crate::log::line(&format!("test mode frame {}: set reduce_in_steps {value}: {what}; the render targets have {steps} steps", run.frame));
                run.index += 1;
                continue;
            }
            Step::Set { name, value } if name == "effects" => {
                let on = value != 0.0;
                crate::reshade::set_effects(on);
                let what = if !crate::reshade::loaded() {
                    "the bundled ReShade is not loaded, so there are no effects to show or hide"
                } else if on {
                    "the bundled ReShade's effects are drawn before the interface and appear in screenshots"
                } else {
                    "the bundled ReShade's effects are left out of the frames this library shows and photographs"
                };
                crate::log::line(&format!("test mode frame {}: set effects {value}: {what}", run.frame));
                run.index += 1;
                continue;
            }
            Step::Set { name, value } if name == "fixed_clock" => {
                let follow = if value != 0.0 {
                    match start_following_clocks() {
                        Ok(()) => format!(
                            "; the counter at {:x?} and the tick count at {:x?} follow the game's frames",
                            FRAME_FOLLOWING_COUNTER, FRAME_FOLLOWING_TICK
                        ),
                        Err(e) => format!("; the frame-following clocks could not start, so every caller reads the real clocks: {e}"),
                    }
                } else {
                    String::new()
                };
                match crate::patch::live(&name, value) {
                    Ok(what) => crate::log::line(&format!("test mode frame {}: set fixed_clock {value}: {what}{follow}", run.frame)),
                    Err(e) => crate::log::line(&format!("test mode frame {}: set fixed_clock {value} failed: {e}", run.frame)),
                }
                run.index += 1;
                continue;
            }
            Step::Set { name, value } => {
                match crate::patch::live(&name, value) {
                    Ok(what) => crate::log::line(&format!("test mode frame {}: set {name} {value}: {what}", run.frame)),
                    Err(e) => crate::log::line(&format!("test mode frame {}: set {name} {value} failed: {e}", run.frame)),
                }
                run.index += 1;
                continue;
            }
            Step::UntilDraws { count, frames } => {
                if draws >= count {
                    crate::log::line(&format!("test mode frame {}: {draws} draws, at least {count}", run.frame));
                    run.index += 1;
                    run.elapsed = 0;
                    continue;
                }
                if run.elapsed >= frames {
                    end(2, &format!("no frame reached {count} draws in {frames} frames (last {draws})"));
                }
            }
            Step::Log(text) => {
                crate::log::line(&format!("test mode frame {}: {text}", run.frame));
                run.index += 1;
                continue;
            }
            Step::ClockReport => {
                crate::log::line(&format!(
                    "test mode frame {} (game frame {}): the game's random state {:#010x}; clock calls since the last report: {}",
                    run.frame,
                    crate::patch::frames_timed(),
                    unsafe { (crate::patch::RANDOM_STATE as *const u32).read_volatile() },
                    clock_report()
                ));
                run.index += 1;
                continue;
            }
            Step::LoseDevice => {
                DEVICE_LOSS.store(LOSS_NEXT_PRESENT, Ordering::Release);
                crate::log::line(&format!("test mode frame {}: this Present reports the device lost", run.frame));
                run.index += 1;
                continue;
            }
            Step::Cursor { x, y } => {
                CURSOR.store((x as u32 as u64) << 32 | y as u32 as u64, Ordering::Release);
                CURSOR_SET.store(true, Ordering::Release);
                let moved = post_mouse(WM_MOUSEMOVE, 0);
                crate::log::line(&format!("test mode frame {}: virtual cursor at ({x}, {y}): {moved:?}", run.frame));
                run.index += 1;
                continue;
            }
            Step::Drag { dx, dy, frames } => {
                if first {
                    run.drag_from = virtual_cursor();
                    RIGHT_HELD.store(true, Ordering::Release);
                    let posted = post_mouse(WM_RBUTTONDOWN, MK_RBUTTON);
                    crate::log::line(&format!("test mode frame {}: right drag by ({dx}, {dy}) over {frames} frames from {:?}: {posted:?}", run.frame, run.drag_from));
                }
                let Some((x0, y0)) = run.drag_from else {
                    crate::log::line(&format!("test mode frame {}: right drag without a virtual cursor; place one with cursor first", run.frame));
                    run.index += 1;
                    run.elapsed = 0;
                    continue;
                };
                let step = run.elapsed.min(frames);
                place_cursor(x0 + part(dx, step, frames), y0 + part(dy, step, frames));
                PENDING_DX.fetch_add(share(dx, step, frames), Ordering::AcqRel);
                PENDING_DY.fetch_add(share(dy, step, frames), Ordering::AcqRel);
                if run.elapsed >= frames {
                    RIGHT_HELD.store(false, Ordering::Release);
                    let posted = post_mouse(WM_RBUTTONUP, 0);
                    crate::log::line(&format!("test mode frame {}: right drag ends at {:?}: {posted:?}", run.frame, virtual_cursor()));
                    run.index += 1;
                    run.elapsed = 0;
                    continue;
                }
                if let Err(e) = post_mouse(WM_MOUSEMOVE, MK_RBUTTON) {
                    crate::log::line(&format!("test mode frame {}: drag move: {e}", run.frame));
                }
            }
            Step::Wheel { notches, frames } => {
                if first {
                    crate::log::line(&format!("test mode frame {}: wheel {notches} notches over {frames} frames", run.frame));
                }
                let turn = share(notches, run.elapsed.min(frames), frames) * WHEEL_DELTA;
                if turn != 0 {
                    PENDING_DZ.fetch_add(turn, Ordering::AcqRel);
                    if let Err(e) = post_mouse(WM_MOUSEWHEEL, (turn as i16 as u16 as usize) << 16) {
                        crate::log::line(&format!("test mode frame {}: wheel message: {e}", run.frame));
                    }
                }
                if run.elapsed >= frames {
                    run.index += 1;
                    run.elapsed = 0;
                    continue;
                }
            }
            Step::Click { right } => {
                let (down, up, held) = if right { (WM_RBUTTONDOWN, WM_RBUTTONUP, MK_RBUTTON) } else { (WM_LBUTTONDOWN, WM_LBUTTONUP, MK_LBUTTON) };
                if first {
                    let moved = post_mouse(WM_MOUSEMOVE, 0);
                    if let Err(e) = moved {
                        crate::log::line(&format!("test mode frame {}: mouse move before the click: {e}", run.frame));
                    }
                    let posted = post_mouse(down, held);
                    crate::log::line(&format!("test mode frame {}: {} button down at {:?}: {posted:?}", run.frame, if right { "right" } else { "left" }, virtual_cursor()));
                }
                if run.elapsed >= CLICK_FRAMES {
                    let posted = post_mouse(up, 0);
                    crate::log::line(&format!("test mode frame {}: {} button up: {posted:?}", run.frame, if right { "right" } else { "left" }));
                    run.index += 1;
                    run.elapsed = 0;
                    continue;
                }
            }
            Step::Quit => end(0, &format!("script done at frame {}", run.frame)),
        }
        run.elapsed += 1;
        return;
    }
    if run.index == run.steps.len() {
        run.index += 1;
        set_pad(Pad::NEUTRAL);
        crate::log::line(&format!("test mode frame {}: script ran out without quit; the game keeps running", run.frame));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_reads_every_command() -> Result<(), String> {
        let steps = parse("wait 10 ; settle\npad 5 a lx=-1 rt=0.5\nshot title\nuntil_draws 500 3000\nlog garden up\nlose_device\ncursor 2040 400\nclick\nrclick\nrdrag 600 -40 60\nwheel -3 30\ndump ruins_{frame}\nset detail_distance 1.5\nquit\n")?;
        assert_eq!(
            steps,
            vec![
                Step::Wait(10),
                Step::Pad { frames: 5, pad: Pad { buttons: 0x1000, lx: -32767, right_trigger: 128, ..Pad::NEUTRAL }, every: 0, name: String::new() },
                Step::Shot("title".into()),
                Step::UntilDraws { count: 500, frames: 3000 },
                Step::Log("garden up".into()),
                Step::LoseDevice,
                Step::Cursor { x: 2040, y: 400 },
                Step::Click { right: false },
                Step::Click { right: true },
                Step::Drag { dx: 600, dy: -40, frames: 60 },
                Step::Wheel { notches: -3, frames: 30 },
                Step::Dump("ruins_{frame}".into()),
                Step::Set { name: "detail_distance".into(), value: 1.5 },
                Step::Quit,
            ]
        );
        Ok(())
    }

    #[test]
    fn a_spread_movement_adds_up_to_its_total_in_even_steps() {
        for (total, frames) in [(600, 60), (-40, 60), (-3, 30), (7, 3), (0, 10), (5, 1)] {
            let shares: Vec<i32> = (0..=frames).map(|step| share(total, step, frames)).collect();
            assert_eq!(shares.iter().sum::<i32>(), total, "{total} over {frames}");
            assert_eq!(shares[0], 0);
            let (low, high) = (total.div_euclid(frames as i32), total.div_euclid(frames as i32) + 1);
            assert!(shares[1..].iter().all(|s| (low..=high).contains(s)), "{total} over {frames}: {shares:?}");
            assert_eq!(part(total, frames + 5, frames), total);
        }
    }

    #[test]
    fn repeats_are_written_out_and_nest() -> Result<(), String> {
        let steps = parse("repeat 2\nwait 1\nrepeat 3\nwait 2\nend\nend\n")?;
        let waits: Vec<u32> = steps.iter().map(|s| if let Step::Wait(n) = s { *n } else { 0 }).collect();
        assert_eq!(waits, [1, 2, 2, 2, 1, 2, 2, 2]);
        Ok(())
    }

    #[test]
    fn a_screenshot_series_needs_both_every_and_name() -> Result<(), String> {
        assert_eq!(
            parse("pad 60 ly=1 every=10 name=walk")?,
            vec![Step::Pad { frames: 60, pad: Pad { ly: 32767, ..Pad::NEUTRAL }, every: 10, name: "walk".into() }]
        );
        assert!(parse("pad 60 every=10").is_err());
        assert!(parse("pad 60 name=walk").is_err());
        Ok(())
    }

    #[test]
    fn mistakes_name_their_line() {
        for (text, line) in [("wait\n", "line 1"), ("wait 1\nhop 2\n", "line 2"), ("pad 1 z\n", "line 1"), ("pad 1 lx=2\n", "line 1"), ("end\n", "line 1")] {
            match parse(text) {
                Err(e) => assert!(e.starts_with(line), "{text:?} gave {e}"),
                Ok(steps) => panic!("{text:?} parsed as {steps:?}"),
            }
        }
        assert!(parse("repeat 2\nwait 1\n").is_err());
    }

    #[test]
    fn the_virtual_controller_is_player_one_only() {
        set_pad(Pad { buttons: 0x1000, ..Pad::NEUTRAL });
        let mut state = XInputState { packet: 0, buttons: 0, left_trigger: 0, right_trigger: 0, lx: 0, ly: 0, rx: 0, ry: 0 };
        assert_eq!(unsafe { xinput_get_state(0, &mut state) }, ERROR_SUCCESS);
        assert_eq!(state.buttons, 0x1000);
        assert_eq!(unsafe { xinput_get_state(1, &mut state) }, ERROR_DEVICE_NOT_CONNECTED);
        assert_eq!(size_of::<XInputState>(), 16);
        set_pad(Pad::NEUTRAL);
    }

    #[test]
    fn clock_and_rand_callers_are_counted_and_reported_most_first() {
        for _ in 0..3 {
            note_clock(0x40_1234);
        }
        note_clock(0x40_5678 | TICK_CALLER);
        note_clock(0x40_9ABC | RAND_CALLER);
        note_clock(0x40_9ABC | RAND_CALLER);
        let report = clock_report();
        assert_eq!(report, "0x401234 QueryPerformanceCounter 3, 0x409abc rand 2, 0x405678 GetTickCount 1, 0 beyond the table");
        assert_eq!(clock_report(), "0 beyond the table", "the counts start again");
    }
}
