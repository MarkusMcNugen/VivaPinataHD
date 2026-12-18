//! Finding the game, checking its build, and installing or removing the mod's files.
//!
//! The mod is the renderer `d3d9.dll`, its `vphd.ini`, the HD textures, and the XLiveLessNess
//! `xlive.dll` with its folder, copied from the `mod` folder beside this program, plus the
//! large-address-aware flag on the game's program so HD textures fit in its memory. XLiveLessNess
//! signs in with the player name the player chose, which can open an offline account's saves; a
//! player who keeps the game folder's own `xlive.dll` gets no XLiveLessNess, and that `xlive.dll`
//! and its `xlive.ini` stay. Every file written is listed in `VivaPinataHD-installed.txt`; every
//! file it replaces, and the program before the flag, is first kept in `VivaPinataHD-backup\`.
//! Uninstalling deletes the listed files, and XLiveLessNess's own records when the mod installed
//! it, and moves the backups back.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use vphd_hardware::Picks;

pub const EXE: &str = "Viva Pinata.exe";
const MANIFEST: &str = "VivaPinataHD-installed.txt";
const BACKUP_DIR: &str = "VivaPinataHD-backup";
/// Files an install may replace; they are kept in the backup folder.
const REPLACED: [&str; 4] = ["d3d9.dll", "xlive.dll", "xlive.ini", "vphd.ini"];
/// The files the bundled ReShade and the renderer write into `VivaPinataHD\reshade` while the
/// game runs: ReShade's settings, the mod's preset and ReShade's log.
const RESHADE_WRITES: [&str; 3] = ["ReShade.ini", "VivaPinataHD.ini", "ReShade.log"];

/// Builds of `Viva Pinata.exe` the renderer patches in memory.
const SUPPORTED: [(&str, &str); 2] = [
    ("0a619346e491544b60b92cbc953ac34ebe7c103ddcf35eb16b63c6a72a2e9513", "v1.0 retail"),
    ("a6582be8534451d3d9e3dafd9d2d31e63567995ab6c2cf9e0e242bf0ce6d324d", "v1.0 with an older resolution patch"),
];

#[derive(Clone, Copy, PartialEq)]
pub struct Options {
    pub supersample: u32,
    pub anisotropy: u32,
    pub smooth_post_upscale: bool,
    pub translate_cursor: bool,
    /// Multiple of the game's 1344x1344 shadow maps, 1 to 4.
    pub shadow_scale: u32,
    /// Multiple of the game's distance that shadows are drawn to, 1 to 4, fractions allowed.
    pub shadow_distance: f32,
    /// Multiple of the game's distance that shadows stay sharp, 1 to 4, fractions allowed.
    pub shadow_near_distance: f32,
    /// Multiple of the game's distances at which models lose detail, fade or stop being drawn,
    /// 1 to 16.
    pub detail_distance: f32,
    /// Fur layers on pinatas at the highest fur detail; the game draws 16.
    pub fur_shells: u32,
    /// Draw menu text from glyphs rebuilt at four times the game's size.
    pub sharp_text: bool,
    /// Ask Windows for a 1 ms timer so the game's 60 fps frame pacing holds.
    pub precise_timer: bool,
    /// Average nine shadow-map samples per pixel so shadow edges are smooth instead of stepped.
    pub soft_shadows: bool,
    /// Write `vphd.log`, for troubleshooting. Not in the window; kept as `vphd.ini` sets it.
    pub log: bool,
    /// Soft extra shade in creases, corners and under things, drawn by the bundled ReShade.
    pub ambient_occlusion: bool,
    /// AMD's contrast-adaptive sharpening, drawn by the bundled ReShade.
    pub sharpen: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            supersample: 2,
            anisotropy: 16,
            smooth_post_upscale: true,
            translate_cursor: true,
            shadow_scale: 3,
            shadow_distance: 2.0,
            shadow_near_distance: 1.0,
            detail_distance: 4.0,
            fur_shells: 32,
            sharp_text: true,
            precise_timer: true,
            soft_shadows: true,
            log: false,
            ambient_occlusion: false,
            sharpen: false,
        }
    }
}

/// The game folder: this program's own folder when it holds the game (a mod manager puts a copy
/// there), else the folder the installers recorded in the registry, else the default location,
/// with a note for everything that could not be read.
pub fn detect_game() -> (Option<PathBuf>, Vec<String>) {
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY};
    let mut notes = Vec::new();
    match std::env::current_exe() {
        Ok(exe) => {
            if let Some(dir) = exe.parent()
                && dir.join(EXE).is_file()
            {
                return (Some(dir.to_path_buf()), notes);
            }
        }
        Err(e) => notes.push(format!("The setup cannot find its own folder. Windows reported: {e}")),
    }
    let uninstall = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    match RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(uninstall, KEY_READ | KEY_WOW64_32KEY) {
        Ok(root) => {
            for name in root.enum_keys() {
                let name = match name {
                    Ok(n) => n,
                    Err(e) => {
                        notes.push(format!("The list of installed programs in the registry cannot be read. Windows reported: {e}"));
                        break;
                    }
                };
                let key = match root.open_subkey(&name) {
                    Ok(k) => k,
                    Err(e) => {
                        notes.push(format!("The registry entry {name} cannot be opened. Windows reported: {e}"));
                        continue;
                    }
                };
                let read = |value: &str| -> Option<String> {
                    match key.get_value::<String, _>(value) {
                        Ok(v) => Some(v),
                        Err(e) if e.kind() == ErrorKind::NotFound => None,
                        Err(e) => {
                            notes_push_later(&name, value, &e);
                            None
                        }
                    }
                };
                let (Some(display), Some(location)) = (read("DisplayName"), read("InstallLocation")) else { continue };
                if display.to_ascii_lowercase().contains("viva pi") && Path::new(&location).join(EXE).is_file() {
                    return (Some(PathBuf::from(location)), notes);
                }
            }
        }
        Err(e) => notes.push(format!("The list of installed programs in the registry cannot be opened. Windows reported: {e}")),
    }
    let default = PathBuf::from(r"C:\Program Files (x86)\Microsoft Games\Viva Pinata");
    (default.join(EXE).is_file().then_some(default), notes)
}

