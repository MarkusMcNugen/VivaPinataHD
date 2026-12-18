---
title: Saves and XLiveLessNess
weight: 3
---

Viva Piñata was built on Games for Windows LIVE (GFWL), and the game needs an `xlive.dll` to start.
GFWL's servers are gone, so the mod ships XLiveLessNess, an open-source replacement, set up
offline, with no network use and no voice chat.

Saves stay where the game has always kept them, in
`%LOCALAPPDATA%\Saved Games\Microsoft Games\Viva Pinata\` (`Saves\` and `Profiles\`).

## The player name

The game locks each save to the number of the account that made it, and XLiveLessNess makes that
number from the player name. The setup asks for a player name and starts from your Windows user
name. When it finds saves from an offline account, it offers to keep them. It then adds a
six-character code to the name so the number matches, and your gardens open as before. In the game
the player name shows with its code.

The FOMOD's XLiveLessNess signs in as Player1. To open gardens saved under another offline account
after a mod manager install, run `VivaPinataHD-Setup.exe` from the game folder (Vortex lists it as
**Viva Piñata HD Setup** on its dashboard), choose that account and click **Save settings**.

## Online accounts

Saves from an online GFWL account, one linked to an Xbox Live gamertag, cannot be matched this way.
When the game folder already has an `xlive.dll`, the setup lets you keep it instead of
XLiveLessNess. It starts with that choice when no saved account can be matched. The setup's log
shows which it did.
