//! Builds the Viva Pinata HD release folder and its zip.
//!
//! usage: vphd-dist <out dir> <HD textures dir> <XLiveLessNess-v1.6.2.1-Release.zip>
//!        <ReShade_Setup_6.9.0_Addon.exe>
//!
//! `<out>\VivaPinataHD\` holds VivaPinataHD-Setup.exe, the `mod` folder the installer copies into
//! the game folder (the renderer `d3d9.dll`, every HD texture under `VivaPinataHD\textures`, the
//! bundled ReShade with its shaders under `VivaPinataHD\reshade`, and XLiveLessNess's `xlive.dll`
//! with its profile defaults and an offline config), the readme, and `licenses`.
//! `<out>\VivaPinataHD-<version>.zip` holds that folder. `<out>\VivaPinataHD-fomod\` and
//! `<out>\VivaPinataHD-<version>-fomod.zip` are the same files as a FOMOD package for mod
//! managers. Every zip entry is read back and compared with the file it came from. The programs
//! come from `target\i686-pc-windows-msvc\release` and their SHA-256 are printed. The
//! XLiveLessNess zip must be the official v1.6.2.1 release, and the ReShade setup the official
//! 6.9.0 add-on setup, each checked by SHA-256. Nothing already at any output path is replaced.

use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const XLLN_SHA256: &str = "6f6e0285211c9fbcd77eb12cfd2efe5860eb7e5e6262f7a3139f14edfebcbf94";
const XLLN_ROOT: &str = "XLiveLessNess-v1.6.2.1-Release/";
/// The official ReShade 6.9.0 setup with full add-on support (reshade.me), and the 32-bit library
/// inside it, which the release carries as `VivaPinataHD\reshade\d3d9.dll`.
const RESHADE_SETUP_SHA256: &str = "838cff900d7a3f43825ec53bdeb48cf16db0583096005b05d144f0336312bddc";
const RESHADE_DLL_SHA256: &str = "e1225ed83ba10bdc7f0e4fbded28fbfe514eb8f57da7b1b86b88b1d6a962f67f";

/// XLiveLessNess signed in as Player1 on a LIVE-enabled account shown as offline (an account that
/// is not LIVE-enabled makes the game ask to go on without achievements), with no network use, no
/// voice chat engine and no frame limit of its own (the game paces itself).
const XLLN_CONFIG: &str = "[XLLN-Config-Version:1.6.2.1]\n\
    xlive_net_disable = 1\n\
    xlive_broadcast_address = \n\
    xlive_xhv_engine_enabled = 0\n\
    xlive_fps_limit = 0\n\
    xlive_username_p1 = Player1\n\
    xlive_user_auto_login_p1 = 1\n\
    xlive_user_live_enabled_p1 = 1\n\
    xlive_user_online_enabled_p1 = 0\n";

/// One choice in a FOMOD group: its name, the value it gives the group's setting, whether the
/// installer preselects it, its description, and the warning it gets with another setting.
struct Choice {
    name: &'static str,
    value: &'static str,
    preselected: bool,
    description: &'static str,
    warn_with: Option<Warning>,
}

/// A choice that may not help while the setting `key` has the value `when`: the installer marks it
/// so, and with both chosen shows a page after the settings, titled `title`, that reads `note`.
#[derive(Clone, Copy)]
struct Warning {
    key: &'static str,
    when: &'static str,
    title: &'static str,
    note: &'static str,
}

/// A FOMOD group that sets one renderer setting. Each choice installs the one-line file
/// `VivaPinataHD\settings\<key>.ini` from the package's `settings\<key>\<value>.ini`.
struct Setting {
    group: &'static str,
    key: &'static str,
    choices: &'static [Choice],
}

const fn choice(name: &'static str, value: &'static str, preselected: bool, description: &'static str) -> Choice {
    Choice { name, value, preselected, description, warn_with: None }
}

/// A choice the installer warns about as `warning` describes.
const fn warned_choice(name: &'static str, value: &'static str, description: &'static str, warning: Warning) -> Choice {
    Choice { name, value, preselected: false, description, warn_with: Some(warning) }
}

/// The choice the renderer resolves from the graphics card, processor and screen each time the
/// game starts.
const AUTO_DETECTION: &str = "Auto detection";

