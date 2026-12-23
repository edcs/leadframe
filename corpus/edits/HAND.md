# Edits checked by hand

`cargo xtask kicad-refs` can't make every edit: some open a dialog, and some need the mouse.
Each is listed here, to be checked in KiCad's board editor (the `kicad-nightly` build in
`corpus/oracle.toml`) against the Leadframe command it is compared with.

Each entry gives:

- **Board:** the source board. Copy it and its `.kicad_pro` into `target/tmp/hand/<entry>/`
  and open the copy in `pcbnew-nightly`, so nothing KiCad writes lands in `vendor/`.
- **In KiCad:** the menu path, what to select, and the values to type.
- **Save as:** the file to save the edited board to, in that same directory.
- **Leadframe:** the command, as an envelope, run on the same board and saved to compare.
- **Compare:** what must match, and any known difference.

Entries are added as edits arrive.

## Rotate counter-clockwise

`RunAction` passes `true` in place of the action's parameter, so `rotateCcw` turns clockwise
through the API (see `README.md`) and has no pair.

- **Board:** `vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb`
- **In KiCad:** set the grid to 0.1 mm. Select R20, R21 and the F.Cu track between them (from
  (151.765, 102.235) to (147.955, 102.235)). Edit > Rotate Counterclockwise (Shift+R).
- **Save as:** `after.kicad_pcb`
- **Leadframe:**
  `{"command": "rotate_items", "ids": ["R20", "R21", "00000000-0000-0000-0000-000054033055"], "angle": 90, "grid": 0.1}`
- **Compare:** the whole file.

## Move exactly

The Move Exactly dialog gives an offset, which is `move_items`.

- **Board:** `vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb`
- **In KiCad:** select R20 and R21. Edit > Move Exactly (Shift+M), type X 2.54 and Y -1.27 mm,
  rotation 0, and press OK.
- **Save as:** `after.kicad_pcb`
- **Leadframe:** `{"command": "move_items", "ids": ["R20", "R21"], "dx": 2.54, "dy": -1.27}`
- **Compare:** the whole file.

## Position relative to an item

Position Relative To opens a dialog, so it has no pair.

- **Board:** `vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb`
- **In KiCad:** select R10 and R7. Right-click > Position > Position Relative To (Shift+P).
  Untick "Use polar coordinates". Press "Select Item..." and click C5's pad 1; the dialog's
  reference line must name pad 1 of C5, not C5. Type Offset X 2.54 and Offset Y -1.27 mm, and
  press OK.
- **Save as:** `after.kicad_pcb`
- **Leadframe:**
  `{"command": "position_relative", "ids": ["R10", "R7"], "reference": "C5.1", "dx": 2.54, "dy": -1.27}`
- **Compare:** the whole file. R10, the top-left footprint, lands at (132.08, 48.26), and R7
  moves by the same amount.

## Position relative to the grid origin

- **Board:** `vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb`
- **In KiCad:** select R10 and R7. Right-click > Position > Position Relative To (Shift+P).
  Untick "Use polar coordinates". Press "Use Grid Origin". Type Offset X 120 and Offset Y 60 mm,
  and press OK.
- **Save as:** `after-grid.kicad_pcb`
- **Leadframe:**
  `{"command": "position_relative", "ids": ["R10", "R7"], "reference": "grid_origin", "dx": 120, "dy": 60}`
- **Compare:** the whole file. The board sets no grid origin, so it is (0, 0) and R10 lands at
  (120, 60). "Use Local Origin" gives the same file in a fresh session, where the local origin is
  (0, 0): that is `"reference": "origin"` with no frame.

## Swap pad nets reaching unselected pads

When the copper of a swapped net reaches a pad that isn't selected, Swap Pad Nets asks what to
do with it, so this case has no pair. Leadframe always takes the dialog's default answer.

- **Board:** `vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb`
- **In KiCad:** with Pads ticked in the selection filter, click R10's pad 1, then Shift+click
  its pad 2. The status bar must show two pads, not R10. Right-click > Swap Pad Nets. The dialog
  lists the unselected pads, U4's pad 1 among them. Press "Ignore Unselected Pads".
- **Save as:** `after-unselected.kicad_pcb`
- **Leadframe:** `{"command": "swap_pad_nets", "ids": ["R10.1", "R10.2"]}`
- **Compare:** the whole file. R10's pads trade nets, the tracks from each pad take the other
  net, and U4's pad 1 and the other unselected pads keep theirs.
