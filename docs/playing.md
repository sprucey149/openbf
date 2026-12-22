# Playing OpenBF

## Modes

| Mode | Where |
|---|---|
| Instant Action | **Singleplayer > Instant Action**. Every ground map of the games you built from. |
| Galactic Conquest | **Singleplayer > Galactic Conquest**. |
| Splitscreen | **Splitscreen** on the main menu, 2 to 4 players. See below. |
| LAN or VPN | **Multiplayer**, up to 16 players, bots fill the rest. See [lan.md](lan.md). |

Each player picks a profile. Your profiles and saves are kept in
`openbf_data/` in your OpenBF folder (see [install.md](install.md#where-your-files-are)).

To rename your profile, open **Options > Game Options > Rename Profile** from the
main menu. Your saves, career and settings stay with it. If you resume a LAN
Galactic Conquest campaign after a rename, pick your side again.

Do not play in v0.3.0 or older after a rename. It looks for your Galactic
Conquest saves under the new name, so they seem to be gone until you come back
to the newer version. A profile made there with your old name can overwrite them.

## Controls

The game is built around a controller and plays like the original, with its
aim assist. Keyboard and mouse also work: click into the battle to capture the
pointer, and Esc pauses and frees it again. On foot and in ground vehicles the
mouse gets no aim assist. In a starfighter, a shot that would pass very close to
where a target is heading is bent to hit it. **Aim Assist Intensity** under
Keyboard / Mouse sets how much.
Sensitivity and invert-Y are in Options and in the pause menu. Infantry,
vehicles and starfighters each have their own keyboard layout under
**Controls (Keyboard / Mouse)**.

| Action | Keyboard and mouse |
|---|---|
| Move | W A S D |
| Look and aim | mouse |
| Fire | left button |
| Secondary fire | middle button (or the back thumb button) |
| Zoom | right button or Z |
| Jump | Space |
| Crouch / prone | Left Ctrl or C |
| Sprint | Left Shift |
| Reload | R |
| Use (enter or leave a vehicle) | E |
| Next weapon | the wheel or Q |
| Switch secondary weapon | G (or the forward thumb button) |
| First / third person | V |
| Squad orders | F1 follow, F2 hold, F3 at ease, F4 move out (or the arrow keys) |
| Spawn screen | W A S D or arrows to pick a post, Q / Tab or the wheel for the class, Space or Enter to spawn, Backspace back |
| Menus | arrows or W A S D, Enter, Esc or Backspace; Q / E change tabs. You can also click the button prompts, except on the LAN pages and the Splitscreen player page |
| Fullscreen or a window | F11 (Control+Command+F on macOS) |

In a vehicle or a starfighter the right button is secondary fire, and the
middle button or Z zooms. In a hover tank, speeder or flyer the mouse turns the
vehicle. In a walker it aims the walker. In a gunner's seat or a turret it turns
the gun.

## Splitscreen

1. Connect a controller. The **Splitscreen** row on the main menu turns on.
2. Open it. Each player presses Cross/A or Start to join. Press Enter to join
   with the keyboard and mouse.
3. Each player picks a profile and is Ready. No two players can use the same profile.
4. Choose **Continue**.

If a controller disconnects, its player presses Cross/A or Start on a free
controller to come back.

## Mods and VR

The launcher's **Mods** tab lists Battlefront II mods you copy into
`openbf_data/mods/` (**Open Mods Folder**). Turn them on, set their order
with the arrow buttons, and press **Play**. Play waits while mods are being
converted. See [mods.md](mods.md).

On Windows and Linux the **Mods** tab also has **OpenBF VR**. Turn it on,
start your OpenXR runtime, then press **Play**. If VR fails, the launcher
offers **Play in Desktop Mode**. See [vr.md](vr.md).

## Texture packs

Texture packs are optional texture swaps that you supply yourself. They are
never part of the base game. Put each pack folder in `openbf_data/visual_packs/`
(**Textures > Open folder** in the launcher), then on the **Textures** page
switch packs on or off and press **Apply packs**. The page shows how many files
each pack replaces, and any problem it has. Switching every pack off and
applying gives back the original look. See [visual-packs.md](visual-packs.md).

## Report a bug

1. Press **F9** in the game right after it happens. That saves a snapshot of
   the battle to `openbf_data/playtest/last.json`.
2. Open an [issue](https://github.com/sprucey149/openbf/issues): what you did,
   what you saw, which map and mode, and a screenshot if you can.
3. Attach `last.json`, and the newest log from `openbf_data/logs/` if the
   game crashed (the launcher's **Options > Open logs folder** on Windows,
   Linux, and macOS). The snapshot lists your `OPENBF_*`
   settings; check them before you attach it.

The game also keeps [local stats](privacy.md) of each round on your machine.
They are never uploaded.
