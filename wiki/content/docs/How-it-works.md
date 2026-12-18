---
title: How it works
weight: 6
---

The mod is a `d3d9.dll` in the game's folder. The game loads it in place of Windows' own Direct3D 9,
and it passes the game's drawing on to the real one, changing what it needs on the way. The game's
packages are never changed. The setup changes one byte in `Viva Pinata.exe` and may replace
`xlive.dll`, keeping the originals.

## A larger picture

With supersampling the mod tells the game its screen is 2× or 3× larger than it is, so the game
draws every frame at that size. The mod then shrinks the picture to the screen in steps of at most
half its size at a time, so each step blends neighboring pixels instead of skipping some. Edges on
fur, grass and fences come out clean. The mod translates the cursor's position between the screen
and the larger picture, so the cursor stays on what it points at, and enlarges the game's bloom and
depth of field smoothly instead of in blocks.

The game's own resolution list stops at 1920x1200. The mod lists every common resolution up to
3840 wide.

## HD textures

When the game loads a texture, the mod recognizes it by a hash of its bytes and hands the game the
HD version from `VivaPinataHD\textures\` instead. The 4,235 HD textures were upscaled from the
game's own with the BCGone Smooth and GameAI 2.0 models. Menu icons are at 4×, and menu text is
drawn from letters redrawn at 4×.

The HD textures need more memory than the 2 GB a 32-bit program gets by default. The setup sets
the flag in `Viva Pinata.exe` that lets the game use 4 GB on 64-bit Windows. Without it the mod
leaves the HD textures off.

## Shadows, detail and fur

The mod draws the game's shadow maps at up to 4× their size of 1344x1344, draws shadows up to 4× as
far, and smooths their stepped edges. Models keep their full detail, and distant objects stay
drawn, up to 16× the game's distance. Piñatas get up to 64 layers of fur instead of the game's 16.
Textures get 16× anisotropic filtering, so they stay sharp at a distance and at an angle.

## A steady 60 fps

The game paces itself at 60 fps by sleeping between frames. Windows' default timer wakes it only
every 15.6 ms, so its sleeps overshoot and a frame takes about 30 ms. The mod asks Windows for a
1 ms timer while the game runs.

## Name labels

The names over piñatas and characters sink lower the larger the picture is, because the game places
them for its own 720p. The mod places them where the game puts them at 720p, at any resolution.

## Ambient occlusion and sharpening

When either effect is on, the mod loads the bundled ReShade from `VivaPinataHD\reshade\` and
registers itself as a ReShade add-on. It asks ReShade to draw the effects at the moment the game
starts drawing its interface, with the scene's depth, so the menus, labels and buttons on top stay
as the game draws them.