/// The installer's first page: the picture settings, as the setup's window offers them.
const PICTURE: [Setting; 7] = [
    Setting {
        group: "Supersampling",
        key: "supersample",
        choices: &[
            choice(AUTO_DETECTION, "auto", true, "The mod picks off, 2× or 3× each time the game starts, from your graphics card's video memory and your screen size."),
            choice("Off", "1", false, "The game draws the picture at your screen size. All the other improvements stay on."),
            choice("2×", "2", false, "The game draws the picture at twice your screen size in each direction, then shrinks it to fit. Edges on fur, grass and fences look clean."),
            choice("3× (very fast graphics cards)", "3", false, "The game draws the picture at three times your screen size in each direction. This gives the cleanest edges and needs a very fast graphics card."),
        ],
    },
    Setting {
        group: "Texture filtering",
        key: "anisotropy",
        choices: &[
            choice("Off", "1", false, "The game filters textures its own way."),
            choice("4×", "4", false, "Textures stay sharper at a distance and at an angle than in the game."),
            choice("8×", "8", false, "Textures stay sharp at a distance and at an angle, a little less than at 16×."),
            choice("16×", "16", true, "Textures stay sharpest at a distance and at an angle."),
        ],
    },
    Setting {
        group: "Full model detail reaches",
        key: "detail_distance",
        choices: &[
            choice(AUTO_DETECTION, "auto", true, "The mod picks the distance each time the game starts, from your processor and your graphics card's video memory."),
            choice("Game", "1", false, "Models lose detail, fade and disappear at the game's own distances."),
            choice("2× farther", "2", false, "Models keep their full detail, and far objects stay drawn, out to twice the game's distance."),
            choice("4×", "4", false, "Models keep their full detail, and far objects stay drawn, out to four times the game's distance."),
            choice("8×", "8", false, "Models keep their full detail, and far objects stay drawn, out to eight times the game's distance. This needs a fast processor."),
            choice("16×", "16", false, "Models keep their full detail, and far objects stay drawn, out to sixteen times the game's distance. This needs a fast processor."),
        ],
    },
    Setting {
        group: "Shadows",
        key: "shadow_scale",
        choices: &[
            choice(AUTO_DETECTION, "auto", true, "The mod picks the shadow detail each time the game starts, from your graphics card's video memory."),
            choice("Game", "1", false, "Shadows are drawn from the game's own shadow maps."),
            choice("Sharper (2×)", "2", false, "Shadow maps twice the game's size give sharper shadow edges."),
            choice("Sharpest (3×)", "3", false, "Shadow maps three times the game's size give sharper shadow edges still."),
            choice("Ultra (4×)", "4", false, "Shadow maps four times the game's size give the sharpest shadow edges. This suits graphics cards with 8 GB of video memory or more."),
        ],
    },
    Setting {
        group: "Shadow reach",
        key: "shadow_distance",
        choices: &[
            choice(AUTO_DETECTION, "auto", true, "The mod picks how far shadows reach each time the game starts, from your graphics card's video memory."),
            choice("Game", "1", false, "Shadows reach as far as in the game."),
            choice("2× farther", "2", false, "Shadows reach twice as far as in the game."),
            choice("3×", "3", false, "Shadows reach three times as far as in the game."),
            choice("4×", "4", false, "Shadows reach four times as far as in the game."),
        ],
    },
    Setting {
        group: "Sharp shadows reach",
        key: "shadow_near_distance",
        choices: &[
            choice("Game", "1", true, "Shadows near the camera are as sharp as the game draws them, out to the game's distance."),
            choice("2× farther", "2", false, "Shadows stay sharp, and small objects keep their shadows, out to twice the game's distance. The same shadow map then covers more ground, so shadows near the camera look coarser."),
            choice("3×", "3", false, "Shadows stay sharp, and small objects keep their shadows, out to three times the game's distance. The same shadow map then covers more ground, so shadows near the camera look coarser."),
            choice("4×", "4", false, "Shadows stay sharp, and small objects keep their shadows, out to four times the game's distance. The same shadow map then covers more ground, so shadows near the camera look coarser."),
        ],
    },
    Setting {
        group: "Piñata fur",
        key: "fur_shells",
        choices: &[
            choice(AUTO_DETECTION, "auto", true, "The mod picks the fur layers each time the game starts, from your processor and your graphics card's video memory."),
            choice("Game (16 layers)", "16", false, "Piñatas get the game's 16 fur layers."),
            choice("Fuller (32)", "32", false, "Piñatas get 32 fur layers, for fuller fur."),
            choice("Fullest (64)", "64", false, "Piñatas get 64 fur layers, for the fullest fur. This needs a fast processor."),
        ],
    },
];