/// Registry values that exist but cannot be read as text are not install folders; they are
/// written to the debugger output and the scan goes on.
fn notes_push_later(key: &str, value: &str, e: &std::io::Error) {
    let text: Vec<u16> = format!("VivaPinataHD Setup: registry {key}\\{value} unreadable: {e}\0").encode_utf16().collect();
    unsafe { windows_sys_debug(text.as_ptr()) };
}

#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "OutputDebugStringW"]
    fn windows_sys_debug(text: *const u16);
}

/// The byte offset of the PE file header's Characteristics field in an executable.
fn characteristics_at(bytes: &[u8]) -> Result<usize, String> {
    let lfanew = bytes.get(0x3C..0x40).ok_or(format!("{EXE} is too short to be a program."))?;
    let at = u32::from_le_bytes([lfanew[0], lfanew[1], lfanew[2], lfanew[3]]) as usize + 22;
    match bytes.get(at - 22..at - 18) {
        Some(b"PE\0\0") if at + 2 <= bytes.len() => Ok(at),
        Some(_) | None => Err(format!("{EXE} is not a Windows program.")),
    }
}

/// Characteristics bit that gives a 32-bit program 4 GB of address space on 64-bit Windows.
const LARGE_ADDRESS_AWARE: u16 = 0x20;

/// The supported build `dir` holds, and whether its large-address-aware flag is set, or why
/// it is not one. A build is recognized with or without the flag.
pub fn check_game(dir: &Path) -> Result<(&'static str, bool), String> {
    let exe = dir.join(EXE);
    let bytes = fs::read(&exe).map_err(|e| format!("{} cannot be read. Windows reported: {e}", exe.display()))?;
    let (hash, large) = build_hash(bytes)?;
    SUPPORTED
        .iter()
        .find(|(h, _)| *h == hash)
        .map(|(_, what)| (*what, large))
        .ok_or_else(|| format!("This {EXE} is not a version the mod supports. Its SHA-256 checksum, counted without the 4 GB memory setting, is {hash}."))
}

/// The SHA-256 of a program with its large-address-aware flag cleared, and whether the flag
/// was set.
fn build_hash(mut bytes: Vec<u8>) -> Result<(String, bool), String> {
    let at = characteristics_at(&bytes)?;
    let flags = u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    bytes[at..at + 2].copy_from_slice(&(flags & !LARGE_ADDRESS_AWARE).to_le_bytes());
    let hash = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    Ok((hash, flags & LARGE_ADDRESS_AWARE != 0))
}

/// Sets the large-address-aware flag on the game, first copying the program to the backup
/// folder unless a copy is already there; returns what it did.
fn set_large_address_aware(game: &Path, backup: &Path) -> Result<String, String> {
    let exe = game.join(EXE);
    let mut bytes = fs::read(&exe).map_err(|e| format!("{} cannot be read. Windows reported: {e}", exe.display()))?;
    let at = characteristics_at(&bytes)?;
    let flags = u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    if flags & LARGE_ADDRESS_AWARE != 0 {
        return Ok(format!("{EXE} can already use 4 GB of memory."));
    }
    let saved = backup.join(EXE);
    if !saved.is_file() {
        fs::create_dir_all(backup).map_err(|e| format!("{} cannot be created. Windows reported: {e}", backup.display()))?;
        fs::copy(&exe, &saved).map_err(|e| format!("{EXE} cannot be copied to {BACKUP_DIR}. Windows reported: {e}"))?;
    }
    bytes[at..at + 2].copy_from_slice(&(flags | LARGE_ADDRESS_AWARE).to_le_bytes());
    fs::write(&exe, &bytes).map_err(|e| format!("{EXE} cannot be changed. Close the game if it is running, then try again. Windows reported: {e}"))?;
    Ok(format!("{EXE} can now use 4 GB of memory, enough for the HD textures. The original program is saved in {BACKUP_DIR}."))
}

/// The mod payload folder beside this program.
pub fn payload_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("The setup cannot find its own folder. Windows reported: {e}"))?;
    let dir = exe.parent().map(|p| p.join("mod")).ok_or("The setup cannot find its own folder.")?;
    if dir.join("d3d9.dll").is_file() {
        Ok(dir)
    } else {
        Err(format!("The mod's files are missing. The setup looks for {}.", dir.join("d3d9.dll").display()))
    }
}

pub fn is_installed(game: &Path) -> bool {
    game.join(MANIFEST).is_file()
}

/// How the mod is present in a game folder.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Installed {
    /// No `vphd.ini` and no install list.
    No,
    /// Installed by this setup, which lists its files and removes them.
    BySetup,
    /// `vphd.ini` without this setup's list: put there by a mod manager or by hand, and removed
    /// the same way.
    Otherwise,
}

pub fn installed(game: &Path) -> Installed {
    if is_installed(game) {
        Installed::BySetup
    } else if game.join("vphd.ini").is_file() {
        Installed::Otherwise
    } else {
        Installed::No
    }
}

/// Gives the game 4 GB of address space for HD textures and installs nothing else, for a mod a
/// mod manager put in place; returns one line per action.
pub fn give_four_gb(game: &Path) -> Result<Vec<String>, String> {
    let (build, _) = check_game(game)?;
    let done = set_large_address_aware(game, &game.join(BACKUP_DIR))?;
    Ok(vec![format!("Game version: {build}."), done, "HD textures load the next time the game starts.".into()])
}

/// The game's save folder: gardens in `Saves`, settings profiles in `Profiles`.
pub fn saves_dir() -> Result<PathBuf, String> {
    match std::env::var_os("LOCALAPPDATA") {
        Some(local) => Ok(PathBuf::from(local).join("Saved Games").join("Microsoft Games").join("Viva Pinata")),
        None => Err("Windows does not report a LOCALAPPDATA folder, so the save folder cannot be found.".into()),
    }
}

