---
title: Installing
weight: 1
---

Viva Piñata HD comes as three files, on [Nexus Mods](https://www.nexusmods.com/vivapinata/mods/12)
and in the [latest release](https://github.com/MarkusMcNugen/VivaPinataHD/releases/latest) on
GitHub.

| File | What it is |
|---|---|
| `VivaPinataHD-0.1.1.zip` | The setup window and everything it installs, for use without a mod manager |
| `VivaPinataHD-0.1.1-fomod.zip` | The same mod for Vortex and other mod managers |
| `Vortex-extension-Viva-Pinata.zip` | Lets Vortex manage Viva Piñata, needed once before the FOMOD |

## Requirements

- Viva Piñata for Windows, version 1.0 (the retail release). The setup checks the program's
  SHA-256 and names the build it found.
- Windows. The mod is tested on Windows 11.
- About 1 GB of free space in the game's folder for the HD textures.
- A graphics card with room for supersampling. At 2× on a 2560x1440 screen the game renders
  5120x2880. The setup picks the level your card's video memory and your screen allow, as
  [Settings](Settings.md#auto-detection) describes.

## With the setup

1. Unzip `VivaPinataHD-0.1.1.zip` anywhere.
2. Run `VivaPinataHD\VivaPinataHD-Setup.exe`. It finds the game, checks that it is version 1.0,
   and chooses the picture settings for your graphics card, processor and screen.
3. Click **Install**, then start Viva Piñata the way you always do.

<p align="center"><img src="/VivaPinataHD/images/setup-window.png" alt="The setup window: the game folder it found, the graphics card and screen, the picture settings chosen for them, the XLiveLessNess player name, and the Install button" width="420"></p>

To change a setting later, run the setup again. It shows the installed settings and stores new
ones with **Save settings**.

## With Vortex

1. Close Vortex, unzip `Vortex-extension-Viva-Pinata.zip` into
   `%APPDATA%\Vortex\plugins\game-vivapinata`, and start Vortex again. Vortex then lists
   **Game: Viva Piñata** and finds the game.
2. Download the FOMOD with Vortex, from Nexus Mods or from `VivaPinataHD-0.1.1-fomod.zip`, and
   deploy it. Its installer offers every setting the setup offers, and whether to install
   XLiveLessNess. Supersampling, model detail distance, shadows, shadow distance and fur start at
   **Auto detection**, which the mod picks for your graphics card, processor and screen each time
   the game starts. Ambient occlusion and sharpening start off. When you pick sharpening together
   with 3× supersampling, the installer adds a page that explains why it hardly shows.

   ![The FOMOD installer's first page in Vortex, with supersampling, model detail distance, shadows and shadow distance at Auto detection](/images/fomod-picture-page.png)
3. A mod manager cannot give the game the 4 GB of memory the HD textures need. Start
   **Viva Piñata HD Setup** from Vortex's dashboard once and choose
   **Give the game 4 GB of memory**. Until then the game shows its own textures.
4. The FOMOD's XLiveLessNess signs in as Player1. To open gardens saved under another offline
   account, choose that account in the same setup window and click **Save settings**, as
   [Saves and XLiveLessNess](Saves-and-XLiveLessNess.md) explains.

The FOMOD package also suits other mod managers that read FOMOD installers. It is tested with
Vortex.

## What the setup changes

Everything goes into the game's folder:

- `d3d9.dll`, the renderer, and `vphd.ini`, its settings.
- `VivaPinataHD\textures\`, the HD textures.
- `VivaPinataHD\reshade\`, the bundled ReShade with its shaders. It loads only while ambient
  occlusion or sharpening is on, and then writes its settings, the mod's preset and its log into
  that folder.
- A setting in `Viva Pinata.exe` that lets the game use 4 GB of memory, so the HD textures fit.
  One byte of the program changes, and the original program is kept.
- XLiveLessNess (`xlive.dll` and `XLiveLessNess\`), unless you keep the `xlive.dll` the game folder
  already has.

Every file the setup writes is listed in `VivaPinataHD-installed.txt`, and every file it replaces
is first moved to `VivaPinataHD-backup\`.

## Uninstalling

Run the setup and click **Uninstall**. It deletes the files it listed and moves the backups back.
It also deletes the records XLiveLessNess writes into its folder while the game runs, and the
settings, preset and log ReShade writes into its folder. Screenshots taken with ReShade's key
stay.

With Vortex, remove the mod through Vortex. The extension also removes the records XLiveLessNess
wrote and the settings, preset and log ReShade wrote, which Vortex would otherwise leave behind.
