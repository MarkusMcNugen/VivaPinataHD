<div align="center">

<img src="https://raw.githubusercontent.com/MarkusMcNugen/VivaPinataHD/main/images/logo.png" alt="Viva Piñata HD logo" width="600"/>

# Viva Piñata HD

**Viva Piñata for Windows, sharper and smoother without changing its art.**

[![Nexus Mods](https://img.shields.io/badge/Nexus%20Mods-Viva%20Pi%C3%B1ata%20HD-d98f40?style=flat-square)](https://www.nexusmods.com/vivapinata/mods/12)
[![GitHub release](https://img.shields.io/github/v/release/MarkusMcNugen/VivaPinataHD?style=flat-square)](https://github.com/MarkusMcNugen/VivaPinataHD/releases/latest)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square)](#credits-and-licenses)
[![Game: Viva Piñata 1.0 for Windows](https://img.shields.io/badge/game-Viva%20Pi%C3%B1ata%201.0%20for%20Windows-0078D6?style=flat-square)](#requirements)

**[Download on Nexus Mods](https://www.nexusmods.com/vivapinata/mods/12)** | [Latest release](https://github.com/MarkusMcNugen/VivaPinataHD/releases/latest) | [Quick start](#quick-start) | [Settings](#settings) | [Changelog](https://github.com/MarkusMcNugen/VivaPinataHD/blob/main/CHANGELOG.md)

A Direct3D 9 renderer for the 2007 Windows release. It draws the game at up to 3× your screen size, swaps in 4,235 HD textures as the game loads them and holds a steady 60 fps, with settings chosen for your PC.

<img src="https://raw.githubusercontent.com/MarkusMcNugen/VivaPinataHD/main/images/garden-wide-split.jpg" alt="The garden at one moment, the game's own look on the left and Viva Piñata HD on the right"/>

</div>

---

<details>
<summary><b>Table of contents</b></summary>

- [Features](#features)
- [Quick start](#quick-start)
- [Requirements](#requirements)
- [What the setup changes](#what-the-setup-changes)
- [Saves and XLiveLessNess](#saves-and-xlivelessness)
- [Settings](#settings)
- [Troubleshooting](#troubleshooting)
- [Building from source](#building-from-source)
- [Repository layout](#repository-layout)
- [Credits and licenses](#credits-and-licenses)

</details>

## Features

<details open>
<summary><b>What you get</b></summary>

- Supersampling: the game renders at 2× or 3× your screen size and is reduced to it, for clean edges on fur, grass and fences.
- Every common resolution up to 3840 wide in the game's own list, past its 1920x1200 limit.
- 4,235 of the game's textures in HD, upscaled from the originals and swapped in as the game loads them; the game's own files stay untouched.
- Menu icons at 4× and menu text drawn from letters redrawn at four times their size.
- 16× anisotropic filtering, so textures stay sharp at a distance and at an angle.
- Shadows from shadow maps up to 4× the game's size, reaching farther, with smooth instead of stepped edges.
- Models keep full detail, and distant objects stay drawn, up to 16× the game's distance.
- Fuller piñata fur: up to 64 layers instead of the game's 16.
- Picture settings chosen for your graphics card, processor and screen.
- A steady 60 fps on current Windows, where the game otherwise falls toward 30 fps.
- Bloom and depth of field enlarged smoothly instead of in blocks.
- Optional ambient occlusion and sharpening from a bundled ReShade, drawn before the menus, labels and buttons so those stay as the game draws them. Both start off.
- XLiveLessNess in place of Games for Windows LIVE, offline, with a player name chosen so gardens saved under an offline account still open.
- One setup window to install, change settings and uninstall, with every replaced file backed up, and a FOMOD package with a Vortex extension for the game.

</details>

<details open>
<summary><b>More comparisons</b></summary>

Each picture shows one moment twice, the game's own look on the left and Viva Piñata HD on the right.

<p align="center"><img src="https://raw.githubusercontent.com/MarkusMcNugen/VivaPinataHD/main/images/leafos-close.jpg" alt="Leafos up close, the game's own look on the left and Viva Piñata HD on the right" width="640"></p>

![The pond, the game's own look on the left and Viva Piñata HD on the right](https://raw.githubusercontent.com/MarkusMcNugen/VivaPinataHD/main/images/garden-pond-split.jpg)

![The garden path, the game's own look on the left and Viva Piñata HD on the right](https://raw.githubusercontent.com/MarkusMcNugen/VivaPinataHD/main/images/garden-path-split.jpg)

![Menu text, the game's own letters on the left and the redrawn letters on the right](https://raw.githubusercontent.com/MarkusMcNugen/VivaPinataHD/main/images/menu-text-close.jpg)

</details>

## Quick start

Download the files from the [latest release](https://github.com/MarkusMcNugen/VivaPinataHD/releases/latest) or from [Nexus Mods](https://www.nexusmods.com/vivapinata/mods/12), where Vortex can install the mod for you once the Vortex extension is in.

1. Unzip `VivaPinataHD-0.1.0.zip` anywhere.
2. Run `VivaPinataHD\VivaPinataHD-Setup.exe`. It finds the game, checks that it is version 1.0, and chooses the picture settings for your graphics card, processor and screen.
3. Click **Install**, then start Viva Piñata the way you always do.

To change a setting later, run the setup again: it shows the installed settings and stores new ones with **Save settings**. **Uninstall** removes everything the mod added and puts back what it replaced.

With Vortex, first install the Vortex extension (`Vortex-extension-Viva-Pinata.zip`, which Vortex lists as **Game: Viva Piñata**), so Vortex can manage the game. Then install `VivaPinataHD-0.1.0-fomod.zip`. Its installer offers every setting the setup offers, and whether to install XLiveLessNess. Supersampling, model detail, shadows, shadow reach and fur start at **Auto detection**, which the mod picks for your graphics card, processor and screen each time the game starts. A mod manager cannot give the game the 4 GB of memory the HD textures need, so start **Viva Piñata HD Setup** from Vortex's dashboard once and choose **Give the game 4 GB of memory**. Until then the game shows its own textures. The FOMOD's XLiveLessNess signs in as Player1. To open gardens saved under another offline account, choose that account in the same window and click **Save settings**. Remove the mod through Vortex. The extension also removes the records XLiveLessNess wrote and the settings, preset and log ReShade wrote, which Vortex would otherwise leave behind.

## Requirements

- Viva Piñata for Windows, version 1.0 (the retail release). The setup checks the program's SHA-256 and names the build it found.
- Windows. The mod is tested on Windows 11.
- About 1 GB of free space in the game's folder for the HD textures.
- A graphics card with room for supersampling: at 2× on a 2560x1440 screen the game renders 5120x2880. The setup picks the level your card's video memory and your screen allow.

## What the setup changes

Everything goes into the game's folder:

- `d3d9.dll`, the renderer, and `vphd.ini`, its settings.
- `VivaPinataHD\textures\`, the HD textures.
- `VivaPinataHD\reshade\`, the bundled ReShade with its shaders. It loads only while ambient occlusion or sharpening is on, and then writes its settings, the mod's preset and its log into that folder.
- A setting in `Viva Pinata.exe` that lets the game use 4 GB of memory, so the HD textures fit. One byte of the program changes, and the original program is kept.
- XLiveLessNess (`xlive.dll` and `XLiveLessNess\`), unless you keep the `xlive.dll` the game folder already has (see the next section).

Every file the setup writes is listed in `VivaPinataHD-installed.txt`, and every file it replaces is first moved to `VivaPinataHD-backup\`. Uninstall deletes the listed files and moves the backups back. It also deletes the records XLiveLessNess writes into its folder while the game runs, and the settings, preset and log ReShade writes into its folder. Screenshots taken with ReShade's key stay.

## Saves and XLiveLessNess

Viva Piñata was built on Games for Windows LIVE (GFWL), and the game needs an `xlive.dll` to start. GFWL's servers are gone, so the mod ships XLiveLessNess, an open-source replacement, set up offline: no network use and no voice chat.

Saves stay where the game has always kept them, in `%LOCALAPPDATA%\Saved Games\Microsoft Games\Viva Pinata\` (`Saves\` and `Profiles\`).

The game locks each save to the number of the account that made it, and XLiveLessNess makes that number from the player name. The setup asks for a player name and starts from your Windows user name. When it finds saves from an offline account, it offers to keep them. It then adds a six-character code to the name so the number matches, and your gardens open as before. In the game the player name shows with its code.

Saves from an online GFWL account, one linked to an Xbox Live gamertag, cannot be matched this way. When the game folder already has an `xlive.dll`, the setup lets you keep it instead of XLiveLessNess. It starts with that choice when no saved account can be matched. The setup's log shows which it did.

## Settings

The settings are in `vphd.ini` in the game's folder. The setup writes it, and a text editor works too. Changes take effect the next time the game starts. The setup chooses `supersample`, `shadow_scale`, `shadow_distance`, `detail_distance` and `fur_shells` for your PC. Each of these five also takes `auto`, and the mod then picks it for your graphics card, processor and screen each time the game starts. The table shows the value the mod uses when no file names a setting.

A mod manager's installer puts each choice in its own file in `VivaPinataHD\settings\`. The mod reads those files first and `vphd.ini` last, so a setting in `vphd.ini` takes the place of the installer's choice.

<details>
<summary>All settings, with their defaults</summary>

| Setting | Default | What it does |
|---|---|---|
| `supersample` | 1 | Render at this multiple of the screen size: 1 (off), 2, 3 or `auto` |
| `output` | desktop | The screen mode to show: `desktop` or `WIDTHxHEIGHT` |
| `anisotropy` | 16 | Anisotropic filtering, 1 (off) to 16 |
| `smooth_post_upscale` | 1 | Enlarge bloom and depth of field smoothly |
| `unlock_resolutions` | 1 | List every common resolution up to 3840 wide |
| `launcher_bypass` | 0 | Start without the game's launcher (not supported) |
| `detail_distance` | 4 | Full model detail out to this multiple of the game's distance, 1 to 16, or `auto` |
| `precise_timer` | 1 | Run at the game's own 60 fps by asking Windows for a 1 ms timer |
| `shadow_scale` | 3 | Shadow maps at this multiple of the game's 1344x1344, 1 to 4, or `auto` |
| `shadow_distance` | 2 | Shadows reach this multiple of the game's distance, 1 to 4, or `auto` |
| `shadow_near_distance` | 1 | Shadows stay sharp out to this multiple of the game's distance, 1 to 4 |
| `soft_shadows` | 1 | Smooth shadow edges instead of the game's stepped ones |
| `fur_shells` | 32 | Fur layers on piñatas, 1 to 64 (the game draws 16), or `auto` |
| `hd_textures` | 1 | Load the HD textures (0 shows the game's own) |
| `sharp_text` | 1 | Draw menu text from letters redrawn at 4× |
| `texture_dump` | 0 | Copy every texture to disk, for testing |
| `ambient_occlusion` | 0 | Soft extra shade in creases, corners and under things, from the bundled ReShade |
| `sharpen` | 0 | AMD's contrast-adaptive sharpening, from the bundled ReShade. It hardly shows at 3× supersampling, where shrinking the picture smooths it away |
| `translate_cursor` | 1 | Keep the cursor lined up with the picture while supersampling |
| `log` | 0 | Write what the mod does to `vphd.log`, for troubleshooting |
| `trace` | 0 | Record every texture and draw in the log, for testing (needs `log = 1`) |

</details>

With `log = 1`, the mod writes everything it does to `%LOCALAPPDATA%\VivaPinataHD\vphd.log`. Otherwise it writes no log.

## Troubleshooting

- The HD textures do not appear: run `VivaPinataHD-Setup.exe`. If it offers **Give the game 4 GB of memory**, choose it. Without that, the game can use only 2 GB of memory, and the mod leaves the HD textures off.
- The game runs near 30 fps: check that `precise_timer = 1`.
- The frame rate is low: lower `supersample` to 1, then `shadow_scale` to 2.
- To compare with the original look, set `hd_textures = 0`, or uninstall.
- To report a problem, set `log = 1` in `vphd.ini`, play until the problem happens, and include `vphd.log` with the report.

## Building from source

The mod is Rust, built with Rust 1.98 and the MSVC toolchain for 32-bit Windows, which `.cargo/config.toml` selects.

```
rustup target add i686-pc-windows-msvc
cargo build --release -p vphd-d3d9
cargo build --release -p vphd-setup
cargo build --release -p vphd-dist
```

Build each crate in its own command. Building them together unifies their dependencies' features and produces a different `d3d9.dll`.

`vphd-dist <out> <HD texture folder> <XLiveLessNess zip> <ReShade setup>` then builds the release folder and zip, the FOMOD package and the Vortex extension's zip. It takes them from `target\i686-pc-windows-msvc\release`, the HD textures, the official XLiveLessNess v1.6.2.1 zip, the official ReShade 6.9.0 setup with full add-on support (`ReShade_Setup_6.9.0_Addon.exe` from reshade.me) and the shaders in `reshade\`. It checks both downloads by SHA-256. It reads every zip entry back and compares it with its source, and refuses a FOMOD whose installer names a file it did not stage.

## Repository layout

| Path | What it is |
|---|---|
| `crates/vphd-d3d9` | The renderer, a Direct3D 9 proxy `d3d9.dll` |
| `crates/vphd-setup` | The setup window, `VivaPinataHD-Setup.exe` |
| `crates/vphd-hardware` | Reads the graphics card, processor and screen, and picks the settings for them |
| `crates/vphd-dist` | Builds the release folder and zip |
| `crates/vphd-pkg` | Reads the game's `.pkg` packages and their textures |
| `reshade` | The shaders the bundled ReShade draws, and their licenses |
| `vortex` | The Vortex extension that lets Vortex manage Viva Piñata |
| `nexus` | The Nexus Mods page texts: description, summary and file descriptions |
| `images` | The logo and comparison pictures this README shows |

## Credits and licenses

- [XLiveLessNess](https://gitlab.com/GlitchyScripts/xlivelessness) by Glitchy Scripts, under the GNU LGPL 2.1. Its license and readme ship in the release's `licenses\` folder.
- [ReShade](https://reshade.me) by crosire, under the BSD 3-Clause license (`licenses\ReShade.txt`).
- [Glamarye Fast Effects](https://github.com/rj200/Glamarye_Fast_Effects_for_ReShade) by Robert Jessop, the ambient occlusion, under the MIT license (`licenses\Glamarye-Fast-Effects.txt`).
- AMD FidelityFX contrast-adaptive sharpening, ported to ReShade by SLSNe and Marty McFly, from [SweetFX](https://github.com/CeeJayDK/SweetFX) by CeeJayDK, under the MIT license (`licenses\SweetFX.txt`). `ReShade.fxh` is under CC0.
- [Comic Neue](https://github.com/crozynski/comicneue), the setup window's font, by The Comic Neue Project Authors, under the SIL Open Font License 1.1 (`licenses\ComicNeue-OFL.txt`).
- The HD textures were made from the game's own textures with [BCGone Smooth](https://openmodeldb.info/models/1x-BCGone-Smooth) by mutin-choler and [GameAI 2.0](https://openmodeldb.info/models/4x-GameAI-2-0) by tal, both under the WTFPL.
- Viva Piñata is a trademark of Microsoft. This mod is not affiliated with or endorsed by Microsoft or Rare, and it needs your own copy of the game.

VivaPinataHD's own code is licensed under either the [MIT license](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option.