/// Whether `game` has an `xlive.dll` this mod did not install, which the player may keep instead
/// of XLiveLessNess. An `xlive.dll` the mod's manifest lists is the mod's own XLiveLessNess.
pub fn foreign_xlive(game: &Path) -> Result<bool, String> {
    let manifest = game.join(MANIFEST);
    let ours = match fs::read_to_string(&manifest) {
        Ok(listed) => listed.lines().any(|l| l.trim() == "xlive.dll"),
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(format!("{} cannot be read. Windows reported: {e}", manifest.display())),
    };
    Ok(!ours && game.join("xlive.dll").is_file())
}

/// Whether `rel`, a path in the mod folder, is part of XLiveLessNess.
fn is_xlln_file(rel: &Path) -> bool {
    rel == Path::new("xlive.dll") || rel.components().next().is_some_and(|c| c.as_os_str().eq_ignore_ascii_case("XLiveLessNess"))
}

/// Every file under `root`, as paths relative to it.
fn files_under(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let dir = root.join(&rel);
        for entry in fs::read_dir(&dir).map_err(|e| format!("The files in {} cannot be listed. Windows reported: {e}", dir.display()))? {
            let entry = entry.map_err(|e| format!("The files in {} cannot be listed. Windows reported: {e}", dir.display()))?;
            let path = rel.join(entry.file_name());
            let kind = entry.file_type().map_err(|e| format!("{} cannot be checked. Windows reported: {e}", path.display()))?;
            if kind.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The text of `vphd.ini` for `o`.
pub fn ini_text(o: &Options) -> String {
    format!(
        "; VivaPinataHD settings, written by VivaPinataHD Setup. Changes take effect the next time the game starts.\n\
         ; The settings that take auto are picked for your graphics card, processor and screen each time the game starts.\n\
         \n\
         [render]\n\
         ; Render at this multiple of your screen size, then reduce the picture to fit the screen: 1 = off, 2 = 2x, 3 = 3x, or auto\n\
         supersample = {}\n\
         ; The screen mode to show: desktop (your screen's current mode) or WIDTHxHEIGHT\n\
         output = desktop\n\
         ; Anisotropic filtering, which keeps textures sharp at a distance and at an angle: 1 (off) to 16\n\
         anisotropy = {}\n\
         ; Enlarge the game's bloom and depth of field smoothly instead of in blocks\n\
         smooth_post_upscale = {}\n\
         \n\
         [game]\n\
         ; Raise the game's 1920x1200 limit and list every common resolution up to 3840 wide\n\
         unlock_resolutions = 1\n\
         ; 0 starts the game through its launcher. Starting it without the launcher (1) is not supported\n\
         launcher_bypass = 0\n\
         ; Models keep their full detail, and far objects stay drawn, out to this multiple of the game's distance: 1 = the game's, up to 16, or auto\n\
         detail_distance = {}\n\
         ; Run the game at its own 60 fps by asking Windows for a 1 ms timer (0 = near 30 fps on current Windows)\n\
         precise_timer = {}\n\
         \n\
         [shadows]\n\
         ; Draw shadows from shadow maps this many times the size of the game's 1344x1344 ones: 1 = the game's, up to 4, or auto\n\
         shadow_scale = {}\n\
         ; Shadows are drawn out to this multiple of the game's distance: 1 = the game's, up to 4, fractions allowed, or auto\n\
         shadow_distance = {}\n\
         ; Shadows stay sharp, and small objects keep their shadows, out to this multiple of the game's distance: 1 = the game's, up to 4, fractions allowed\n\
         shadow_near_distance = {}\n\
         ; Smooth shadow edges instead of the game's stepped ones (0 = the game's)\n\
         soft_shadows = {}\n\
         ; Fur layers on piñatas at the highest fur detail (the game draws 16): more is fuller, up to 64, or auto\n\
         fur_shells = {}\n\
         \n\
         [textures]\n\
         ; Load HD textures from VivaPinataHD\\textures (0 shows the game's own textures)\n\
         hd_textures = 1\n\
         ; Draw menu text from letters redrawn at four times the size the game draws them (0 = the game's)\n\
         sharp_text = {}\n\
         ; Log every texture load and copy each texture once to %LOCALAPPDATA%\\VivaPinataHD\\dump (for testing)\n\
         texture_dump = 0\n\
         \n\
         [effects]\n\
         ; Soft extra shade in creases, corners and under things, drawn by the bundled ReShade before the menus and labels (0 = off)\n\
         ambient_occlusion = {}\n\
         ; AMD's contrast-adaptive sharpening, drawn by the bundled ReShade before the menus and labels (0 = off)\n\
         sharpen = {}\n\
         \n\
         [input]\n\
         ; Keep the cursor lined up with the picture while supersampling\n\
         translate_cursor = {}\n\
         \n\
         [log]\n\
         ; Write what the mod does to %LOCALAPPDATA%\\VivaPinataHD\\vphd.log, for troubleshooting (0 = no log)\n\
         log = {}\n\
         ; Record every texture and draw in vphd.log and trace\\ (for testing; needs log = 1)\n\
         trace = 0\n",
        o.supersample,
        o.anisotropy,
        u8::from(o.smooth_post_upscale),
        o.detail_distance,
        u8::from(o.precise_timer),
        o.shadow_scale,
        o.shadow_distance,
        o.shadow_near_distance,
        u8::from(o.soft_shadows),
        o.fur_shells,
        u8::from(o.sharp_text),
        u8::from(o.ambient_occlusion),
        u8::from(o.sharpen),
        u8::from(o.translate_cursor),
        u8::from(o.log)
    )
}

/// Every setting in `o`, named as the window names it.
fn settings_text(o: &Options) -> String {
    let on = |b: bool| if b { "on" } else { "off" };
    let times = |n: u32| if n == 1 { "off".to_string() } else { format!("{n}×") };
    format!(
        "supersampling {}, texture filtering {}, model detail distance {}×, shadows {}×, shadow distance {}×, sharp shadow distance {}×, piñata fur {} layers, smooth 60 fps {}, soft shadow edges {}, sharp menu text {}, smooth bloom and depth of field {}, cursor lined up while supersampling {}, ambient occlusion {}, sharpening {}",
        times(o.supersample),
        times(o.anisotropy),
        o.detail_distance,
        o.shadow_scale,
        o.shadow_distance,
        o.shadow_near_distance,
        o.fur_shells,
        on(o.precise_timer),
        on(o.soft_shadows),
        on(o.sharp_text),
        on(o.smooth_post_upscale),
        on(o.translate_cursor),
        on(o.ambient_occlusion),
        on(o.sharpen)
    )
}

/// The folder where a mod manager's installer puts one settings file per choice. The renderer
/// reads these files before `vphd.ini`, which takes their place for any setting it names.
const SETTINGS_DIR: &str = "VivaPinataHD/settings";

/// The settings the mod uses, as `read_options` finds them.
pub struct Found {
    /// The settings, with those set to `auto` at the values picked for this PC.
    pub options: Options,
    /// A note for each value that could not be read.
    pub notes: Vec<String>,
    /// The window's names of the settings set to `auto`.
    pub autos: Vec<&'static str>,
}

/// The settings the mod uses, read as the renderer reads them: the files in
/// `VivaPinataHD\settings` and then `vphd.ini`, with settings set to `auto` shown at `picks`, or
/// `None` when there is neither a settings file nor a `vphd.ini`.
pub fn read_options(game: &Path, picks: &Picks) -> Result<Option<Found>, String> {
    let dir = game.join(SETTINGS_DIR);
    let mut sources = Vec::new();
    match fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|e| format!("The files in {} cannot be listed. Windows reported: {e}", dir.display()))?;
                if entry.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("ini")) {
                    sources.push((format!("VivaPinataHD\\settings\\{}", entry.file_name().to_string_lossy()), entry.path()));
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("The files in {} cannot be listed. Windows reported: {e}", dir.display())),
    }
    sources.sort();
    let ini = game.join("vphd.ini");
    if ini.is_file() {
        sources.push(("vphd.ini".to_string(), ini));
    }
    if sources.is_empty() {
        return Ok(None);
    }
    let mut found = Found { options: Options::default(), notes: Vec::new(), autos: Vec::new() };
    for (name, path) in sources {
        let text = fs::read_to_string(&path).map_err(|e| format!("{} cannot be read. Windows reported: {e}", path.display()))?;
        parse_options(&text, &name, picks, &mut found.options, &mut found.notes, &mut found.autos);
    }
    found.autos.sort_by_key(|name| AUTO_ORDER.iter().position(|o| o == name));
    Ok(Some(found))
}

