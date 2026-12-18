//! Settings read from the files in `VivaPinataHD\settings` (one per choice in a mod manager's
//! installer) and then from `vphd.ini` beside this library, which takes their place for any
//! setting it names. Settings set to `auto` are picked for the PC's graphics card, processor and
//! screen. Written once while the library loads, under the loader lock, and only read afterwards.

use core::cell::UnsafeCell;
use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};

#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// Output size the supersampled image is reduced to; `None` uses the desktop mode.
    pub output: Option<(u32, u32)>,
    /// Render at this multiple of the desktop size in each direction (1 = off, 2 or 3).
    pub supersample: u32,
    /// Raise the game's render-size limit and offer every common resolution in its menu.
    pub unlock_resolutions: bool,
    /// Skip the game's "start from the launcher" check. Off by default: without the launcher's
    /// setup the game exits before creating its device (launched by Startup.exe) or crashes in
    /// MSVCR80 (started directly).
    pub launcher_bypass: bool,
    /// Anisotropy forced on mipmapped textures; 1 leaves the game's filtering alone.
    pub anisotropy: u32,
    /// Blend between mip levels where the game asks for point mip filtering, so textures do
    /// not snap from one level to the next as the camera moves.
    pub smooth_mips: bool,
    /// Translate cursor and window coordinates between the screen and the render resolution.
    pub translate_cursor: bool,
    /// Enlarge the game's post-processing buffers (bloom, depth of field) with linear filtering
    /// where the game asks for point filtering.
    pub smooth_post_upscale: bool,
    /// Write what the renderer does to `vphd.log`, for development and troubleshooting. Off
    /// unless `vphd.ini` sets `log = 1`; test mode always writes it.
    pub log: bool,
    /// Log every hooked call the first few times it happens.
    pub trace: bool,
    /// Draw the game's two 1344x1344 shadow maps at this multiple of their size (1 = off, up
    /// to 4), for sharper shadow edges.
    pub shadow_scale: u32,
    /// Multiple of the 512-unit radius the game's far shadow map covers (1 = the game's, up to
    /// 4, fractions allowed); shadows are drawn that much farther.
    pub shadow_distance: f32,
    /// Multiple of the 90-unit radius the game's near (sharp) shadow map covers (1 = the
    /// game's, up to 4, fractions allowed); shadows stay sharp, and small objects keep theirs,
    /// that much farther.
    pub shadow_near_distance: f32,
    /// Multiple of the distances at which the game draws a model with fewer triangles, fades
    /// it or stops drawing it (1 = the game's, up to 16).
    pub detail_distance: f32,
    /// Fur shell layers at the highest fur detail (the game draws 16), up to 64.
    pub fur_shells: u32,
    /// Average nine shadow-map comparisons a texel apart in the game's shadowed pixel shaders
    /// instead of one, so shadow edges are smooth instead of stepped (`shadows`).
    pub soft_shadows: bool,
    /// Ask Windows for a 1 ms timer while the game runs. The game paces its frames for 60 fps
    /// with `Sleep` and a final busy wait (0x8C1B26..0x8C1BB7); with the default 15.6 ms timer
    /// its sleeps overshoot and frames take about 30 ms.
    pub precise_timer: bool,
    /// Load `VivaPinataHD\textures\<hash>.dds` in place of each game texture whose DDS bytes
    /// hash to `<hash>`: XXH3-64 as 16 lowercase hex digits.
    pub hd_textures: bool,
    /// Draw the menus' text from glyphs rebuilt at four times the size the game rasterizes.
    pub sharp_text: bool,
    /// Log every texture load and copy each distinct texture's bytes once to
    /// `%LOCALAPPDATA%\VivaPinataHD\dump\<hash>.dds` (or `.x360`), a folder the game can write.
    pub texture_dump: bool,
    /// Shade creases and contact points from the depth buffer (Glamarye Fast Effects' ambient
    /// occlusion), drawn by the bundled ReShade in `VivaPinataHD\reshade`.
    pub ambient_occlusion: bool,
    /// Sharpen the reduced picture with AMD's contrast-adaptive sharpening, drawn by the
    /// bundled ReShade.
    pub sharpen: bool,
}

const DEFAULT: Config = Config {
    output: None,
    supersample: 1,
    unlock_resolutions: true,
    launcher_bypass: false,
    anisotropy: 16,
    smooth_mips: true,
    translate_cursor: true,
    smooth_post_upscale: true,
    log: false,
    trace: false,
    shadow_scale: 3,
    shadow_distance: 2.0,
    shadow_near_distance: 1.0,
    detail_distance: 4.0,
    fur_shells: 32,
    soft_shadows: true,
    precise_timer: true,
    hd_textures: true,
    sharp_text: true,
    texture_dump: false,
    ambient_occlusion: false,
    sharpen: false,
};

