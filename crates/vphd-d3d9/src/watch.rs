//! Test-mode tools for finding the game code behind a value in memory: a search of the process's
//! committed writable memory for two adjacent floats, and hardware write breakpoints on every
//! thread that log each write to the watched addresses with the game-code values on the writing
//! thread's stack.

use core::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, CONTEXT, CONTEXT_DEBUG_REGISTERS_X86, EXCEPTION_POINTERS, GetThreadContext, SetThreadContext,
};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next};
use windows::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_GUARD, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_SET_CONTEXT, THREAD_SUSPEND_RESUME,
};

/// The processor has four debug address registers, so at most four addresses are watched at once.
pub const MAX_WATCHED: usize = 4;
/// The addresses in debug registers 0 to 3; 0 where none is set.
static WATCHED: [AtomicUsize; MAX_WATCHED] = [const { AtomicUsize::new(0) }; MAX_WATCHED];
/// How many times a watched address has been hit.
pub static HITS: AtomicUsize = AtomicUsize::new(0);

/// What a breakpoint catches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A write of the four bytes at the address.
    Write,
    /// A read or write of the four bytes at the address.
    Access,
    /// The instruction at the address about to run.
    Execute,
}

impl Kind {
    /// The four bits of debug register 7 giving a breakpoint's type and length.
    fn bits(self) -> u32 {
        match self {
            Kind::Write => 0b1101,
            Kind::Access => 0b1111,
            Kind::Execute => 0b0000,
        }
    }
}
/// The vectored exception handler, once added.
static HANDLER: AtomicUsize = AtomicUsize::new(0);
/// The addresses the last `find_float_pair` found.
static FOUND: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// Every address in the process's committed, writable memory where an `f32` within `tolerance`
/// of `x` is followed by one within `tolerance` of `y`; also kept for `found`.
pub fn find_float_pair(x: f32, y: f32, tolerance: f32) -> Vec<usize> {
    let mut found = Vec::new();
    let mut at = 0x1_0000usize;
    while at < 0x7FFF_0000 {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        if unsafe { VirtualQuery(Some(at as *const _), &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let (base, size) = (info.BaseAddress as usize, info.RegionSize);
        let writable = (info.Protect & (PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE)).0 != 0;
        if info.State == MEM_COMMIT && writable && (info.Protect & PAGE_GUARD).0 == 0 {
            let mut p = base;
            while p + 8 <= base + size {
                let a = unsafe { (p as *const f32).read_volatile() };
                if (a - x).abs() <= tolerance && (unsafe { ((p + 4) as *const f32).read_volatile() } - y).abs() <= tolerance {
                    found.push(p);
                }
                p += 4;
            }
        }
        match base.checked_add(size) {
            Some(next) if next > at => at = next,
            _ => break,
        }
    }
    *crate::probe::locked(&FOUND) = found.clone();
    found
}

/// The addresses the last `find_float_pair` found.
pub fn found() -> Vec<usize> {
    crate::probe::locked(&FOUND).clone()
}

/// The message a panic carried.
fn panic_text(payload: &(dyn core::any::Any + Send)) -> String {
    match (payload.downcast_ref::<&str>(), payload.downcast_ref::<String>()) {
        (Some(s), _) => (*s).to_string(),
        (None, Some(s)) => s.clone(),
        (None, None) => "a panic without a text message".to_string(),
    }
}

/// Puts a breakpoint of `kind` on each of `addresses` (at most `MAX_WATCHED`), or clears every
/// breakpoint when `addresses` is empty, in every thread of the process. Returns how many threads
/// took the change and an error line for each that did not.
pub fn watch(addresses: &[usize], kind: Kind) -> Result<(usize, Vec<String>), String> {
    if addresses.len() > MAX_WATCHED {
        return Err(format!("{} addresses given; the processor watches at most {MAX_WATCHED}", addresses.len()));
    }
    if HANDLER.load(Ordering::Acquire) == 0 {
        let h = unsafe { AddVectoredExceptionHandler(1, Some(on_exception)) };
        if h.is_null() {
            return Err("AddVectoredExceptionHandler failed".into());
        }
        HANDLER.store(h as usize, Ordering::Release);
    }
    for (i, slot) in WATCHED.iter().enumerate() {
        let address = match addresses.get(i) {
            Some(a) => *a,
            None => 0,
        };
        slot.store(address, Ordering::Release);
    }
    let list = addresses.to_vec();
    // A thread cannot set its own debug registers while it runs, so a helper thread sets them in
    // every thread, the calling one included, while that one waits for it.
    match std::thread::spawn(move || set_every_thread(&list, kind)).join() {
        Ok(result) => result,
        Err(payload) => Err(format!("the thread setting the breakpoints panicked: {}", panic_text(payload.as_ref()))),
    }
}

/// `watch` on every thread of the process but the current one.
fn set_every_thread(addresses: &[usize], kind: Kind) -> Result<(usize, Vec<String>), String> {
    let (me, pid) = unsafe { (GetCurrentThreadId(), GetCurrentProcessId()) };
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.map_err(|e| format!("CreateToolhelp32Snapshot failed: {e}"))?;
    let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let (mut set, mut errors) = (0, Vec::new());
    let mut more = unsafe { Thread32First(snapshot, &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == pid && entry.th32ThreadID != me {
            match set_thread(entry.th32ThreadID, addresses, kind) {
                Ok(()) => set += 1,
                Err(e) => errors.push(format!("thread {}: {e}", entry.th32ThreadID)),
            }
        }
        more = unsafe { Thread32Next(snapshot, &mut entry) }.is_ok();
    }
    if let Err(e) = unsafe { CloseHandle(snapshot) } {
        errors.push(format!("closing the thread snapshot failed: {e}"));
    }
    Ok((set, errors))
}

/// Debug registers 0 to 3 of thread `id` set to `addresses` as breakpoints of `kind`, the unused
/// ones cleared.
fn set_thread(id: u32, addresses: &[usize], kind: Kind) -> Result<(), String> {
    let thread = unsafe { OpenThread(THREAD_GET_CONTEXT | THREAD_SET_CONTEXT | THREAD_SUSPEND_RESUME, false, id) }.map_err(|e| format!("OpenThread failed: {e}"))?;
    let result = if unsafe { SuspendThread(thread) } == u32::MAX {
        Err("SuspendThread failed".to_string())
    } else {
        let mut ctx = CONTEXT { ContextFlags: CONTEXT_DEBUG_REGISTERS_X86, ..Default::default() };
        let set = unsafe { GetThreadContext(thread, &mut ctx) }.map_err(|e| format!("GetThreadContext failed: {e}")).and_then(|()| {
            let mut dr = [0u32; MAX_WATCHED];
            // Local enables in bits 0, 2, 4 and 6; each register's type and length in four bits
            // from bit 16 (`Kind::bits`).
            let mut dr7 = ctx.Dr7 & !0xFFFF_00FF;
            for (i, a) in addresses.iter().enumerate() {
                dr[i] = *a as u32;
                dr7 |= 1 << (2 * i);
                dr7 |= kind.bits() << (16 + 4 * i);
            }
            (ctx.Dr0, ctx.Dr1, ctx.Dr2, ctx.Dr3, ctx.Dr7) = (dr[0], dr[1], dr[2], dr[3], dr7);
            unsafe { SetThreadContext(thread, &ctx) }.map_err(|e| format!("SetThreadContext failed: {e}"))
        });
        if unsafe { ResumeThread(thread) } == u32::MAX {
            Err("ResumeThread failed".to_string())
        } else {
            set
        }
    };
    if let Err(e) = unsafe { CloseHandle(thread) } {
        return Err(format!("closing the thread failed: {e}"));
    }
    result
}

const STATUS_SINGLE_STEP: i32 = 0x8000_0004_u32 as i32;
const EXCEPTION_CONTINUE_EXECUTION: i32 = -1;
const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

/// Logs a hit on a watched address: the address, the instruction (after a read or write, at an
/// execute breakpoint), the four bytes at the address, the stack's top four values and the
/// game-code values on the thread's stack. An execute breakpoint resumes past its instruction.
unsafe extern "system" fn on_exception(info: *mut EXCEPTION_POINTERS) -> i32 {
    let Some(info) = (unsafe { info.as_ref() }) else { return EXCEPTION_CONTINUE_SEARCH };
    let (Some(record), Some(ctx)) = (unsafe { info.ExceptionRecord.as_ref() }, unsafe { info.ContextRecord.as_mut() }) else {
        return EXCEPTION_CONTINUE_SEARCH;
    };
    let hit = ctx.Dr6 & 0xF;
    if record.ExceptionCode.0 != STATUS_SINGLE_STEP || hit == 0 {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    ctx.Dr6 = 0;
    // The resume flag lets an instruction under an execute breakpoint run once without stopping
    // again; for a read or write it is ignored.
    ctx.EFlags |= 0x1_0000;
    for (i, slot) in WATCHED.iter().enumerate() {
        if hit & (1 << i) != 0 {
            HITS.fetch_add(1, Ordering::AcqRel);
            let address = slot.load(Ordering::Acquire);
            let bits = unsafe { (address as *const u32).read_volatile() };
            let top: Vec<u32> = (0..4).map(|k| unsafe { ((ctx.Esp as usize + 4 * k) as *const u32).read_volatile() }).collect();
            crate::log::line(&format!(
                "watch {address:#x}: hit at {:#x}, value {} ({bits:#010x}); eax {:#x} ecx {:#x} edx {:#x} esi {:#x} edi {:#x}; stack top {top:x?}; game stack {:x?}",
                ctx.Eip,
                f32::from_bits(bits),
                ctx.Eax,
                ctx.Ecx,
                ctx.Edx,
                ctx.Esi,
                ctx.Edi,
                crate::probe::game_stack_from(ctx.Esp as usize)
            ));
        }
    }
    EXCEPTION_CONTINUE_EXECUTION
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::sync::atomic::AtomicU32;

    static TARGET: AtomicU32 = AtomicU32::new(0);

    #[test]
    fn a_write_breakpoint_catches_a_write_from_this_thread() -> Result<(), String> {
        let before = HITS.load(Ordering::Acquire);
        let (threads, errors) = watch(&[TARGET.as_ptr() as usize], Kind::Write)?;
        TARGET.store(7, Ordering::SeqCst);
        let after = HITS.load(Ordering::Acquire);
        watch(&[], Kind::Write)?;
        assert!(threads > 0 && errors.is_empty(), "threads {threads}, errors {errors:?}");
        assert_eq!(after, before + 1, "one write, one hit");
        Ok(())
    }
}
