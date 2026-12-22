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
