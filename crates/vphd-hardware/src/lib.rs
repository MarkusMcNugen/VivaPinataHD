//! The PC's graphics card, processor and screen, and the picture settings they suit. The setup
//! uses it to start its window at these settings, and the renderer to pick the settings set to
//! `auto`.
//!
//! The card's name and video memory come from the display adapters' entries in the registry; its
//! `HardwareInformation.qwMemorySize` is a 64-bit value, so cards with more than 4 GB read right in
//! these 32-bit programs. The card with the most video memory is taken as the one the game uses.
//! The processor's name comes from the registry and its thread count from Windows; the screen is
//! the current display mode of the main display.

use std::io::ErrorKind;
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
use windows::core::PCWSTR;
use winreg::RegKey;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};

const GIB: u64 = 1 << 30;
/// The largest picture the renderer draws.
const MAX_RENDER: (u64, u64) = (7680, 4320);

/// The graphics card, processor and screen the settings are chosen for.
#[derive(Clone, Debug, PartialEq)]
pub struct Hardware {
    pub card: String,
    /// Video memory, in bytes.
    pub memory: u64,
    pub processor: String,
    /// Threads the processor runs at once.
    pub threads: u32,
    /// The main display's current mode, in pixels.
    pub screen: (u32, u32),
}

impl Hardware {
    /// Video memory in whole GB, rounded as the window shows it: a 12 GB card reports a little
    /// less, as some is reserved.
    fn gb(&self) -> u64 {
        (self.memory + GIB / 2) / GIB
    }

    /// Sentences naming the card with its video memory, the processor and the screen.
    pub fn describe(&self) -> String {
        let memory = if self.memory >= GIB { format!("{} GB", self.gb()) } else { format!("{} MB", self.memory >> 20) };
        format!(
            "Graphics card: {} with {memory} of video memory. Processor: {} with {} threads. Screen: {} × {}.",
            self.card, self.processor, self.threads, self.screen.0, self.screen.1
        )
    }
}

/// The picture settings chosen for a PC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picks {
    pub supersample: u32,
    pub shadow_scale: u32,
    pub shadow_distance: f32,
    pub detail_distance: f32,
    pub fur_shells: u32,
}

impl Picks {
    /// The settings when the hardware cannot be read: what suits a typical gaming PC.
    pub const TYPICAL: Picks = Picks { supersample: 2, shadow_scale: 3, shadow_distance: 2.0, detail_distance: 4.0, fur_shells: 32 };
}

/// The settings for `hw`. Video memory sets how many pixels a frame may have, how detailed
/// shadows are and how far they are drawn; supersampling is the largest of 3, 2 or 1 whose picture fits
/// that budget and the renderer's 7680 × 4320 limit. A 12 GB card has no budget below that limit:
/// an RTX 5070 drew 3× at 2560 × 1440 at the game's own 59 fps with 12 ms of each frame to spare.
/// The processor's threads set how far models keep their detail and how many fur layers piñatas
/// get, as both add draws the processor prepares.
pub fn recommend(hw: &Hardware) -> Picks {
    let gb = hw.gb();
    let (pixel_budget, shadow_scale, shadow_distance) = match gb {
        12.. => (u64::MAX, 4, 4.0),
        8.. => (20_000_000, 4, 2.0),
        4.. => (9_000_000, 3, 2.0),
        2.. => (9_000_000, 2, 1.0),
        _ => (0, 1, 1.0),
    };
    let (w, h) = (u64::from(hw.screen.0), u64::from(hw.screen.1));
    let fits = |s: u64| s * w <= MAX_RENDER.0 && s * h <= MAX_RENDER.1 && s * s * w * h <= pixel_budget;
    let mut supersample = 1;
    for s in [2u32, 3] {
        if fits(u64::from(s)) {
            supersample = s;
        }
    }
    let (detail_distance, fur_shells) = match hw.threads {
        16.. if gb >= 8 => (16.0, 64),
        8.. => (4.0, 32),
        _ => (2.0, 16),
    };
    Picks { supersample, shadow_scale, shadow_distance, detail_distance, fur_shells }
}

/// A video memory size stored as 8 or 4 bytes, or `None` when the adapter has no such value.
fn memory_value(key: &RegKey, adapter: &str, name: &str) -> Result<Option<u64>, String> {
    match key.get_raw_value(name) {
        Ok(value) => match *value.bytes {
            [a, b, c, d, e, f, g, h] => Ok(Some(u64::from_le_bytes([a, b, c, d, e, f, g, h]))),
            [a, b, c, d] => Ok(Some(u64::from(u32::from_le_bytes([a, b, c, d])))),
            ref other => Err(format!("The display adapter entry {adapter} stores {name} in {} bytes, not 4 or 8.", other.len())),
        },
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("The display adapter entry {adapter} cannot be read. Windows reported: {e}")),
    }
}