/// The installer's second page: the settings the setup's window shows as checkboxes.
const MORE: [Setting; 7] = [
    Setting {
        group: "Smooth 60 fps",
        key: "precise_timer",
        choices: &[
            choice("On", "1", true, "The game runs at its own 60 fps. The mod asks Windows for a 1 ms timer while the game runs."),
            choice("Off", "0", false, "The game keeps the default timer of Windows and runs near 30 fps on current Windows."),
        ],
    },
    Setting {
        group: "Soft shadow edges",
        key: "soft_shadows",
        choices: &[choice("On", "1", true, "Shadow edges are smooth."), choice("Off", "0", false, "Shadow edges are stepped, as in the game.")],
    },
    Setting {
        group: "Sharp menu text",
        key: "sharp_text",
        choices: &[
            choice("On", "1", true, "Menu text is drawn from letters redrawn at four times their size."),
            choice("Off", "0", false, "Menu text is drawn as the game draws it."),
        ],
    },
    Setting {
        group: "Smooth bloom and depth of field",
        key: "smooth_post_upscale",
        choices: &[
            choice("On", "1", true, "The game's glow and background blur are enlarged smoothly."),
            choice("Off", "0", false, "The game's glow and background blur are enlarged in blocks, as in the game."),
        ],
    },
    Setting {
        group: "Keep the cursor lined up while supersampling",
        key: "translate_cursor",
        choices: &[
            choice("On", "1", true, "The cursor stays on what it points at while supersampling."),
            choice("Off", "0", false, "The mod leaves the cursor to the game. While supersampling, the cursor can then point beside what you click."),
        ],
    },
    Setting {
        group: "Ambient occlusion (ReShade)",
        key: "ambient_occlusion",
        choices: &[
            choice("Off", "0", true, "The picture is shaded as the game shades it."),
            choice("On", "1", false, "Creases, corners and the ground under things get soft extra shade. The bundled ReShade draws it before the menus, labels and buttons, so those stay as the game draws them."),
        ],
    },
    Setting {
        group: "Sharpening (ReShade)",
        key: "sharpen",
        choices: &[
            choice("Off", "0", true, "The picture stays as smooth as supersampling makes it."),
            warned_choice(
                "On",
                "1",
                "AMD's contrast-adaptive sharpening brings out fine detail. The bundled ReShade draws it before the menus, labels and buttons, so those stay as the game draws them. At 3× supersampling it hardly shows, because the mod sharpens the large picture and shrinking it to your screen smooths most of the sharpening away. At 2× or with supersampling off it shows clearly.",
                Warning {
                    key: "supersample",
                    when: "3",
                    title: "Sharpening at 3× supersampling",
                    note: "You chose sharpening together with 3× supersampling. At 3× the mod sharpens the large picture, and shrinking it to your screen smooths most of the sharpening away, so it hardly shows. At 2× or with supersampling off it shows clearly. To turn sharpening off, go back to More settings. To keep it on, finish the installation.",
                },
            ),
        ],
    },
];

/// `text` with the characters XML gives a meaning escaped.
fn xml_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The FOMOD `<typeDescriptor>` of `c`: Recommended when preselected, otherwise Optional, or
/// CouldBeUsable while the setting it is warned with has that value.
fn type_descriptor(c: &Choice) -> String {
    let plain = if c.preselected { "Recommended" } else { "Optional" };
    match c.warn_with {
        None => format!("<typeDescriptor><type name=\"{plain}\" /></typeDescriptor>"),
        Some(Warning { key, when: value, .. }) => format!(
            "<typeDescriptor>\n                                <dependencyType>\n                                    <defaultType name=\"{plain}\" />\n                                    <patterns>\n                                        <pattern>\n                                            <dependencies operator=\"And\">\n                                                <flagDependency flag=\"{key}\" value=\"{value}\" />\n                                            </dependencies>\n                                            <type name=\"CouldBeUsable\" />\n                                        </pattern>\n                                    </patterns>\n                                </dependencyType>\n                            </typeDescriptor>"
        ),
    }
}

/// The FOMOD `<group>` elements for `settings`. Each choice also sets the flag named for its
/// setting to its value, for other choices' warnings.
fn setting_groups(settings: &[Setting]) -> String {
    let mut xml = String::new();
    for s in settings {
        xml.push_str(&format!("                <group name=\"{}\" type=\"SelectExactlyOne\">\n                    <plugins order=\"Explicit\">\n", xml_text(s.group)));
        for c in s.choices {
            xml.push_str(&format!(
                "                        <plugin name=\"{}\">\n                            <description>{}</description>\n                            <files>\n                                <file source=\"settings\\{}\\{}.ini\" destination=\"VivaPinataHD\\settings\\{}.ini\" />\n                            </files>\n                            <conditionFlags>\n                                <flag name=\"{}\">{}</flag>\n                            </conditionFlags>\n                            {}\n                        </plugin>\n",
                xml_text(c.name),
                xml_text(c.description),
                s.key,
                c.value,
                s.key,
                s.key,
                c.value,
                type_descriptor(c)
            ));
        }
        xml.push_str("                    </plugins>\n                </group>\n");
    }
    xml
}

/// One FOMOD `<installStep>` for each warned choice in `settings`, shown only while that choice and
/// the value it is warned with are both chosen. Its one entry installs nothing and cannot be
/// cleared; it shows the warning's note.
fn warning_steps(settings: &[Setting]) -> String {
    let mut xml = String::new();
    for s in settings {
        for c in s.choices {
            let Some(w) = c.warn_with else { continue };
            xml.push_str(&format!(
                "        <installStep name=\"{title}\">\n            <visible operator=\"And\">\n                <flagDependency flag=\"{}\" value=\"{}\" />\n                <flagDependency flag=\"{}\" value=\"{}\" />\n            </visible>\n            <optionalFileGroups order=\"Explicit\">\n                <group name=\"{title}\" type=\"SelectAll\">\n                    <plugins order=\"Explicit\">\n                        <plugin name=\"{}\">\n                            <description>{}</description>\n                            <conditionFlags>\n                                <flag name=\"{}_warning_shown\">1</flag>\n                            </conditionFlags>\n                            <typeDescriptor><type name=\"Required\" /></typeDescriptor>\n                        </plugin>\n                    </plugins>\n                </group>\n            </optionalFileGroups>\n        </installStep>\n",
                s.key,
                c.value,
                w.key,
                w.when,
                xml_text(&format!("{} stays {}", s.group, c.name.to_lowercase())),
                xml_text(w.note),
                s.key,
                title = xml_text(w.title),
            ));
        }
    }
    xml
}

