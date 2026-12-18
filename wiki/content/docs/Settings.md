---
title: Settings
weight: 2
---

The settings are in `vphd.ini` in the game's folder. The setup writes it and shows every setting,
and a text editor works too. A change takes effect the next time the game starts.

A mod manager's installer puts each choice in its own file in `VivaPinataHD\settings\`. The mod
reads those files first and `vphd.ini` last, so a setting in `vphd.ini` takes the place of the
installer's choice.

## Auto detection

Five settings take `auto`: `supersample`, `shadow_scale`, `shadow_distance`, `detail_distance` and
`fur_shells`. With `auto` the mod picks the value each time the game starts, from the graphics
card's video memory, the processor's threads and the screen's size. The setup makes the same
picks when it writes `vphd.ini`.

Video memory, rounded to whole GB as the setup's window shows it, sets how many pixels a frame may
have, how detailed shadows are and how far they are drawn:

| Video memory | Pixels a frame may have | `shadow_scale` | `shadow_distance` |
|---|---|---|---|
| 12 GB or more | Up to the renderer's 7680x4320 limit | 4 | 4 |
| 8 to 11 GB | 20 million | 4 | 2 |
| 4 to 7 GB | 9 million | 3 | 2 |
| 2 or 3 GB | 9 million | 2 | 1 |
| Under 2 GB | None, so no supersampling | 1 | 1 |

Supersampling is the largest of 3×, 2× and off whose picture fits both that budget and the
renderer's 7680x4320 limit. A 1920x1080 screen gets 3× with 8 GB or more and 2× with 2 to 7 GB. A
2560x1440 screen gets 3× with 12 GB or more and 2× with 8 to 11 GB. A 3840x2160 screen gets 2× with
12 GB or more.

The processor's threads set how far models keep their detail and how many fur layers piñatas get,
as both add draws the processor prepares:

| Threads | `detail_distance` | `fur_shells` |
|---|---|---|
| 16 or more, with 8 GB of video memory or more | 16 | 64 |
| 8 or more | 4 | 32 |
| Fewer | 2 | 16 |

When the hardware cannot be read, `auto` uses the settings for a typical gaming PC: 2×
supersampling, `shadow_scale` 3, `shadow_distance` 2, `detail_distance` 4 and `fur_shells` 32.
With `log = 1` the log names the hardware and the values picked.

## Every setting

The default is the value the mod uses when no file names the setting.

| Setting | Default | What it does |
|---|---|---|
| `supersample` | 1 | Render at this multiple of the screen size: 1 (off), 2, 3 or `auto` |
| `output` | `desktop` | The screen mode to show: `desktop` or `WIDTHxHEIGHT` |
| `anisotropy` | 16 | Anisotropic filtering, 1 (off) to 16 |
| `smooth_post_upscale` | 1 | Enlarge bloom and depth of field smoothly |
| `unlock_resolutions` | 1 | List every common resolution up to 3840 wide |
| `launcher_bypass` | 0 | Start without the game's launcher (not supported) |
| `detail_distance` | 4 | Full model detail out to this multiple of the game's distance, 1 to 16, or `auto` |
| `precise_timer` | 1 | Run at the game's own 60 fps by asking Windows for a 1 ms timer |
| `shadow_scale` | 3 | Shadow maps at this multiple of the game's 1344x1344, 1 to 4, or `auto` |
| `shadow_distance` | 2 | Shadows are drawn out to this multiple of the game's distance, 1 to 4, or `auto` |
| `shadow_near_distance` | 1 | Shadows stay sharp out to this multiple of the game's distance, 1 to 4. Only in `vphd.ini`: 1, the game's own, gives the sharpest shadows near the camera, because a larger value spreads the close shadow map over more ground |
| `soft_shadows` | 1 | Smooth shadow edges instead of the game's stepped ones |
| `fur_shells` | 32 | Fur layers on piñatas, 1 to 64 (the game draws 16), or `auto` |
| `hd_textures` | 1 | Load the HD textures (0 shows the game's own) |
| `sharp_text` | 1 | Draw menu text from letters redrawn at 4× |
| `texture_dump` | 0 | Copy every texture to disk, for testing |
| `ambient_occlusion` | 0 | Soft extra shade in creases, corners and under things, from the bundled ReShade |
| `sharpen` | 0 | AMD's contrast-adaptive sharpening, from the bundled ReShade |
| `translate_cursor` | 1 | Keep the cursor lined up with the picture while supersampling |
| `log` | 0 | Write what the mod does to `vphd.log`, for troubleshooting |
| `trace` | 0 | Record every texture and draw in the log, for testing (needs `log = 1`) |

## Ambient occlusion and sharpening

Both start off. Turn them on with their checkboxes in the setup window, on the second page of the
FOMOD installer, or with `ambient_occlusion = 1` and `sharpen = 1` in `vphd.ini`. The bundled
ReShade loads only while one of them is on.

The mod draws both before the game's menus, labels and buttons, so those stay as the game draws
them. Ambient occlusion comes from Glamarye Fast Effects and adds soft shade where surfaces meet
and under things. Sharpening is AMD's contrast-adaptive sharpening from SweetFX.

Sharpening hardly shows at 3× supersampling, because the mod sharpens the large picture and
shrinking it to your screen smooths most of the sharpening away. At 2× or with supersampling off it
shows clearly. When you pick sharpening together with 3× supersampling, the setup window shows a
warning in red, and the FOMOD installer adds a page that explains it.

<p align="center"><img src="/VivaPinataHD/images/setup-sharpening-warning.png" alt="The setup window with sharpening ticked at 3× supersampling, and the red warning under it" width="420"></p>

![The FOMOD installer's page about sharpening at 3× supersampling, shown after More settings](/images/fomod-sharpening-warning.png)

## The log

With `log = 1`, the mod writes everything it does to `%LOCALAPPDATA%\VivaPinataHD\vphd.log`.
Otherwise it writes no log.