/// The settings set to `auto`, which the renderer picks for this PC's graphics card, processor
/// and screen as the library loads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Auto {
    supersample: bool,
    shadow_scale: bool,
    shadow_distance: bool,
    detail_distance: bool,
    fur_shells: bool,
}

impl Auto {
    fn any(&self) -> bool {
        self.supersample || self.shadow_scale || self.shadow_distance || self.detail_distance || self.fur_shells
    }

    /// Puts `picks` into every setting set to `auto`; returns those settings with their values.
    fn apply(&self, c: &mut Config, picks: &vphd_hardware::Picks) -> Vec<String> {
        let mut chosen = Vec::new();
        if self.supersample {
            c.supersample = picks.supersample;
            chosen.push(format!("supersample {}", picks.supersample));
        }
        if self.shadow_scale {
            c.shadow_scale = picks.shadow_scale;
            chosen.push(format!("shadow_scale {}", picks.shadow_scale));
        }
        if self.shadow_distance {
            c.shadow_distance = picks.shadow_distance;
            chosen.push(format!("shadow_distance {}", picks.shadow_distance));
        }
        if self.detail_distance {
            c.detail_distance = picks.detail_distance;
            chosen.push(format!("detail_distance {}", picks.detail_distance));
        }
        if self.fur_shells {
            c.fur_shells = picks.fur_shells;
            chosen.push(format!("fur_shells {}", picks.fur_shells));
        }
        chosen
    }
}

struct Cell(UnsafeCell<Config>);
// Written only from `load`, which runs once on process attach before any reader exists.
unsafe impl Sync for Cell {}
static CONFIG: Cell = Cell(UnsafeCell::new(DEFAULT));
static FOLDER: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// The loaded settings.
pub fn get() -> Config {
    unsafe { *CONFIG.0.get() }
}

/// The folder holding this library, which is the game folder; `None` before `load`.
pub fn folder() -> Option<&'static std::path::Path> {
    FOLDER.get().map(std::path::PathBuf::as_path)
}

/// Reads the settings in `text`, from the file named `source`, over those already in `c`: a
/// setting it names replaces the earlier value or `auto`. Each line it cannot use goes into
/// `problems`, named with `source`.
fn parse_into(c: &mut Config, auto: &mut Auto, source: &str, text: &str, problems: &mut Vec<String>) {
    for raw in text.lines() {
        let Some(line) = raw.split(';').next().map(str::trim) else { continue };
        if line.is_empty() || line.starts_with('[') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            problems.push(format!("{source}: not key = value: {raw}"));
            continue;
        };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim().to_ascii_lowercase());
        match key.as_str() {
            "output" if value == "desktop" => c.output = None,
            "output" => match value.split_once('x').map(|(w, h)| (w.trim().parse(), h.trim().parse())) {
                Some((Ok(w), Ok(h))) => c.output = Some((w, h)),
                _ => problems.push(format!("{source}: output must be desktop or WIDTHxHEIGHT: {raw}")),
            },
            "supersample" if value == "auto" => auto.supersample = true,
            "supersample" => match value.parse::<u32>() {
                Ok(n @ 1..=3) => (c.supersample, auto.supersample) = (n, false),
                _ => problems.push(format!("{source}: supersample must be 1, 2, 3 or auto: {raw}")),
            },
            "unlock_resolutions" => c.unlock_resolutions = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "launcher_bypass" => c.launcher_bypass = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "anisotropy" => match value.parse::<u32>() {
                Ok(n @ 1..=16) => c.anisotropy = n,
                _ => problems.push(format!("{source}: anisotropy must be 1 to 16: {raw}")),
            },
            "translate_cursor" => c.translate_cursor = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "smooth_mips" => c.smooth_mips = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "smooth_post_upscale" => c.smooth_post_upscale = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "log" => c.log = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "trace" => c.trace = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "soft_shadows" => c.soft_shadows = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "fur_shells" if value == "auto" => auto.fur_shells = true,
            "fur_shells" => match value.parse::<u32>() {
                Ok(n @ 1..=64) => (c.fur_shells, auto.fur_shells) = (n, false),
                _ => problems.push(format!("{source}: fur_shells must be 1 to 64 or auto: {raw}")),
            },
            "shadow_scale" if value == "auto" => auto.shadow_scale = true,
            "shadow_scale" => match value.parse::<u32>() {
                Ok(n @ 1..=4) => (c.shadow_scale, auto.shadow_scale) = (n, false),
                _ => problems.push(format!("{source}: shadow_scale must be 1 to 4 or auto: {raw}")),
            },
            "shadow_distance" if value == "auto" => auto.shadow_distance = true,
            "shadow_distance" => match value.parse::<f32>() {
                Ok(n) if (1.0..=4.0).contains(&n) => (c.shadow_distance, auto.shadow_distance) = (n, false),
                _ => problems.push(format!("{source}: shadow_distance must be 1 to 4 or auto: {raw}")),
            },
            "shadow_near_distance" => match value.parse::<f32>() {
                Ok(n) if (1.0..=4.0).contains(&n) => c.shadow_near_distance = n,
                _ => problems.push(format!("{source}: shadow_near_distance must be 1 to 4: {raw}")),
            },
            "detail_distance" if value == "auto" => auto.detail_distance = true,
            "detail_distance" => match value.parse::<f32>() {
                Ok(n) if (1.0..=16.0).contains(&n) => (c.detail_distance, auto.detail_distance) = (n, false),
                _ => problems.push(format!("{source}: detail_distance must be 1 to 16 or auto: {raw}")),
            },
            "precise_timer" => c.precise_timer = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "hd_textures" => c.hd_textures = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "sharp_text" => c.sharp_text = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "texture_dump" => c.texture_dump = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "ambient_occlusion" => c.ambient_occlusion = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            "sharpen" => c.sharpen = matches!(value.as_str(), "1" | "true" | "yes" | "on"),
            _ => problems.push(format!("{source}: unknown setting: {raw}")),
        }
    }
}

