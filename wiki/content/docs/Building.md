---
title: Building
weight: 7
---

The mod is Rust, built with Rust 1.98 and the MSVC toolchain for 32-bit Windows, which
`.cargo/config.toml` selects.

```
rustup target add i686-pc-windows-msvc
cargo build --release -p vphd-d3d9
cargo build --release -p vphd-setup
cargo build --release -p vphd-dist
```

Build each crate in its own command. Building them together unifies their dependencies' features
and produces a different `d3d9.dll`.

## The crates

| Crate | What it is |
|---|---|
| `vphd-d3d9` | The renderer, a Direct3D 9 proxy `d3d9.dll` |
| `vphd-setup` | The setup window, `VivaPinataHD-Setup.exe` |
| `vphd-hardware` | Reads the graphics card, processor and screen, and picks the settings for them |
| `vphd-dist` | Builds the release folder and zip |
| `vphd-pkg` | Reads the game's `.pkg` packages and their textures |

## The release packages

```
vphd-dist <out> <HD texture folder> <XLiveLessNess zip> <ReShade setup>
```

`vphd-dist` builds the release folder and zip, the FOMOD package and the Vortex extension's zip.
It takes the programs from `target\i686-pc-windows-msvc\release`, the HD textures, the official
XLiveLessNess v1.6.2.1 zip, the official ReShade 6.9.0 setup with full add-on support
(`ReShade_Setup_6.9.0_Addon.exe` from [reshade.me](https://reshade.me)) and the shaders in
`reshade\`. It checks both downloads by SHA-256. It reads every zip entry back and compares it with
its source, and refuses a FOMOD whose installer names a file it did not stage.

## This site

The documentation is a Hugo site with the Hextra theme in `wiki\`. With Hugo extended 0.166.0 or
later and Go installed, `hugo server` in that folder serves it locally. Every push to `main`
publishes it to GitHub Pages.