/// The settings that take `auto`, by the window's names, in the window's order.
const AUTO_ORDER: [&str; 5] = ["supersampling", "model detail distance", "shadows", "shadow distance", "piñata fur"];

/// Records whether the setting the window calls `name` is set to `auto`.
fn mark_auto(autos: &mut Vec<&'static str>, name: &'static str, auto: bool) {
    autos.retain(|a| *a != name);
    if auto {
        autos.push(name);
    }
}

/// Reads the settings in `text`, from the file named `source`, into `o`: settings set to `auto`
/// take their value from `picks` and are listed in `autos` by the window's name, a value that
/// cannot be read leaves the setting as it was with a note, and settings the text leaves out keep
/// their earlier values.
fn parse_options(text: &str, source: &str, picks: &Picks, o: &mut Options, notes: &mut Vec<String>, autos: &mut Vec<&'static str>) {
    for raw in text.lines() {
        let Some(line) = raw.split(';').next().map(str::trim) else { continue };
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim().to_ascii_lowercase());
        let flag = matches!(value.as_str(), "1" | "true" | "yes" | "on");
        let auto = value == "auto";
        match key.as_str() {
            "supersample" if auto => {
                o.supersample = picks.supersample;
                mark_auto(autos, "supersampling", true);
            }
            "supersample" => match value.parse::<u32>() {
                Ok(n @ 1..=3) => {
                    o.supersample = n;
                    mark_auto(autos, "supersampling", false);
                }
                _ => notes.push(format!("In {source}, supersample is \"{value}\", which is not 1, 2, 3 or auto. The window shows {}× instead.", o.supersample)),
            },
            "anisotropy" => match value.parse::<u32>() {
                Ok(n @ 1..=16) => o.anisotropy = n,
                _ => notes.push(format!("In {source}, anisotropy is \"{value}\", which is not 1 to 16. The window shows {}× instead.", o.anisotropy)),
            },
            "shadow_scale" if auto => {
                o.shadow_scale = picks.shadow_scale;
                mark_auto(autos, "shadows", true);
            }
            "shadow_scale" => match value.parse::<u32>() {
                Ok(n @ 1..=4) => {
                    o.shadow_scale = n;
                    mark_auto(autos, "shadows", false);
                }
                _ => notes.push(format!("In {source}, shadow_scale is \"{value}\", which is not 1 to 4 or auto. The window shows {}× instead.", o.shadow_scale)),
            },
            "shadow_distance" if auto => {
                o.shadow_distance = picks.shadow_distance;
                mark_auto(autos, "shadow distance", true);
            }
            "shadow_distance" => match value.parse::<f32>() {
                Ok(n) if (1.0..=4.0).contains(&n) => {
                    o.shadow_distance = n;
                    mark_auto(autos, "shadow distance", false);
                }
                _ => notes.push(format!("In {source}, shadow_distance is \"{value}\", which is not 1 to 4 or auto. The window shows {}× instead.", o.shadow_distance)),
            },
            "shadow_near_distance" => match value.parse::<f32>() {
                Ok(n) if (1.0..=4.0).contains(&n) => o.shadow_near_distance = n,
                _ => notes.push(format!("In {source}, shadow_near_distance is \"{value}\", which is not 1 to 4. The window shows {}× instead.", o.shadow_near_distance)),
            },
            "detail_distance" if auto => {
                o.detail_distance = picks.detail_distance;
                mark_auto(autos, "model detail distance", true);
            }
            "detail_distance" => match value.parse::<f32>() {
                Ok(n) if (1.0..=16.0).contains(&n) => {
                    o.detail_distance = n;
                    mark_auto(autos, "model detail distance", false);
                }
                _ => notes.push(format!("In {source}, detail_distance is \"{value}\", which is not 1 to 16 or auto. The window shows {}× instead.", o.detail_distance)),
            },
            "fur_shells" if auto => {
                o.fur_shells = picks.fur_shells;
                mark_auto(autos, "piñata fur", true);
            }
            "fur_shells" => match value.parse::<u32>() {
                Ok(n @ 1..=64) => {
                    o.fur_shells = n;
                    mark_auto(autos, "piñata fur", false);
                }
                _ => notes.push(format!("In {source}, fur_shells is \"{value}\", which is not 1 to 64 or auto. The window shows {} layers instead.", o.fur_shells)),
            },
            "smooth_post_upscale" => o.smooth_post_upscale = flag,
            "ambient_occlusion" => o.ambient_occlusion = flag,
            "sharpen" => o.sharpen = flag,
            "sharp_text" => o.sharp_text = flag,
            "precise_timer" => o.precise_timer = flag,
            "soft_shadows" => o.soft_shadows = flag,
            "translate_cursor" => o.translate_cursor = flag,
            "log" => o.log = flag,
            _ => {}
        }
    }
}

