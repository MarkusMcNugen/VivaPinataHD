# Changelog

What changed in each version. Each version ships as one commit on top of the version before it, so
the commit log has one commit per version, and this file records what each version changed.

## 0.1.1

- The setup's player name box is light with dark text when Windows is in dark mode, where it was
  near black with dark text.
- The setup shows the Viva Piñata HD logo at its top.
- Ambient occlusion and sharpening read "(Optional ReShade)" in the setup and the FOMOD.
- The distance settings are named Shadow distance and Model detail distance, as `vphd.ini` names
  them.
- The setup and the FOMOD no longer offer the sharp shadow distance. The game's own distance gives
  the sharpest shadows near the camera, and `vphd.ini` still takes `shadow_near_distance`.
- The setup and the renderer are signed by Variably Constant, so Windows names a verified
  publisher.
- A documentation site at [markusmcnugen.github.io/VivaPinataHD](https://markusmcnugen.github.io/VivaPinataHD/).

## 0.1.0

The first public release.

- A Direct3D 9 renderer that draws the game at 2× or 3× the screen size and reduces it to the
  screen, and lists every common resolution up to 3840 wide.
- 4,235 HD textures, upscaled from the game's own, swapped in as the game loads them without
  changing its files. Menu icons at 4× and menu text drawn from letters redrawn at 4×.
- Shadow maps up to 4× the game's size, drawn farther with smooth edges, full model detail up
  to 16× the game's distance, up to 64 fur layers, and 16× anisotropic filtering.
- A steady 60 fps on current Windows, and name labels at the spot the game gives them at 720p.
- Settings chosen from the graphics card, processor and screen, or set by hand in `vphd.ini`.
- Optional ambient occlusion and sharpening from a bundled ReShade, drawn before the interface.
  Both start off.
- XLiveLessNess in place of Games for Windows LIVE, offline, with a player name chosen so gardens
  saved under an offline account still open.
- A setup window that installs, changes settings and uninstalls with every replaced file backed
  up, a FOMOD package for mod managers, and a Vortex extension for the game.