/// The FOMOD installer for mod managers. Always installed: `core` (the renderer, the HD textures,
/// the setup for the 4 GB flag and settings, a `vphd.ini` that names no setting, the readme and
/// licenses). Chosen on two pages: one settings file per setting, and XLiveLessNess or the PC's
/// own xlive. A page with a warning's note follows when a warned choice and the value it is
/// warned with are both chosen.
fn fomod_module_config() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <config xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"http://qconsulting.ca/fo3/ModConfig5.0.xsd\">\n    \
             <moduleName>Viva Piñata HD</moduleName>\n    \
             <requiredInstallFiles>\n        \
                 <folder source=\"core\" destination=\"\" />\n    \
             </requiredInstallFiles>\n    \
             <installSteps order=\"Explicit\">\n        \
                 <installStep name=\"Picture\">\n            \
                     <optionalFileGroups order=\"Explicit\">\n\
         {}            </optionalFileGroups>\n        \
                 </installStep>\n        \
                 <installStep name=\"More settings\">\n            \
                     <optionalFileGroups order=\"Explicit\">\n\
         {}{XLIVE_GROUP}            </optionalFileGroups>\n        \
                 </installStep>\n\
         {}{}    </installSteps>\n\
         </config>\n",
        setting_groups(&PICTURE),
        setting_groups(&MORE),
        warning_steps(&PICTURE),
        warning_steps(&MORE)
    )
}

/// The FOMOD group that installs XLiveLessNess or keeps the PC's own xlive.
const XLIVE_GROUP: &str = r#"                <group name="Games for Windows LIVE" type="SelectExactlyOne">
                    <plugins order="Explicit">
                        <plugin name="Install XLiveLessNess (offline)">
                            <description>The game needs an xlive.dll to start, and the servers of Games for Windows LIVE are gone. XLiveLessNess replaces it. It works offline and signs in as Player1. The game locks each garden to the account that saved it. To open gardens saved under an offline account, run VivaPinataHD-Setup.exe from the game folder once, choose that account and click Save settings. Gardens of an online account, one linked to an Xbox Live gamertag, need the xlive.dll they were saved with.</description>
                            <files>
                                <file source="xlivelessness\xlive.dll" destination="xlive.dll" />
                                <folder source="xlivelessness\XLiveLessNess" destination="XLiveLessNess" />
                            </files>
                            <typeDescriptor><type name="Recommended" /></typeDescriptor>
                        </plugin>
                        <plugin name="Keep my xlive.dll">
                            <description>Choose this when the game folder already has an xlive.dll you want to go on using, or when your gardens were saved under an online account. Your gardens then open as before.</description>
                            <conditionFlags>
                                <flag name="xlive">kept</flag>
                            </conditionFlags>
                            <typeDescriptor><type name="Optional" /></typeDescriptor>
                        </plugin>
                    </plugins>
                </group>
"#;

/// The FOMOD's description of the mod.
fn fomod_info() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<fomod>
    <Name>Viva Piñata HD</Name>
    <Author>MarkusMcNugen</Author>
    <Version MachineVersion="{VERSION}">{VERSION}</Version>
    <Description>Viva Piñata HD makes the Windows release of Viva Piñata sharper and smoother without changing its art. It adds supersampling, HD textures, sharper shadows, fuller fur and a steady 60 fps. The HD textures need the game to use 4 GB of memory, and a mod manager cannot set that. Run VivaPinataHD-Setup.exe from the game folder once and choose Give the game 4 GB of memory.</Description>
    <Groups>
        <element>Visuals and Graphics</element>
    </Groups>
</fomod>
"#
    )
}

/// The `vphd.ini` the FOMOD always installs. It names no setting, so the installer's choices in
/// `VivaPinataHD\settings` apply; the setup's Save settings writes into it, so the mod manager
/// removes the saved settings with the mod.
const FOMOD_INI: &str = "; VivaPinataHD settings. The choices made in your mod manager's installer are in VivaPinataHD\\settings.\n\
     ; A setting written here takes the place of the installer's choice. To see or change them all, run VivaPinataHD-Setup.exe in the game folder.\n";

/// The one-line settings file a FOMOD choice installs.
fn setting_file(key: &str, value: &str) -> String {
    format!("{key} = {value}\n")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_of(path: &Path) -> Result<String, String> {
    let mut file = BufReader::new(File::open(path).map_err(|e| format!("{}: {e}", path.display()))?);
    let mut hasher = Sha256::new();
    let mut block = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut block).map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            return Ok(hex(&hasher.finalize()));
        }
        hasher.update(&block[..n]);
    }
}

/// Every file under `root`, as paths relative to it, sorted.
fn files_under(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let dir = root.join(&rel);
        for entry in fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            let path = rel.join(entry.file_name());
            let kind = entry.file_type().map_err(|e| format!("{}: {e}", path.display()))?;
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

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn copy_file(from: &Path, to: &Path) -> Result<u64, String> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let copied = fs::copy(from, to).map_err(|e| format!("{} to {}: {e}", from.display(), to.display()))?;
    let source = fs::metadata(from).map_err(|e| format!("{}: {e}", from.display()))?.len();
    if copied != source {
        return Err(format!("{}: copied {copied} of {source} bytes", from.display()));
    }
    Ok(copied)
}