/// Writes only `vphd.ini`; the mod must already be installed, by this setup or otherwise.
pub fn save_options(game: &Path, o: &Options) -> Result<Vec<String>, String> {
    if installed(game) == Installed::No {
        return Err("The mod is not installed here yet.".into());
    }
    fs::write(game.join("vphd.ini"), ini_text(o)).map_err(|e| format!("vphd.ini cannot be written. Windows reported: {e}"))?;
    Ok(vec![format!("Saved these settings: {}. They take effect the next time the game starts.", settings_text(o))])
}

/// "1 mod file" or "N mod files".
fn mod_files(n: usize) -> String {
    if n == 1 { "1 mod file".into() } else { format!("{n} mod files") }
}

/// Copies every file under `payload` into `game` and returns them as relative paths, first moving
/// the files the mod replaces into the backup folder on a first install. With `keep_xlive` the
/// XLiveLessNess files are not copied and `xlive.dll` and `xlive.ini` are neither backed up nor
/// replaced. Adds one line per action to `log`.
fn copy_mod(game: &Path, payload: &Path, keep_xlive: bool, log: &mut Vec<String>) -> Result<Vec<String>, String> {
    let backup = game.join(BACKUP_DIR);
    if !is_installed(game) {
        for name in REPLACED {
            if keep_xlive && matches!(name, "xlive.dll" | "xlive.ini") {
                continue;
            }
            let existing = game.join(name);
            if existing.is_file() {
                fs::create_dir_all(&backup).map_err(|e| format!("{} cannot be created. Windows reported: {e}", backup.display()))?;
                fs::rename(&existing, backup.join(name)).map_err(|e| format!("{name} cannot be moved to {BACKUP_DIR}. Windows reported: {e}"))?;
                log.push(format!("Backed up {name} to {BACKUP_DIR}."));
            }
        }
    }
    let mut installed = Vec::new();
    for rel in files_under(payload)? {
        if keep_xlive && is_xlln_file(&rel) {
            continue;
        }
        let dst = game.join(&rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{} cannot be created. Windows reported: {e}", parent.display()))?;
        }
        fs::copy(payload.join(&rel), &dst).map_err(|e| format!("{} cannot be copied. Windows reported: {e}", rel.display()))?;
        installed.push(rel.display().to_string());
    }
    log.push(format!("Copied {}.", mod_files(installed.len())));
    Ok(installed)
}

/// What the install does about Games for Windows LIVE.
#[derive(Clone, Debug, PartialEq)]
pub enum XliveChoice {
    /// Keep the game folder's xlive.dll and xlive.ini; XLiveLessNess is not installed.
    Keep,
    /// Install XLiveLessNess with this player name; an xlive.dll and xlive.ini already there go
    /// to the backup folder.
    XliveLessNess { name: String },
}

const XLLN_CONFIG: &str = "XLiveLessNess/xlln-config-1.ini";

/// The player name in the XLiveLessNess config in `game`, or `None` when XLiveLessNess is not there.
pub fn xlln_player(game: &Path) -> Result<Option<String>, String> {
    let path = game.join(XLLN_CONFIG);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(text.lines().find_map(|l| l.trim().strip_prefix("xlive_username_p1").map(|rest| rest.trim_start_matches([' ', '=']).trim().to_string()))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} cannot be read. Windows reported: {e}", path.display())),
    }
}

/// Sets the player name in the XLiveLessNess config in `game`; returns what it did.
pub fn set_player(game: &Path, name: &str) -> Result<String, String> {
    let path = game.join(XLLN_CONFIG);
    let text = fs::read_to_string(&path).map_err(|e| format!("{} cannot be read. Windows reported: {e}", path.display()))?;
    fs::write(&path, crate::xlive::with_username(&text, name)).map_err(|e| format!("{} cannot be written. Windows reported: {e}", path.display()))?;
    Ok(format!("XLiveLessNess signs in as {name}."))
}

/// Installs or updates the mod in `game`; returns one line per action.
pub fn install(game: &Path, o: &Options, xlive: &XliveChoice) -> Result<Vec<String>, String> {
    let mut log = Vec::new();
    let (build, _) = check_game(game)?;
    log.push(format!("Game version: {build}."));
    let payload = payload_dir()?;
    log.push(set_large_address_aware(game, &game.join(BACKUP_DIR))?);
    let mut installed = copy_mod(game, &payload, *xlive == XliveChoice::Keep, &mut log)?;
    match xlive {
        XliveChoice::Keep => log.push("Kept your xlive.dll and xlive.ini. XLiveLessNess was not installed.".into()),
        XliveChoice::XliveLessNess { name } => {
            log.push("Installed XLiveLessNess as xlive.dll. It works offline.".into());
            log.push(set_player(game, name)?);
        }
    }
    fs::write(game.join("vphd.ini"), ini_text(o)).map_err(|e| format!("vphd.ini cannot be written. Windows reported: {e}"))?;
    installed.push("vphd.ini".into());
    log.push(format!("Settings: {}.", settings_text(o)));
    fs::write(game.join(MANIFEST), installed.join("\n") + "\n").map_err(|e| format!("{MANIFEST} cannot be written. Windows reported: {e}"))?;
    log.push("Installed. Start the game from its usual shortcut.".into());
    Ok(log)
}

