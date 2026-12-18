//! The network-address wait before a garden loads. The game calls `XNetGetTitleXnAddr`
//! (`xlive.dll` ordinal 73) in a loop at 0x4AC310 until it returns something other than
//! `XNET_GET_XNADDR_PENDING`. An xlive that never gets an address, such as XLiveLessNess with its
//! network off, returns pending every time, and the game spins on the loading screen. `install`
//! routes the game's import of ordinal 73 through `title_xn_addr`. It passes every result on
//! except a pending result that has lasted `PENDING_LIMIT`. That one becomes
//! `XNET_GET_XNADDR_NONE` (no network) with the address zeroed, logged once, and the game goes on
//! offline.

use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::hook::Import;

const XNET_GET_XNADDR_PENDING: u32 = 0;
const XNET_GET_XNADDR_NONE: u32 = 1;
/// Bytes in an `XNADDR`: two IPv4 addresses, a port, an Ethernet address and a 20-byte online key.
const XNADDR_SIZE: usize = 36;
/// How long one stretch of pending results lasts before the game is told there is no network. An
/// xlive that is getting an address returns it within milliseconds.
const PENDING_LIMIT: Duration = Duration::from_secs(1);

static REAL: AtomicUsize = AtomicUsize::new(0);
static PENDING_SINCE: Mutex<Option<Instant>> = Mutex::new(None);
static REPORTED: AtomicBool = AtomicBool::new(false);

fn pending_since() -> std::sync::MutexGuard<'static, Option<Instant>> {
    match PENDING_SINCE.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// The game's `XNetGetTitleXnAddr`: the real result, or no network once pending has lasted
/// `PENDING_LIMIT`.
unsafe extern "system" fn title_xn_addr(address: *mut c_void) -> u32 {
    let real: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { core::mem::transmute(REAL.load(Ordering::Acquire)) };
    let result = unsafe { real(address) };
    let mut since = pending_since();
    if result != XNET_GET_XNADDR_PENDING {
        *since = None;
        return result;
    }
    let started = *since.get_or_insert_with(Instant::now);
    if started.elapsed() < PENDING_LIMIT {
        return result;
    }
    if !address.is_null() {
        unsafe { core::ptr::write_bytes(address.cast::<u8>(), 0, XNADDR_SIZE) };
    }
    if !REPORTED.swap(true, Ordering::AcqRel) {
        crate::log::line(&format!(
            "XNetGetTitleXnAddr returned pending for {} ms. The game is now told there is no network, so it goes on offline. This is logged once.",
            started.elapsed().as_millis()
        ));
    }
    XNET_GET_XNADDR_NONE
}

/// Routes the game's import of `XNetGetTitleXnAddr` through `title_xn_addr`.
pub fn install() {
    match unsafe { crate::hook::patch("xlive.dll", Import::Ordinal(73), title_xn_addr as *const () as usize) } {
        Some(real) => {
            REAL.store(real, Ordering::Release);
            crate::log::line("XNetGetTitleXnAddr (xlive.dll #73) is routed through the renderer. A pending result that lasts 1 s becomes no network.");
        }
        None => crate::log::line("XNetGetTitleXnAddr (xlive.dll #73) is not routed, because the game does not import it by that number."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static RESULT: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn fake_xlive(address: *mut c_void) -> u32 {
        unsafe { core::ptr::write_bytes(address.cast::<u8>(), 0xAB, XNADDR_SIZE) };
        RESULT.load(Ordering::Acquire) as u32
    }

    #[test]
    fn real_results_pass_and_a_pending_result_that_lasts_becomes_no_network() {
        REAL.store(fake_xlive as *const () as usize, Ordering::Release);
        let mut address = [0u8; XNADDR_SIZE];
        let call = |address: &mut [u8; XNADDR_SIZE]| unsafe { title_xn_addr(address.as_mut_ptr().cast()) };
        RESULT.store(2, Ordering::Release);
        assert_eq!(call(&mut address), 2, "an address result passes");
        RESULT.store(XNET_GET_XNADDR_PENDING as usize, Ordering::Release);
        assert_eq!(call(&mut address), XNET_GET_XNADDR_PENDING, "a fresh pending result passes");
        std::thread::sleep(PENDING_LIMIT + Duration::from_millis(50));
        assert_eq!(call(&mut address), XNET_GET_XNADDR_NONE, "pending past the limit becomes no network");
        assert_eq!(address, [0u8; XNADDR_SIZE], "with the address zeroed");
        RESULT.store(2, Ordering::Release);
        assert_eq!(call(&mut address), 2, "an address result after it passes again");
        RESULT.store(XNET_GET_XNADDR_PENDING as usize, Ordering::Release);
        assert_eq!(call(&mut address), XNET_GET_XNADDR_PENDING, "and a new stretch of pending starts its own second");
    }
}
