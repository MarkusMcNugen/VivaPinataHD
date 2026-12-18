---
title: Troubleshooting
weight: 4
---

| Problem | What to do |
|---|---|
| The HD textures do not appear | Run `VivaPinataHD-Setup.exe`. If it offers **Give the game 4 GB of memory**, choose it. Without that the game can use only 2 GB of memory, and the mod leaves the HD textures off. |
| The game runs near 30 fps | Check that `precise_timer = 1` in `vphd.ini`. |
| The frame rate is low | Lower `supersample` to 1, then `shadow_scale` to 2. |
| Sharpening seems to do nothing | At 3× supersampling it hardly shows. Try 2× or supersampling off, as [Settings](Settings.md#ambient-occlusion-and-sharpening) explains. |
| An old garden does not open | Choose the account that saved it in the setup window, as [Saves and XLiveLessNess](Saves-and-XLiveLessNess.md#the-player-name) explains. |
| You want to compare with the original look | Set `hd_textures = 0`, or uninstall. |

## Reporting a problem

Set `log = 1` in `vphd.ini`, play until the problem happens, and include
`%LOCALAPPDATA%\VivaPinataHD\vphd.log` with the report on
[Nexus Mods](https://www.nexusmods.com/vivapinata/mods/12) or in the
[GitHub issues](https://github.com/MarkusMcNugen/VivaPinataHD/issues).