/// True when `dir` holds nothing.
fn is_empty_dir(dir: &Path) -> Result<bool, String> {
    let mut entries = fs::read_dir(dir).map_err(|e| format!("The files in {} cannot be listed. Windows reported: {e}", dir.display()))?;
    Ok(entries.next().is_none())
}

/// Removes every file the install listed and restores the backups; returns one line per action.
pub fn uninstall(game: &Path) -> Result<Vec<String>, String> {
    let mut log = Vec::new();
    let manifest = game.join(MANIFEST);
    let listed = fs::read_to_string(&manifest)
        .map_err(|e| format!("The mod is not installed here. {} cannot be read. Windows reported: {e}", manifest.display()))?;
    let mut removed = 0;
    let mut dirs = Vec::new();
    for rel in listed.lines().filter(|l| !l.trim().is_empty()) {
        let path = game.join(rel);
        match fs::remove_file(&path) {
            Ok(()) => removed += 1,
            Err(e) if e.kind() == ErrorKind::NotFound => log.push(format!("{rel} was already removed.")),
            Err(e) => return Err(format!("{rel} cannot be removed. Windows reported: {e}")),
        }
        let mut parent = Path::new(rel).parent();
        while let Some(dir) = parent.filter(|p| !p.as_os_str().is_empty()) {
            dirs.push(game.join(dir));
            parent = dir.parent();
        }
    }
    log.push(format!("Removed {}.", mod_files(removed)));
    // The bundled ReShade writes its settings, the mod's preset and its log into its folder while
    // the game runs; a ReShade this mod installed goes with those. Other files there, such as
    // screenshots taken with ReShade's key, stay.
    let reshade = game.join("VivaPinataHD").join("reshade");
    if listed.lines().any(|l| Path::new(l.trim()).starts_with("VivaPinataHD/reshade")) && reshade.is_dir() {
        for name in RESHADE_WRITES {
            match fs::remove_file(reshade.join(name)) {
                Ok(()) => log.push(format!("Removed {name}, which ReShade wrote while the game ran.")),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{name} in {} cannot be removed. Windows reported: {e}", reshade.display())),
            }
        }
    }
    dirs.sort_by(|a, b| b.components().count().cmp(&a.components().count()).then_with(|| a.cmp(b)));
    dirs.dedup();
    for d in dirs {
        if d.is_dir() && is_empty_dir(&d)? {
            fs::remove_dir(&d).map_err(|e| format!("The empty folder {} cannot be removed. Windows reported: {e}", d.display()))?;
        }
    }
    if reshade.is_dir() {
        let kept = files_under(&reshade)?.len();
        log.push(format!(
            "Kept {} in {}, which the mod did not install (such as screenshots taken with ReShade's key).",
            if kept == 1 { "1 file".to_string() } else { format!("{kept} files") },
            reshade.display()
        ));
    }
    // XLiveLessNess writes its own records (stats, achievements) into its folder while the game
    // runs; an XLiveLessNess this mod installed goes with everything in that folder.
    let xlln = game.join("XLiveLessNess");
    if listed.lines().any(|l| Path::new(l.trim()).starts_with("XLiveLessNess")) && xlln.is_dir() {
        let written = files_under(&xlln)?.len();
        fs::remove_dir_all(&xlln).map_err(|e| format!("{} cannot be removed. Windows reported: {e}", xlln.display()))?;
        log.push(format!(
            "Removed the {} XLiveLessNess wrote while the game ran.",
            if written == 1 { "1 record".to_string() } else { format!("{written} records") }
        ));
    }
    let backup = game.join(BACKUP_DIR);
    for name in REPLACED.into_iter().chain([EXE]) {
        let saved = backup.join(name);
        if saved.is_file() {
            fs::rename(&saved, game.join(name)).map_err(|e| format!("{name} cannot be put back. Windows reported: {e}"))?;
            log.push(format!("Put back your {name}."));
        }
    }
    if backup.is_dir() {
        fs::remove_dir(&backup).map_err(|e| format!("{BACKUP_DIR} cannot be removed. Windows reported: {e}"))?;
    }
    fs::remove_file(&manifest).map_err(|e| format!("{MANIFEST} cannot be removed. Windows reported: {e}"))?;
    log.push("Uninstalled. The game is back to how it was.".into());
    Ok(log)
}

#[cfg(test)]
mod tests {
    use super::{BACKUP_DIR, EXE, Installed, MANIFEST, Options, Picks, build_hash, copy_mod, foreign_xlive, ini_text, installed, parse_options, read_options, set_large_address_aware, set_player, uninstall, xlln_player};
    use std::fs;
    use std::path::{Path, PathBuf};

    fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// A mod folder with the renderer and XLiveLessNess, and an empty game folder, under a new
    /// folder for `name`.
    fn layout(name: &str) -> Result<(PathBuf, PathBuf, PathBuf), String> {
        let root = std::env::temp_dir().join(format!("vphd-setup-{name}-{}", std::process::id()));
        let (game, payload) = (root.join("game"), root.join("mod"));
        write(&payload.join("d3d9.dll"), b"renderer")?;
        write(&payload.join("xlive.dll"), b"xlln")?;
        write(&payload.join("XLiveLessNess").join("xlln-config-1.ini"), b"offline")?;
        fs::create_dir_all(&game).map_err(|e| e.to_string())?;
        Ok((root, game, payload))
    }

    #[test]
    fn a_pc_without_an_xlive_setup_gets_xlivelessness() -> Result<(), String> {
        let (root, game, payload) = layout("fresh")?;
        let foreign = foreign_xlive(&game)?;
        let installed = copy_mod(&game, &payload, foreign, &mut Vec::new())?;
        let xlive = fs::read(game.join("xlive.dll")).map_err(|e| e.to_string())?;
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        assert!(!foreign);
        assert_eq!(installed.len(), 3, "{installed:?}");
        assert_eq!(xlive, b"xlln");
        Ok(())
    }

