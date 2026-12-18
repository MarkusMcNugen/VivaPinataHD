<div align="center">

<img src="https://raw.githubusercontent.com/MarkusMcNugen/VivaPinataHD/main/images/logo.png" alt="Viva Piñata HD logo" width="600"/>

# Viva Piñata HD

**Viva Piñata for Windows, sharper and smoother without changing its art.**

[![Nexus Mods](https://img.shields.io/badge/Nexus%20Mods-Viva%20Pi%C3%B1ata%20HD-d98f40?style=flat-square)](https://www.nexusmods.com/vivapinata/mods/12)
[![GitHub release](https://img.shields.io/github/v/release/MarkusMcNugen/VivaPinataHD?style=flat-square)](https://github.com/MarkusMcNugen/VivaPinataHD/releases/latest)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square)](#credits-and-licenses)
[![Game: Viva Piñata 1.0 for Windows](https://img.shields.io/badge/game-Viva%20Pi%C3%B1ata%201.0%20for%20Windows-0078D6?style=flat-square)](#requirements)

**[Download on Nexus Mods](https://www.nexusmods.com/vivapinata/mods/12)** | [Documentation](https://markusmcnugen.github.io/VivaPinataHD/) | [Settings](https://markusmcnugen.github.io/VivaPinataHD/docs/settings/) | [Latest release](https://github.com/MarkusMcNugen/VivaPinataHD/releases/latest) | [Changelog](https://github.com/MarkusMcNugen/VivaPinataHD/blob/main/CHANGELOG.md)

A Direct3D 9 renderer for the 2007 Windows release. It draws the game at up to 3× your screen size, swaps in 4,235 HD textures as the game loads them and holds a steady 60 fps, with settings chosen for your PC.

<img src="https://raw.githubusercontent.com/MarkusMcNugen/VivaPinataHD/main/images/garden-wide-split.jpg" alt="The garden at one moment, the game's own look on the left and Viva Piñata HD on the right"/>

</div>

---

<details>
<summary><b>Table of contents</b></summary>

- [Features](#features)
- [Quick start](#quick-start)
- [Requirements](#requirements)
- [Documentation](#documentation)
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
- Shadows from shadow maps up to 4× the game's size, drawn farther, with smooth instead of stepped edges.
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

1. Unzip `VivaPinataHD-0.1.1.zip` anywhere.
2. Run `VivaPinataHD\VivaPinataHD-Setup.exe`. It finds the game, checks that it is version 1.0, and chooses the picture settings for your graphics card, processor and screen.
3. Click **Install**, then start Viva Piñata the way you always do.

To change a setting later, run the setup again: it shows the installed settings and stores new ones with **Save settings**. **Uninstall** removes everything the mod added and puts back what it replaced.

With Vortex, first install the Vortex extension (`Vortex-extension-Viva-Pinata.zip`, which Vortex lists as **Game: Viva Piñata**), then install `VivaPinataHD-0.1.1-fomod.zip`. A mod manager cannot give the game the 4 GB of memory the HD textures need, so start **Viva Piñata HD Setup** from Vortex's dashboard once and choose **Give the game 4 GB of memory**. [Installing](https://markusmcnugen.github.io/VivaPinataHD/docs/installing/) covers every step, what changes in the game folder, and uninstalling.

## Requirements

- Viva Piñata for Windows, version 1.0 (the retail release). The setup checks the program's SHA-256 and names the build it found.
- Windows. The mod is tested on Windows 11.
- About 1 GB of free space in the game's folder for the HD textures.
- A graphics card with room for supersampling: at 2× on a 2560x1440 screen the game renders 5120x2880. The setup picks the level your card's video memory and your screen allow.

## Documentation

The [documentation site](https://markusmcnugen.github.io/VivaPinataHD/) has the details.

| What you want | Page |
|---|---|
| Install, update or remove the mod, and see what changes in the game folder | [Installing](https://markusmcnugen.github.io/VivaPinataHD/docs/installing/) |
| Change how it looks or runs, with every setting and how Auto detection picks them | [Settings](https://markusmcnugen.github.io/VivaPinataHD/docs/settings/) |
| Keep your gardens when XLiveLessNess replaces Games for Windows LIVE | [Saves and XLiveLessNess](https://markusmcnugen.github.io/VivaPinataHD/docs/saves-and-xlivelessness/) |
| Fix missing textures or a low frame rate, or report a problem | [Troubleshooting](https://markusmcnugen.github.io/VivaPinataHD/docs/troubleshooting/) |
| See the same moments with and without the mod | [Comparisons](https://markusmcnugen.github.io/VivaPinataHD/docs/comparisons/) |
| Understand what the mod does to the game | [How it works](https://markusmcnugen.github.io/VivaPinataHD/docs/how-it-works/) |

## Building from source

The mod is Rust, built with Rust 1.98 and the MSVC toolchain for 32-bit Windows, which `.cargo/config.toml` selects.

```
rustup target add i686-pc-windows-msvc
cargo build --release -p vphd-d3d9
cargo build --release -p vphd-setup
cargo build --release -p vphd-dist
```

Build each crate in its own command. Building them together unifies their dependencies' features and produces a different `d3d9.dll`.

`vphd-dist <out> <HD texture folder> <XLiveLessNess zip> <ReShade setup>` then builds the release folder and zip, the FOMOD package and the Vortex extension's zip. [Building](https://markusmcnugen.github.io/VivaPinataHD/docs/building/) lists what it takes and checks.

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
| `images` | The logo and comparison pictures this README and the documentation show |
| `wiki` | The documentation site, Hugo with the Hextra theme, published to GitHub Pages |

## Credits and licenses

- [XLiveLessNess](https://gitlab.com/GlitchyScripts/xlivelessness) by Glitchy Scripts, under the GNU LGPL 2.1. Its license and readme ship in the release's `licenses\` folder.
- [ReShade](https://reshade.me) by crosire, under the BSD 3-Clause license (`licenses\ReShade.txt`).
- [Glamarye Fast Effects](https://github.com/rj200/Glamarye_Fast_Effects_for_ReShade) by Robert Jessop, the ambient occlusion, under the MIT license (`licenses\Glamarye-Fast-Effects.txt`).
- AMD FidelityFX contrast-adaptive sharpening, ported to ReShade by SLSNe and Marty McFly, from [SweetFX](https://github.com/CeeJayDK/SweetFX) by CeeJayDK, under the MIT license (`licenses\SweetFX.txt`). `ReShade.fxh` is under CC0.
- [Comic Neue](https://github.com/crozynski/comicneue), the setup window's font, by The Comic Neue Project Authors, under the SIL Open Font License 1.1 (`licenses\ComicNeue-OFL.txt`).
- The HD textures were made from the game's own textures with [BCGone Smooth](https://openmodeldb.info/models/1x-BCGone-Smooth) by mutin-choler and [GameAI 2.0](https://openmodeldb.info/models/4x-GameAI-2-0) by tal, both under the WTFPL.
- Viva Piñata is a trademark of Microsoft. This mod is not affiliated with or endorsed by Microsoft or Rare, and it needs your own copy of the game.

VivaPinataHD's own code is licensed under either the [MIT license](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option.