/// The settings files in `dir` (`VivaPinataHD\settings`, where a mod manager's installer puts one
/// file per choice) as (name for the log, path), in name order; none when the folder does not
/// exist.
fn settings_files(dir: &std::path::Path) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{} not read ({e})", dir.display())),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{} not read ({e})", dir.display()))?;
        let path = entry.path();
        if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("ini")) {
            files.push((format!("VivaPinataHD\\settings\\{}", entry.file_name().to_string_lossy()), path));
        }
    }
    files.sort();
    Ok(files)
}

/// The settings from the files in `settings` and then `vphd.ini` at `ini`, each setting taking its
/// last value, with the settings set to `auto` and a line for each problem.
fn read(settings: &std::path::Path, ini: &std::path::Path) -> (Config, Auto, Vec<String>) {
    let (mut c, mut auto, mut problems) = (DEFAULT, Auto::default(), Vec::new());
    let mut sources = match settings_files(settings) {
        Ok(files) => files,
        Err(e) => {
            problems.push(e);
            Vec::new()
        }
    };
    sources.push(("vphd.ini".to_string(), ini.to_path_buf()));
    for (name, path) in sources {
        match std::fs::read_to_string(&path) {
            Ok(text) => parse_into(&mut c, &mut auto, &name, &text, &mut problems),
            Err(e) => problems.push(format!("{} not read ({e})", path.display())),
        }
    }
    (c, auto, problems)
}

/// IMAGE_FILE_LARGE_ADDRESS_AWARE in a PE file header's Characteristics.
const LARGE_ADDRESS_AWARE: u16 = 0x0020;

/// Whether the PE headers at the start of `headers` mark the image large-address-aware.
fn large_address_aware(headers: &[u8]) -> Result<bool, String> {
    if headers.get(..2) != Some(b"MZ".as_slice()) {
        return Err("no MZ header".into());
    }
    let pe = match headers.get(0x3C..0x40) {
        Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize,
        None => return Err("the headers end before e_lfanew".into()),
    };
    match pe.checked_add(24).and_then(|end| headers.get(pe..end)) {
        Some(file_header) if file_header[..4] == *b"PE\0\0" => Ok(u16::from_le_bytes([file_header[22], file_header[23]]) & LARGE_ADDRESS_AWARE != 0),
        Some(_) => Err(format!("no PE signature at {pe:#x}")),
        None => Err(format!("the headers end before the file header at {pe:#x}")),
    }
}

/// Whether the running program, `Viva Pinata.exe`, is marked large-address-aware, read from its
/// headers in memory: the first page of a loaded image holds them and is always readable.
fn program_large_address_aware() -> Result<bool, String> {
    let base = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW: {e}"))?;
    let headers = unsafe { core::slice::from_raw_parts(base.0 as *const u8, 0x1000) };
    large_address_aware(headers)
}