    #[test]
    fn xlivelessness_gets_the_chosen_player_name() -> Result<(), String> {
        let (root, game, payload) = layout("player")?;
        copy_mod(&game, &payload, false, &mut Vec::new())?;
        let before = xlln_player(&game)?;
        set_player(&game, "Markus3fQzX7")?;
        let after = xlln_player(&game)?;
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        assert_eq!((before, after), (None, Some("Markus3fQzX7".to_string())), "the test config names no player until one is set");
        Ok(())
    }

    #[test]
    fn uninstall_removes_every_folder_the_install_emptied() -> Result<(), String> {
        let (root, game, _) = layout("uninstall")?;
        write(&game.join("VivaPinataHD").join("textures").join("a.dds"), b"texture")?;
        write(&game.join("d3d9.dll"), b"renderer")?;
        write(&game.join("Saves").join("kept.txt"), b"not the mod's")?;
        write(&game.join(MANIFEST), b"VivaPinataHD\\textures\\a.dds\nd3d9.dll\n")?;
        let log = uninstall(&game)?;
        let left = (game.join("VivaPinataHD").exists(), game.join("d3d9.dll").exists(), game.join("Saves").join("kept.txt").exists());
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        assert_eq!(left, (false, false, true), "{log:?}");
        Ok(())
    }

    #[test]
    fn uninstall_removes_the_records_xlivelessness_wrote() -> Result<(), String> {
        let (root, game, payload) = layout("xlln-records")?;
        let listed = copy_mod(&game, &payload, false, &mut Vec::new())?;
        write(&game.join(MANIFEST), listed.join("\n").as_bytes())?;
        write(&game.join("XLiveLessNess").join("profile").join("title").join("4D530841").join("Player1").join("stats.dat"), b"stats")?;
        let log = uninstall(&game)?;
        let left = game.join("XLiveLessNess").exists();
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        assert!(!left, "{log:?}");
        assert!(log.iter().any(|l| l == "Removed the 1 record XLiveLessNess wrote while the game ran."), "{log:?}");
        Ok(())
    }

    #[test]
    fn uninstall_removes_what_reshade_wrote_and_keeps_other_files_there() -> Result<(), String> {
        let (root, game, _) = layout("reshade-writes")?;
        let reshade = game.join("VivaPinataHD").join("reshade");
        write(&reshade.join("d3d9.dll"), b"reshade")?;
        write(&reshade.join("Shaders").join("CAS.fx"), b"shader")?;
        for name in ["ReShade.ini", "VivaPinataHD.ini", "ReShade.log"] {
            write(&reshade.join(name), b"written while the game ran")?;
        }
        write(&reshade.join("shot.png"), b"a screenshot")?;
        write(&game.join(MANIFEST), b"VivaPinataHD\\reshade\\d3d9.dll\nVivaPinataHD\\reshade\\Shaders\\CAS.fx\n")?;
        let log = uninstall(&game)?;
        let left: Vec<bool> = ["d3d9.dll", "Shaders", "ReShade.ini", "VivaPinataHD.ini", "ReShade.log", "shot.png"].iter().map(|n| reshade.join(n).exists()).collect();
        fs::remove_file(reshade.join("shot.png")).map_err(|e| e.to_string())?;
        write(&reshade.join("ReShade.log"), b"written again")?;
        write(&reshade.join("d3d9.dll"), b"reshade")?;
        write(&game.join(MANIFEST), b"VivaPinataHD\\reshade\\d3d9.dll\n")?;
        uninstall(&game)?;
        let gone = !game.join("VivaPinataHD").exists();
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        assert_eq!(left, [false, false, false, false, false, true], "{log:?}");
        assert!(log.iter().any(|l| l.starts_with("Kept 1 file in ")), "{log:?}");
        assert!(gone, "with nothing of the player's in it, the folder goes too");
        Ok(())
    }

    #[test]
    fn an_existing_xlivelessness_folder_stays_when_the_mod_did_not_install_it() -> Result<(), String> {
        let (root, game, _) = layout("xlln-not-ours")?;
        write(&game.join("d3d9.dll"), b"renderer")?;
        write(&game.join("XLiveLessNess").join("xlln-config-1.ini"), b"theirs")?;
        write(&game.join(MANIFEST), b"d3d9.dll\n")?;
        let log = uninstall(&game)?;
        let left = game.join("XLiveLessNess").join("xlln-config-1.ini").is_file();
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        assert!(left, "{log:?}");
        Ok(())
    }

    #[test]
    fn a_vphd_ini_without_the_install_list_is_installed_otherwise() -> Result<(), String> {
        let (root, game, _) = layout("installed")?;
        let empty = installed(&game);
        write(&game.join("vphd.ini"), b"[render]\n")?;
        let by_manager = installed(&game);
        write(&game.join(MANIFEST), b"vphd.ini\n")?;
        let by_setup = installed(&game);
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        assert_eq!((empty, by_manager, by_setup), (Installed::No, Installed::Otherwise, Installed::BySetup));
        Ok(())
    }

    #[test]
    fn an_existing_xlive_dll_is_kept_unmoved_and_xlivelessness_left_out() -> Result<(), String> {
        let (root, game, payload) = layout("kept")?;
        write(&game.join("xlive.dll"), b"stand-in")?;
        write(&game.join("xlive.ini"), b"[Player1]")?;
        let foreign = foreign_xlive(&game)?;
        let installed = copy_mod(&game, &payload, foreign, &mut Vec::new())?;
        let xlive = fs::read(game.join("xlive.dll")).map_err(|e| e.to_string())?;
        let (ini, backed_up, xlln_dir) = (game.join("xlive.ini").is_file(), game.join(BACKUP_DIR).join("xlive.dll").exists(), game.join("XLiveLessNess").exists());
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        assert!(foreign);
        assert_eq!(installed, vec!["d3d9.dll".to_string()]);
        assert_eq!(xlive, b"stand-in");
        assert!(ini && !backed_up && !xlln_dir, "xlive.ini kept {ini}, xlive.dll backed up {backed_up}, XLiveLessNess copied {xlln_dir}");
        Ok(())
    }