/// The main display's current mode, in pixels.
fn screen() -> Result<(u32, u32), String> {
    let mut mode = DEVMODEW { dmSize: core::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    if unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool() {
        Ok((mode.dmPelsWidth, mode.dmPelsHeight))
    } else {
        Err("The screen's current display mode cannot be read.".into())
    }
}

/// The processor's name and how many threads it runs at once.
fn processor() -> Result<(String, u32), String> {
    let threads = std::thread::available_parallelism().map_err(|e| format!("The processor's thread count cannot be read. Windows reported: {e}"))?;
    let key = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    let name = match RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(key, KEY_READ).and_then(|k| k.get_value::<String, _>("ProcessorNameString")) {
        Ok(name) => name.trim().to_string(),
        Err(e) if e.kind() == ErrorKind::NotFound => "an unnamed processor".to_string(),
        Err(e) => return Err(format!("The processor's name cannot be read from the registry. Windows reported: {e}")),
    };
    Ok((name, u32::try_from(threads.get()).map_err(|e| format!("The processor's thread count does not fit: {e}"))?))
}

/// The graphics card with the most video memory, the processor and the screen.
pub fn detect() -> Result<Hardware, String> {
    let class = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let root = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(class, KEY_READ)
        .map_err(|e| format!("The list of display adapters in the registry cannot be opened. Windows reported: {e}"))?;
    let mut best: Option<(String, u64)> = None;
    for name in root.enum_keys() {
        let name = name.map_err(|e| format!("The list of display adapters in the registry cannot be read. Windows reported: {e}"))?;
        if !name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let key = root
            .open_subkey_with_flags(&name, KEY_READ)
            .map_err(|e| format!("The display adapter entry {name} cannot be opened. Windows reported: {e}"))?;
        let memory = match memory_value(&key, &name, "HardwareInformation.qwMemorySize")? {
            Some(m) => m,
            None => match memory_value(&key, &name, "HardwareInformation.MemorySize")? {
                Some(m) => m,
                None => continue,
            },
        };
        let card = match key.get_value::<String, _>("DriverDesc") {
            Ok(desc) => desc,
            Err(e) if e.kind() == ErrorKind::NotFound => format!("display adapter {name}"),
            Err(e) => return Err(format!("The name of display adapter {name} cannot be read. Windows reported: {e}")),
        };
        if best.as_ref().is_none_or(|(_, most)| memory > *most) {
            best = Some((card, memory));
        }
    }
    let Some((card, memory)) = best else {
        return Err("No display adapter in the registry lists its video memory.".into());
    };
    let (processor, threads) = processor()?;
    Ok(Hardware { card, memory, processor, threads, screen: screen()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(memory_gib: u64, threads: u32, screen: (u32, u32)) -> Picks {
        recommend(&Hardware { card: "test card".into(), memory: memory_gib * GIB, processor: "test processor".into(), threads, screen })
    }

    fn picks(supersample: u32, shadow_scale: u32, shadow_distance: f32, detail_distance: f32, fur_shells: u32) -> Picks {
        Picks { supersample, shadow_scale, shadow_distance, detail_distance, fur_shells }
    }

    #[test]
    fn the_settings_follow_video_memory_threads_and_the_screen() {
        assert_eq!(pc(12, 24, (2560, 1440)), picks(3, 4, 4.0, 16.0, 64), "12 GB and 24 threads at 1440p: everything at its maximum");
        assert_eq!(pc(12, 24, (3840, 2160)), picks(2, 4, 4.0, 16.0, 64), "3x at 4K is past the renderer's limit");
        assert_eq!(pc(8, 8, (1920, 1080)), picks(3, 4, 2.0, 4.0, 32), "8 GB and 8 threads at 1080p");
        assert_eq!(pc(8, 16, (2560, 1440)), picks(2, 4, 2.0, 16.0, 64), "8 GB at 1440p: 3x would draw 33 million pixels");
        assert_eq!(pc(4, 16, (2560, 1440)), picks(1, 3, 2.0, 4.0, 32), "4 GB: many threads do not lift detail past the card");
        assert_eq!(pc(2, 4, (1920, 1080)), picks(2, 2, 1.0, 2.0, 16), "2 GB and 4 threads at 1080p");
        assert_eq!(pc(1, 4, (1920, 1080)), picks(1, 1, 1.0, 2.0, 16), "under 2 GB, such as integrated graphics");
    }

    #[test]
    fn a_12_gb_card_reporting_less_is_still_a_12_gb_card() {
        let rtx_5070 = Hardware {
            card: "NVIDIA GeForce RTX 5070".into(),
            memory: 12_820_938_752,
            processor: "AMD Ryzen 9 7900X 12-Core Processor".into(),
            threads: 24,
            screen: (2560, 1440),
        };
        assert_eq!(recommend(&rtx_5070), picks(3, 4, 4.0, 16.0, 64));
        assert_eq!(
            rtx_5070.describe(),
            "Graphics card: NVIDIA GeForce RTX 5070 with 12 GB of video memory. Processor: AMD Ryzen 9 7900X 12-Core Processor with 24 threads. Screen: 2560 × 1440."
        );
    }

    #[test]
    fn small_video_memory_is_named_in_mb() {
        let card = Hardware { card: "Card".into(), memory: 512 << 20, processor: "CPU".into(), threads: 4, screen: (1920, 1080) };
        assert!(card.describe().starts_with("Graphics card: Card with 512 MB of video memory."), "{}", card.describe());
    }
}