/// HD textures need more than the 2 GB of address space a 32-bit program gets without the
/// large-address-aware flag, which VivaPinataHD Setup sets and a mod manager cannot. Without it
/// they stay off, and the log says how to turn them on.
fn hold_hd_textures_to_memory() {
    if !get().hd_textures {
        return;
    }
    let why = match program_large_address_aware() {
        Ok(true) => return,
        Ok(false) => "The game can use only 2 GB of memory, which is not enough for them.".to_string(),
        Err(e) => format!("The start of Viva Pinata.exe in memory cannot be read ({e}), so the renderer cannot tell whether the game can use 4 GB of memory."),
    };
    unsafe { (*CONFIG.0.get()).hd_textures = false };
    crate::log::line(&format!(
        "HD textures are off. {why} To turn them on, run VivaPinataHD-Setup.exe, choose Give the game 4 GB of memory, and start the game again. The setup keeps a copy of the original program."
    ));
}

/// Reads the settings files in `VivaPinataHD\settings` and then `vphd.ini` from the folder holding
/// `module`, keeping the defaults for settings neither names, and picks the settings set to `auto`
/// for this PC.
pub fn load(module: HINSTANCE) {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(Some(module.into()), &mut buf) } as usize;
    let dll = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n]));
    let (mut c, auto, mut notes) = read(&dll.with_file_name("VivaPinataHD").join("settings"), &dll.with_file_name("vphd.ini"));
    if auto.any() {
        let (picks, from) = match vphd_hardware::detect() {
            Ok(hw) => (vphd_hardware::recommend(&hw), hw.describe()),
            Err(e) => (vphd_hardware::Picks::TYPICAL, format!("{e} The settings for a typical gaming PC are used.")),
        };
        notes.push(format!("Auto detection: {}. {from}", auto.apply(&mut c, &picks).join(", ")));
    }
    unsafe { *CONFIG.0.get() = c };
    if std::env::var_os("VPHD_AUTOTEST").is_some() {
        unsafe { (*CONFIG.0.get()).log = true };
    }
    if let Some(dir) = dll.parent()
        && FOLDER.set(dir.to_path_buf()).is_err()
    {
        crate::log::line("library folder recorded twice; keeping the first");
    }
    for note in notes {
        crate::log::line(&note);
    }
    hold_hd_textures_to_memory();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The settings in `text` read as `vphd.ini` alone, with its problems.
    fn parse(text: &str) -> (Config, Vec<String>) {
        let (mut c, mut auto, mut problems) = (DEFAULT, Auto::default(), Vec::new());
        parse_into(&mut c, &mut auto, "vphd.ini", text, &mut problems);
        (c, problems)
    }

    /// A game folder under the temporary folder with `files` (path, text) written in it.
    fn folder(name: &str, files: &[(&str, &str)]) -> Result<std::path::PathBuf, String> {
        let dir = std::env::temp_dir().join(format!("vphd-config-{name}-{}", std::process::id()));
        for (rel, text) in files {
            let path = dir.join(rel);
            std::fs::create_dir_all(path.parent().ok_or("no parent folder")?).map_err(|e| e.to_string())?;
            std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(dir)
    }

    #[test]
    fn vphd_ini_takes_the_place_of_the_settings_files_and_auto_is_kept_until_a_value_replaces_it() -> Result<(), String> {
        let dir = folder(
            "order",
            &[
                ("VivaPinataHD/settings/fur_shells.ini", "fur_shells = 64"),
                ("VivaPinataHD/settings/shadow_scale.ini", "shadow_scale = auto"),
                ("VivaPinataHD/settings/supersample.ini", "supersample = auto"),
                ("vphd.ini", "; written by a mod manager\nfur_shells = 16\nsupersample = 2\n"),
            ],
        )?;
        let (c, auto, problems) = read(&dir.join("VivaPinataHD").join("settings"), &dir.join("vphd.ini"));
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!((c.fur_shells, c.supersample), (16, 2), "vphd.ini is read last");
        assert_eq!(auto, Auto { shadow_scale: true, ..Auto::default() }, "only shadow_scale is still auto");
        Ok(())
    }

    #[test]
    fn auto_settings_take_the_picks_for_this_pc_and_name_them() {
        let (mut c, mut auto, mut problems) = (DEFAULT, Auto::default(), Vec::new());
        let text = "supersample = auto\nshadow_scale = auto\nshadow_distance = auto\ndetail_distance = auto\nfur_shells = auto\nanisotropy = auto\nshadow_near_distance = auto";
        parse_into(&mut c, &mut auto, "VivaPinataHD\\settings\\test.ini", text, &mut problems);
        let picks = vphd_hardware::Picks { supersample: 3, shadow_scale: 4, shadow_distance: 4.0, detail_distance: 16.0, fur_shells: 64 };
        let chosen = auto.apply(&mut c, &picks);
        assert_eq!((c.supersample, c.shadow_scale, c.shadow_distance, c.detail_distance, c.fur_shells), (3, 4, 4.0, 16.0, 64));
        assert_eq!(chosen.join(", "), "supersample 3, shadow_scale 4, shadow_distance 4, detail_distance 16, fur_shells 64");
        assert_eq!(problems.len(), 2, "anisotropy and shadow_near_distance have no auto: {problems:?}");
        assert!(problems.iter().all(|p| p.starts_with("VivaPinataHD\\settings\\test.ini: ")), "{problems:?}");
    }

    #[test]
    fn without_a_settings_folder_only_vphd_ini_is_read() -> Result<(), String> {
        let dir = folder("plain", &[("vphd.ini", "shadow_scale = 2")])?;
        let (c, auto, problems) = read(&dir.join("VivaPinataHD").join("settings"), &dir.join("vphd.ini"));
        let (_, _, missing) = read(&dir.join("VivaPinataHD").join("settings"), &dir.join("absent.ini"));
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!((c.shadow_scale, auto), (2, Auto::default()));
        assert_eq!(missing.len(), 1, "a missing vphd.ini is reported: {missing:?}");
        Ok(())
    }

    fn headers(characteristics: u16) -> Vec<u8> {
        let mut h = vec![0u8; 0x200];
        h[..2].copy_from_slice(b"MZ");
        h[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        h[0x80..0x84].copy_from_slice(b"PE\0\0");
        h[0x96..0x98].copy_from_slice(&characteristics.to_le_bytes());
        h
    }

    #[test]
    fn the_large_address_aware_flag_is_read_from_the_file_header() {
        assert_eq!(large_address_aware(&headers(0x0123)), Ok(true), "set among other flags");
        assert_eq!(large_address_aware(&headers(0x0103)), Ok(false), "cleared");
        let mut no_mz = headers(0x0123);
        no_mz[0] = b'X';
        assert!(large_address_aware(&no_mz).is_err(), "not an image");
        let mut far = headers(0x0123);
        far[0x3C..0x40].copy_from_slice(&0x1F0u32.to_le_bytes());
        assert!(large_address_aware(&far).is_err(), "file header past the end");
        let mut unsigned = headers(0x0123);
        unsigned[0x80] = b'N';
        assert!(large_address_aware(&unsigned).is_err(), "no PE signature");
    }

    #[test]
    fn the_running_program_reads_the_same_flag_as_its_file() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let file = std::fs::read(&exe).map_err(|e| e.to_string())?;
        assert_eq!(program_large_address_aware()?, large_address_aware(&file)?, "{}", exe.display());
        Ok(())
    }

    #[test]
    fn detail_distance_reads_fractions_from_one_to_sixteen() {
        for (text, value) in [("1", 1.0), ("2.5", 2.5), ("16", 16.0)] {
            let (c, problems) = parse(&format!("detail_distance = {text}"));
            assert_eq!(c.detail_distance, value, "{text}");
            assert!(problems.is_empty(), "{text}: {problems:?}");
        }
    }

    #[test]
    fn shadow_distances_read_fractions_from_one_to_four() {
        for (text, value) in [("1", 1.0), ("1.333", 1.333), ("2.5", 2.5), ("4", 4.0)] {
            let (c, problems) = parse(&format!("shadow_distance = {text}\nshadow_near_distance = {text}"));
            assert_eq!((c.shadow_distance, c.shadow_near_distance), (value, value), "{text}");
            assert!(problems.is_empty(), "{text}: {problems:?}");
        }
        for text in ["0.9", "4.5", "nan", "far"] {
            let (c, problems) = parse(&format!("shadow_distance = {text}\nshadow_near_distance = {text}"));
            assert_eq!((c.shadow_distance, c.shadow_near_distance), (DEFAULT.shadow_distance, DEFAULT.shadow_near_distance), "{text}");
            assert_eq!(problems.len(), 2, "{text}: {problems:?}");
        }
    }

    #[test]
    fn detail_distance_outside_one_to_sixteen_keeps_the_default_and_says_so() {
        for text in ["0.5", "17", "nan", "far"] {
            let (c, problems) = parse(&format!("detail_distance = {text}"));
            assert_eq!(c.detail_distance, DEFAULT.detail_distance, "{text}");
            assert_eq!(problems.len(), 1, "{text}: {problems:?}");
        }
    }
}