/// The bundled ReShade's files, as (path in the release, bytes): `ReShade32.dll` from the official
/// setup (a program with a zip appended) as `mod/VivaPinataHD/reshade/d3d9.dll`, the shaders in
/// the repository's `reshade/Shaders`, and their licenses from `reshade/licenses` into `licenses`.
/// The setup and the library are checked by SHA-256.
fn reshade_files(setup: &Path, repo: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let bytes = fs::read(setup).map_err(|e| format!("{}: {e}", setup.display()))?;
    let digest = hex(&Sha256::digest(&bytes));
    if digest != RESHADE_SETUP_SHA256 {
        return Err(format!("{} has SHA-256 {digest}, not the official ReShade 6.9.0 add-on setup's {RESHADE_SETUP_SHA256}", setup.display()));
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("{}: {e}", setup.display()))?;
    let mut dll = Vec::new();
    archive
        .by_name("ReShade32.dll")
        .map_err(|e| format!("{} has no ReShade32.dll: {e}", setup.display()))?
        .read_to_end(&mut dll)
        .map_err(|e| format!("ReShade32.dll: {e}"))?;
    let digest = hex(&Sha256::digest(&dll));
    if digest != RESHADE_DLL_SHA256 {
        return Err(format!("ReShade32.dll in {} has SHA-256 {digest}, not {RESHADE_DLL_SHA256}", setup.display()));
    }
    let mut out = vec![("mod/VivaPinataHD/reshade/d3d9.dll".to_string(), dll)];
    for (from, to) in [("Shaders", "mod/VivaPinataHD/reshade/Shaders"), ("licenses", "licenses")] {
        let dir = repo.join("reshade").join(from);
        let files = files_under(&dir)?;
        if files.is_empty() {
            return Err(format!("{} holds no files", dir.display()));
        }
        for rel in files {
            let data = fs::read(dir.join(&rel)).map_err(|e| format!("{}: {e}", dir.join(&rel).display()))?;
            out.push((format!("{to}/{}", rel.to_string_lossy().replace('\\', "/")), data));
        }
    }
    Ok(out)
}

/// The files the release takes from the XLiveLessNess zip, as (path in the release, bytes):
/// `xlive.dll` and the profile defaults into `mod`, its license and readme into `licenses`.
fn xlln_files(zip_path: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let bytes = fs::read(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let digest = hex(&Sha256::digest(&bytes));
    if digest != XLLN_SHA256 {
        return Err(format!("{} has SHA-256 {digest}, not the official v1.6.2.1 release's {XLLN_SHA256}", zip_path.display()));
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("{} entry {i}: {e}", zip_path.display()))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().map_err(|e| format!("{} entry {i}: {e}", zip_path.display()))?.to_string();
        let Some(rel) = name.strip_prefix(XLLN_ROOT) else { return Err(format!("{} holds {name}, outside {XLLN_ROOT}", zip_path.display())) };
        let target = match rel {
            "xlive.dll" => "mod/xlive.dll".to_string(),
            "LICENSE.md" => "licenses/XLiveLessNess-LICENSE.md".to_string(),
            "README.md" => "licenses/XLiveLessNess-README.md".to_string(),
            defaults if defaults.starts_with("XLiveLessNess/profile/defaults/") => format!("mod/{defaults}"),
            _ => continue,
        };
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| format!("{name}: {e}"))?;
        out.push((target, data));
    }
    for needed in ["mod/xlive.dll", "licenses/XLiveLessNess-LICENSE.md", "licenses/XLiveLessNess-README.md"] {
        if !out.iter().any(|(t, _)| t == needed) {
            return Err(format!("{} has no {needed}", zip_path.display()));
        }
    }
    if !out.iter().any(|(t, _)| t.starts_with("mod/XLiveLessNess/profile/defaults/")) {
        return Err(format!("{} has no profile defaults", zip_path.display()));
    }
    out.push(("mod/XLiveLessNess/xlln-config-1.ini".to_string(), XLLN_CONFIG.as_bytes().to_vec()));
    Ok(out)
}

/// The zip entry name of `rel` under `top`, or at the archive's root when `top` is empty.
fn entry_name(top: &str, rel: &Path) -> String {
    let rel = rel.to_string_lossy().replace('\\', "/");
    if top.is_empty() { rel } else { format!("{top}/{rel}") }
}