    #[test]
    fn the_mods_own_xlivelessness_is_not_foreign() -> Result<(), String> {
        let (root, game, _) = layout("ours")?;
        write(&game.join("xlive.dll"), b"xlln")?;
        write(&game.join(MANIFEST), b"d3d9.dll\nxlive.dll\nvphd.ini\n")?;
        let foreign = foreign_xlive(&game)?;
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        assert!(!foreign);
        Ok(())
    }

    /// The settings in `text` read as `vphd.ini` alone, with its notes.
    fn parse(text: &str) -> (Options, Vec<String>) {
        let (mut o, mut notes, mut autos) = (Options::default(), Vec::new(), Vec::new());
        parse_options(text, "vphd.ini", &Picks::TYPICAL, &mut o, &mut notes, &mut autos);
        (o, notes)
    }

    #[test]
    fn every_setting_reads_back_as_written() {
        let o = Options { supersample: 3, anisotropy: 8, smooth_post_upscale: false, translate_cursor: false, shadow_scale: 4, shadow_distance: 3.0, shadow_near_distance: 1.333, detail_distance: 2.5, fur_shells: 64, sharp_text: false, precise_timer: false, soft_shadows: false, log: true, ambient_occlusion: true, sharpen: true };
        let (read, notes) = parse(&ini_text(&o));
        assert!(read == o, "read back differently");
        assert!(notes.is_empty(), "notes: {notes:?}");
    }

    #[test]
    fn out_of_range_settings_keep_their_defaults_with_a_note() {
        let (read, notes) = parse("[shadows]\nshadow_scale = 9\nshadow_distance = 0.5\nshadow_near_distance = 4.5\nfur_shells = 0\n[game]\ndetail_distance = 20\n");
        assert!(read == Options::default(), "out-of-range values were taken");
        assert_eq!(notes.len(), 5, "notes: {notes:?}");
    }

    #[test]
    fn a_mod_manager_install_shows_its_choices_with_auto_at_the_picks_for_this_pc() -> Result<(), String> {
        let (root, game, _) = layout("settings")?;
        write(&game.join("VivaPinataHD").join("settings").join("fur_shells.ini"), b"fur_shells = auto")?;
        write(&game.join("VivaPinataHD").join("settings").join("shadow_scale.ini"), b"shadow_scale = auto")?;
        write(&game.join("VivaPinataHD").join("settings").join("soft_shadows.ini"), b"soft_shadows = 0")?;
        write(&game.join("VivaPinataHD").join("settings").join("supersample.ini"), b"supersample = 3")?;
        write(&game.join("vphd.ini"), b"; settings here take the place of the installer's\nshadow_scale = 2\n")?;
        let picks = Picks { supersample: 2, shadow_scale: 4, shadow_distance: 4.0, detail_distance: 16.0, fur_shells: 64 };
        let read = read_options(&game, &picks)?;
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        let Some(found) = read else { return Err("the settings were not found".into()) };
        let o = found.options;
        assert!(found.notes.is_empty(), "{:?}", found.notes);
        assert_eq!((o.supersample, o.shadow_scale, o.fur_shells, o.soft_shadows), (3, 2, 64, false), "vphd.ini is read last, and auto shows the picks");
        assert_eq!(found.autos, vec!["piñata fur"], "shadows stop being auto once vphd.ini sets them");
        Ok(())
    }

    #[test]
    fn the_auto_settings_are_listed_in_the_windows_order() -> Result<(), String> {
        let (root, game, _) = layout("auto-order")?;
        for key in ["detail_distance", "fur_shells", "shadow_distance", "shadow_scale", "supersample"] {
            write(&game.join("VivaPinataHD").join("settings").join(format!("{key}.ini")), format!("{key} = auto").as_bytes())?;
        }
        let read = read_options(&game, &Picks::TYPICAL)?;
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        let Some(found) = read else { return Err("the settings were not found".into()) };
        assert_eq!(found.autos, vec!["supersampling", "model detail distance", "shadows", "shadow distance", "piñata fur"]);
        Ok(())
    }

    #[test]
    fn a_game_folder_without_settings_has_none() -> Result<(), String> {
        let (root, game, _) = layout("no-settings")?;
        let read = read_options(&game, &Picks::TYPICAL)?;
        fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
        assert!(read.is_none());
        Ok(())
    }

    /// A minimal program image: MZ header pointing at a PE header with Characteristics 0x0103.
    fn program() -> Vec<u8> {
        let mut b = vec![0u8; 0x200];
        b[..2].copy_from_slice(b"MZ");
        b[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        b[0x96..0x98].copy_from_slice(&0x0103u16.to_le_bytes());
        b
    }

    #[test]
    fn a_build_hashes_the_same_with_and_without_the_flag() -> Result<(), String> {
        let mut flagged = program();
        flagged[0x96] = 0x23;
        let (plain, plain_large) = build_hash(program())?;
        let (hash, large) = build_hash(flagged)?;
        assert_eq!((hash, large, plain_large), (plain, true, false));
        Ok(())
    }

    #[test]
    fn the_flag_is_set_once_and_the_original_kept() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("vphd-setup-laa-{}", std::process::id()));
        let backup = dir.join(BACKUP_DIR);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        fs::write(dir.join(EXE), program()).map_err(|e| e.to_string())?;
        set_large_address_aware(&dir, &backup)?;
        let flagged = fs::read(dir.join(EXE)).map_err(|e| e.to_string())?;
        let kept = fs::read(backup.join(EXE)).map_err(|e| e.to_string())?;
        let again = set_large_address_aware(&dir, &backup)?;
        for file in [backup.join(EXE), dir.join(EXE)] {
            fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        for folder in [&backup, &dir] {
            fs::remove_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        assert_eq!(u16::from_le_bytes([flagged[0x96], flagged[0x97]]), 0x0123);
        assert_eq!(kept, program());
        assert!(again.contains("already"), "{again}");
        Ok(())
    }
}