/// Writes every file under `stage` into a new zip at `zip_path`, under `top/` (at the root when
/// `top` is empty), and returns the number of entries.
fn write_zip(stage: &Path, top: &str, zip_path: &Path) -> Result<usize, String> {
    let file = File::create_new(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let mut writer = ZipWriter::new(BufWriter::new(file));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let files = files_under(stage)?;
    for rel in &files {
        let name = entry_name(top, rel);
        writer.start_file(name.as_str(), options).map_err(|e| format!("{name}: {e}"))?;
        let mut source = BufReader::new(File::open(stage.join(rel)).map_err(|e| format!("{}: {e}", rel.display()))?);
        io::copy(&mut source, &mut writer).map_err(|e| format!("{name}: {e}"))?;
    }
    writer.finish().map_err(|e| format!("{}: {e}", zip_path.display()))?;
    Ok(files.len())
}

/// Reads every entry of the zip at `zip_path` back and compares it with the staged file it came
/// from, byte for byte; returns the number compared.
fn verify_zip(stage: &Path, top: &str, zip_path: &Path) -> Result<usize, String> {
    let file = File::open(zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let mut archive = ZipArchive::new(BufReader::new(file)).map_err(|e| format!("{}: {e}", zip_path.display()))?;
    let staged = files_under(stage)?;
    if archive.len() != staged.len() {
        return Err(format!("{} holds {} entries for {} staged files", zip_path.display(), archive.len(), staged.len()));
    }
    for rel in &staged {
        let name = entry_name(top, rel);
        let mut entry = archive.by_name(&name).map_err(|e| format!("{name}: {e}"))?;
        let mut packed = Vec::new();
        entry.read_to_end(&mut packed).map_err(|e| format!("{name}: {e}"))?;
        let original = fs::read(stage.join(rel)).map_err(|e| format!("{}: {e}", rel.display()))?;
        if packed != original {
            return Err(format!("{name} reads back different from the staged file"));
        }
    }
    Ok(staged.len())
}

/// Every `source="..."` path in the FOMOD installer `config` that is missing from `fomod`.
fn missing_fomod_sources(config: &str, fomod: &Path) -> Vec<String> {
    config
        .split("source=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|source| !fomod.join(source.replace('\\', "/")).exists())
        .map(str::to_string)
        .collect()
}

/// Stages the FOMOD package in `fomod` from the release staged in `stage`: `core` has the
/// renderer, the HD textures, the setup, `vphd.ini`, the readme and the licenses,
/// `xlivelessness` the XLiveLessNess files, `settings\<key>\<value>.ini` one file per choice, and
/// `fomod` the installer. Files from the release are hard links to it; returns the number of
/// files staged.
fn stage_fomod(stage: &Path, fomod: &Path) -> Result<usize, String> {
    let link = |from: &Path, to: &Path| -> Result<(), String> {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::hard_link(from, to).map_err(|e| format!("{} to {}: {e}", from.display(), to.display()))
    };
    let core = fomod.join("core");
    link(&stage.join("VivaPinataHD-Setup.exe"), &core.join("VivaPinataHD-Setup.exe"))?;
    link(&stage.join("README.md"), &core.join("VivaPinataHD").join("README.md"))?;
    for rel in files_under(&stage.join("licenses"))? {
        link(&stage.join("licenses").join(&rel), &core.join("VivaPinataHD").join("licenses").join(&rel))?;
    }
    for rel in files_under(&stage.join("mod"))? {
        let first = rel.components().next().map(|c| c.as_os_str().to_string_lossy().to_string());
        let to = match first.as_deref() {
            Some("d3d9.dll" | "VivaPinataHD") => core.join(&rel),
            Some("xlive.dll" | "XLiveLessNess") => fomod.join("xlivelessness").join(&rel),
            Some(other) => return Err(format!("the release's mod folder holds {other}, which the FOMOD does not place")),
            None => return Err("the release's mod folder lists an empty path".into()),
        };
        link(&stage.join("mod").join(&rel), &to)?;
    }
    write_file(&core.join("vphd.ini"), FOMOD_INI.as_bytes())?;
    for s in PICTURE.iter().chain(&MORE) {
        for c in s.choices {
            write_file(&fomod.join("settings").join(s.key).join(format!("{}.ini", c.value)), setting_file(s.key, c.value).as_bytes())?;
        }
    }
    let config = fomod_module_config();
    write_file(&fomod.join("fomod").join("info.xml"), fomod_info().as_bytes())?;
    write_file(&fomod.join("fomod").join("ModuleConfig.xml"), config.as_bytes())?;
    let missing = missing_fomod_sources(&config, fomod);
    if !missing.is_empty() {
        return Err(format!("the FOMOD installer names files that are not staged: {}", missing.join(", ")));
    }
    Ok(files_under(fomod)?.len())
}

fn run(out: &Path, textures: &Path, xlln_zip: &Path, reshade_setup: &Path) -> Result<(), String> {
    let release = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("target").join("i686-pc-windows-msvc").join("release");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let stage = out.join("VivaPinataHD");
    let zip_path = out.join(format!("VivaPinataHD-{VERSION}.zip"));
    let fomod_stage = out.join("VivaPinataHD-fomod");
    let fomod_zip = out.join(format!("VivaPinataHD-{VERSION}-fomod.zip"));
    let vortex_zip = out.join("Vortex-extension-Viva-Pinata.zip");
    for existing in [&stage, &zip_path, &fomod_stage, &fomod_zip, &vortex_zip] {
        if existing.exists() {
            return Err(format!("{} already exists; move it away first", existing.display()));
        }
    }
    let xlln = xlln_files(xlln_zip)?;
    let reshade = reshade_files(reshade_setup, &repo)?;
    let dds = files_under(textures)?;
    let other: Vec<String> = dds
        .iter()
        .filter(|p| !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dds")))
        .map(|p| p.display().to_string())
        .collect();
    if !other.is_empty() {
        return Err(format!("{} holds {} files that are not DDS: {}", textures.display(), other.len(), other.join(", ")));
    }
    if dds.is_empty() {
        return Err(format!("{} holds no DDS files", textures.display()));
    }
    for (program, to) in [("VivaPinataHD-Setup.exe", "VivaPinataHD-Setup.exe"), ("d3d9.dll", "mod/d3d9.dll")] {
        let from = release.join(program);
        copy_file(&from, &stage.join(to))?;
        println!("{to}: SHA-256 {}", sha256_of(&stage.join(to))?);
    }
    let font = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("vphd-setup").join("assets").join("ComicNeue-OFL.txt");
    copy_file(&font, &stage.join("licenses").join("ComicNeue-OFL.txt"))?;
    for (from, to) in [("LICENSE-MIT", "VivaPinataHD-LICENSE-MIT.txt"), ("LICENSE-APACHE", "VivaPinataHD-LICENSE-APACHE.txt")] {
        copy_file(&repo.join(from), &stage.join("licenses").join(to))?;
    }
    copy_file(&repo.join("README.md"), &stage.join("README.md"))?;
    for (to, bytes) in &xlln {
        write_file(&stage.join(to), bytes)?;
    }
    println!("XLiveLessNess: {} files from the official release, and the offline config", xlln.len() - 1);
    for (to, bytes) in &reshade {
        write_file(&stage.join(to), bytes)?;
    }
    println!("ReShade: ReShade32.dll from the official 6.9.0 add-on setup, and {} shader and license files", reshade.len() - 1);
    let mut bytes = 0u64;
    for rel in &dds {
        bytes += copy_file(&textures.join(rel), &stage.join("mod").join("VivaPinataHD").join("textures").join(rel))?;
    }
    println!("HD textures: {} DDS files, {bytes} bytes", dds.len());
    let written = write_zip(&stage, "VivaPinataHD", &zip_path)?;
    let checked = verify_zip(&stage, "VivaPinataHD", &zip_path)?;
    let size = fs::metadata(&zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?.len();
    println!("{}: {written} files, {size} bytes, {checked} read back identical, SHA-256 {}", zip_path.display(), sha256_of(&zip_path)?);
    let staged = stage_fomod(&stage, &fomod_stage)?;
    let written = write_zip(&fomod_stage, "", &fomod_zip)?;
    let checked = verify_zip(&fomod_stage, "", &fomod_zip)?;
    let size = fs::metadata(&fomod_zip).map_err(|e| format!("{}: {e}", fomod_zip.display()))?.len();
    println!(
        "{}: {staged} files staged, {written} written, {size} bytes, {checked} read back identical, SHA-256 {}",
        fomod_zip.display(),
        sha256_of(&fomod_zip)?
    );
    let vortex = repo.join("vortex");
    let written = write_zip(&vortex, "", &vortex_zip)?;
    let checked = verify_zip(&vortex, "", &vortex_zip)?;
    println!("{}: {written} files, {checked} read back identical, SHA-256 {}", vortex_zip.display(), sha256_of(&vortex_zip)?);
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [out, textures, xlln, reshade] = args.as_slice() else {
        eprintln!("usage: vphd-dist <out dir> <HD textures dir> <XLiveLessNess-v1.6.2.1-Release.zip> <ReShade_Setup_6.9.0_Addon.exe>");
        return ExitCode::from(2);
    };
    match run(out, textures, xlln, reshade) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("vphd-dist: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AUTO_DETECTION, MORE, PICTURE, stage_fomod, verify_zip, write_zip};
    use std::fs;

    #[test]
    fn the_fomod_places_every_release_file_and_every_file_its_installer_names() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("vphd-dist-fomod-{}", std::process::id()));
        let stage = dir.join("stage");
        let files = [
            "VivaPinataHD-Setup.exe",
            "README.md",
            "licenses/ComicNeue-OFL.txt",
            "mod/d3d9.dll",
            "mod/VivaPinataHD/textures/a.dds",
            "mod/VivaPinataHD/reshade/d3d9.dll",
            "mod/xlive.dll",
            "mod/XLiveLessNess/xlln-config-1.ini",
        ];
        for rel in files {
            let path = stage.join(rel);
            fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
            fs::write(&path, rel.as_bytes()).map_err(|e| e.to_string())?;
        }
        let staged = stage_fomod(&stage, &dir.join("fomod"))?;
        let placed: Vec<bool> = [
            "core/VivaPinataHD-Setup.exe",
            "core/VivaPinataHD/README.md",
            "core/VivaPinataHD/licenses/ComicNeue-OFL.txt",
            "core/d3d9.dll",
            "core/VivaPinataHD/textures/a.dds",
            "core/VivaPinataHD/reshade/d3d9.dll",
            "xlivelessness/xlive.dll",
            "xlivelessness/XLiveLessNess/xlln-config-1.ini",
            "core/vphd.ini",
            "settings/supersample/auto.ini",
            "settings/translate_cursor/0.ini",
            "fomod/ModuleConfig.xml",
        ]
        .iter()
        .map(|rel| dir.join("fomod").join(rel).is_file())
        .collect();
        let auto = fs::read_to_string(dir.join("fomod").join("settings").join("fur_shells").join("auto.ini")).map_err(|e| e.to_string())?;
        fs::write(stage.join("mod").join("stray.txt"), b"?").map_err(|e| e.to_string())?;
        let stray = stage_fomod(&stage, &dir.join("fomod2"));
        fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let choices: usize = PICTURE.iter().chain(&MORE).map(|s| s.choices.len()).sum();
        assert_eq!(staged, 8 + 1 + choices + 2, "8 release files, vphd.ini, one settings file per choice and 2 installer files");
        assert!(placed.iter().all(|p| *p), "{placed:?}");
        assert_eq!(auto, "fur_shells = auto\n");
        assert!(stray.is_err_and(|e| e.contains("stray.txt")), "a release file the FOMOD does not place is refused");
        Ok(())
    }

    #[test]
    fn every_group_preselects_one_choice_and_the_hardware_settings_preselect_auto_detection() {
        for s in PICTURE.iter().chain(&MORE) {
            let preselected: Vec<&str> = s.choices.iter().filter(|c| c.preselected).map(|c| c.name).collect();
            assert_eq!(preselected.len(), 1, "{}: {preselected:?}", s.group);
            let auto = s.choices.iter().any(|c| c.value == "auto");
            let hardware = matches!(s.key, "supersample" | "shadow_scale" | "shadow_distance" | "detail_distance" | "fur_shells");
            assert_eq!(auto, hardware, "{}: auto is offered exactly for the settings the renderer can pick", s.group);
            if hardware {
                assert_eq!(preselected, vec![AUTO_DETECTION], "{}", s.group);
            }
        }
    }

    #[test]
    fn sharpening_is_marked_as_one_that_may_not_help_at_3x_supersampling() {
        let config = super::fomod_module_config();
        assert!(config.contains("<flag name=\"supersample\">3</flag>"), "the 3× choice sets the flag");
        assert_eq!(
            config.matches("<flagDependency flag=\"supersample\" value=\"3\" />").count(),
            2,
            "sharpening's On choice and the warning page depend on it, nothing else"
        );
        assert_eq!(config.matches("<type name=\"CouldBeUsable\" />").count(), 1);
        let Some(group) = config.split("<group name=\"Sharpening (ReShade)\"").nth(1) else { panic!("the FOMOD has no Sharpening (ReShade) group") };
        let Some(on) = group.split("<plugin name=\"On\">").nth(1) else { panic!("the Sharpening (ReShade) group has no On choice") };
        assert!(on.contains("CouldBeUsable") && on.contains("At 3× supersampling it hardly shows"), "{on}");
    }

    #[test]
    fn a_warning_page_follows_the_settings_only_for_sharpening_with_3x_supersampling() {
        let config = super::fomod_module_config();
        assert_eq!(config.matches("<installStep ").count(), 3, "Picture, More settings and the one warning page");
        let Some(page) = config.split("<installStep name=\"Sharpening at 3× supersampling\">").nth(1) else {
            panic!("the FOMOD has no sharpening warning page")
        };
        let Some(page) = page.split("</installStep>").next() else { panic!("the warning page is not closed") };
        let Some(visible) = page.split("</visible>").next() else { panic!("the warning page has no visible condition") };
        assert!(visible.contains("<visible operator=\"And\">"), "{visible}");
        assert!(visible.contains("<flagDependency flag=\"sharpen\" value=\"1\" />"), "{visible}");
        assert!(visible.contains("<flagDependency flag=\"supersample\" value=\"3\" />"), "{visible}");
        assert!(page.contains("<type name=\"Required\" />") && !page.contains("<files>"), "the page's entry installs nothing: {page}");
        assert!(page.contains("To turn sharpening off, go back to More settings."), "{page}");
        let Some(more) = config.split("<installStep name=\"More settings\">").nth(1) else { panic!("the FOMOD has no More settings page") };
        assert!(more.contains("<installStep name=\"Sharpening at 3× supersampling\">"), "the warning page comes after More settings");
    }

    #[test]
    fn a_staged_folder_zips_and_reads_back_and_a_changed_file_is_caught() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("vphd-dist-test-{}", std::process::id()));
        let stage = dir.join("stage");
        let nested = stage.join("mod").join("VivaPinataHD").join("textures");
        fs::create_dir_all(&nested).map_err(|e| e.to_string())?;
        fs::write(stage.join("setup.exe"), b"program").map_err(|e| e.to_string())?;
        fs::write(nested.join("a.dds"), vec![7u8; 70_000]).map_err(|e| e.to_string())?;
        let zip_path = dir.join("out.zip");
        let written = write_zip(&stage, "Top", &zip_path)?;
        let checked = verify_zip(&stage, "Top", &zip_path)?;
        fs::write(stage.join("setup.exe"), b"changed").map_err(|e| e.to_string())?;
        let caught = verify_zip(&stage, "Top", &zip_path);
        fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        assert_eq!((written, checked), (2, 2));
        assert_eq!(caught, Err("Top/setup.exe reads back different from the staged file".to_string()));
        Ok(())
    }
}
