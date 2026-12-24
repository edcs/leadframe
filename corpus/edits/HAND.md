# Edits checked by hand

`cargo xtask kicad-refs` can't make every edit: some open a dialog, and some need the mouse.
Each is listed here, to be checked in KiCad's board editor (the `kicad-nightly` build in
`corpus/oracle.toml`) against the Leadframe command it is compared with. The list runs in one
sitting, top to bottom: the entries are grouped by board, and none depends on another.

## How to run an entry

Each entry has a directory under `target/tmp/hand/` and its own copies of the board, so nothing
KiCad writes lands in `vendor/` and no entry sees another's edits. From the repository root:

```sh
entry=rotate-ccw   # the entry's directory name
board=vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb   # the entry's board
for side in kicad leadframe; do
  mkdir -p target/tmp/hand/$entry/$side
  cp "$board" "${board%.kicad_pcb}.kicad_pro" target/tmp/hand/$entry/$side/
done
```

- **KiCad:** open `target/tmp/hand/<entry>/kicad/<board>.kicad_pcb` in `pcbnew-nightly`, follow
  **In KiCad**, then File > Save As to the **Save as** name in that same directory.
- **Leadframe:** serve the other copy on a port of its own,
  `leadframe serve target/tmp/hand/<entry>/leadframe --bind 127.0.0.1:4320`, and connect an
  MCP client (`leadframe mcp --url http://127.0.0.1:4320/mcp`). Open the board first with
  `open_board` and `{"path": "<board>.kicad_pcb"}`: a command sent with no board open is
  `not_found`. Then send the **Leadframe** command. Over MCP a grouped command is its tool's
  action: `rotate_items` is `transform_items` with `"action": "rotate_items"`, and
  `rename_net` is `board_tools` with `"action": "rename_net"`. Then `save`, which writes the
  board in place. Once it has saved, stop the server (Ctrl-C), as the next entry serves on
  the same port.
- **Compare:** `diff target/tmp/hand/<entry>/kicad/<save as> target/tmp/hand/<entry>/leadframe/<board>.kicad_pcb`,
  allowing only what the entry's **Compare** lists.

### The grid

KiCad's editor snaps the centre of a turn, flip or mirror of several items to its grid.
Leadframe has no grid: `rotate_items`, `flip_items` and `mirror_items` take `grid`, in
millimetres, and snap the centre to it only when it is given. An entry that turns items sets
KiCad's grid to 0.1 mm (View > Grid Properties, or the grid box in the toolbar) and passes
`"grid": 0.1`. Moves, duplicates and pastes take exact offsets and points, so the grid doesn't
matter for them.

## pic_programmer

The board for entries 1 to 7 is `vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb`.

### 1. Rotate counter-clockwise

`RunAction` passes `true` in place of the action's parameter, so `rotateCcw` turns clockwise
through the API (see `README.md`) and has no pair.

- **Directory:** `rotate-ccw`
- **In KiCad:** set the grid to 0.1 mm. Select R20, R21 and the F.Cu track between them (from
  (151.765, 102.235) to (147.955, 102.235)). Edit > Rotate Counterclockwise (Shift+R).
- **Save as:** `after.kicad_pcb`
- **Leadframe:**
  `{"command": "rotate_items", "ids": ["R20", "R21", "00000000-0000-0000-0000-000054033055"], "angle": 90, "grid": 0.1}`
- **Compare:** the whole file.

### 2. Move exactly

The Move Exactly dialog gives an offset, which is `move_items`.

- **Directory:** `move-exactly`
- **In KiCad:** select R20 and R21. Edit > Move Exactly (Shift+M), type X 2.54 and Y -1.27 mm,
  rotation 0, and press OK.
- **Save as:** `after.kicad_pcb`
- **Leadframe:** `{"command": "move_items", "ids": ["R20", "R21"], "dx": 2.54, "dy": -1.27}`
- **Compare:** the whole file.

### 3. Position relative to an item

Position Relative To opens a dialog, so it has no pair.

- **Directory:** `position-relative-item`
- **In KiCad:** select R10 and R7. Right-click > Position > Position Relative To (Shift+P).
  Untick "Use polar coordinates". Press "Select Item..." and click C5's pad 1; the dialog's
  reference line must name pad 1 of C5, not C5. Type Offset X 2.54 and Offset Y -1.27 mm, and
  press OK.
- **Save as:** `after.kicad_pcb`
- **Leadframe:**
  `{"command": "position_relative", "ids": ["R10", "R7"], "reference": "C5.1", "dx": 2.54, "dy": -1.27}`
- **Compare:** the whole file. R10, the top-left footprint, lands at (132.08, 48.26), and R7
  moves by the same amount.

### 4. Position relative to the grid origin

- **Directory:** `position-relative-grid`
- **In KiCad:** select R10 and R7. Right-click > Position > Position Relative To (Shift+P).
  Untick "Use polar coordinates". Press "Use Grid Origin". Type Offset X 120 and Offset Y 60 mm,
  and press OK.
- **Save as:** `after-grid.kicad_pcb`
- **Leadframe:**
  `{"command": "position_relative", "ids": ["R10", "R7"], "reference": "grid_origin", "dx": 120, "dy": 60}`
- **Compare:** the whole file. The board sets no grid origin, so it is (0, 0) and R10 lands at
  (120, 60). "Use Local Origin" gives the same file in a fresh session, where the local origin is
  (0, 0): that is `"reference": "origin"` with no frame.

### 5. Swap pad nets reaching unselected pads

When the copper of a swapped net reaches a pad that isn't selected, Swap Pad Nets asks what to
do with it, so this case has no pair. Leadframe always takes the dialog's default answer.

- **Directory:** `swap-pad-nets-unselected`
- **In KiCad:** with Pads ticked in the selection filter, click R10's pad 1, then Shift+click
  its pad 2. The status bar must show two pads, not R10. Right-click > Swap Pad Nets. The dialog
  lists the unselected pads, U4's pad 1 among them. Press "Ignore Unselected Pads".
- **Save as:** `after-unselected.kicad_pcb`
- **Leadframe:** `{"command": "swap_pad_nets", "ids": ["R10.1", "R10.2"]}`
- **Compare:** the whole file. R10's pads trade nets, the tracks from each pad take the other
  net, and U4's pad 1 and the other unselected pads keep theirs.

### 6. Paste Leadframe's copy in KiCad

- **Directory:** `paste-leadframe-copy`
- **Leadframe, first:**
  `{"command": "copy_items", "ids": ["R21", "00000000-0000-0000-0000-000054033055"], "x": 0, "y": 0}`
  changes nothing. Save the result's `text` as `target/tmp/hand/paste-leadframe-copy/clip.txt`.
  The origin (0, 0) leaves every point where it is on the board.
- **In KiCad:** put `clip.txt` on the clipboard (`wl-copy < clip.txt`, or copy all of it from a
  text editor). Edit > Paste (Ctrl+V) and click anywhere on empty board. With the pasted items
  still selected, right-click > Position > Position Relative To (Shift+P), untick "Use polar
  coordinates", press "Use Grid Origin", type Offset X 150 and Offset Y 60 mm, and press OK.
- **Save as:** `after-copy.kicad_pcb`
- **Leadframe:**
  `{"command": "paste", "text": <clip.txt>, "x": -8.115, "y": -42.235, "references": "keep"}`
  (R21 sits at (158.115, 102.235), so this puts it at (150, 60)).
- **Compare:** the whole file, but for the pasted items' UUIDs, which each side makes up. The
  board has two R21s, both sides keeping the reference, and the pasted track keeps
  `/pic_sockets/VCC_PIC`.

### 7. Paste Special

- **Directory:** `paste-special`
- **Leadframe, first:** make `target/tmp/hand/paste-special/clip.txt` as in entry 6, with
  `{"command": "copy_items", "ids": ["R21", "00000000-0000-0000-0000-000054033055"], "x": 0, "y": 0}`.
- **In KiCad:** put `clip.txt` on the clipboard. Edit > Paste Special (Ctrl+Shift+V). The
  dialog opens with "Keep existing reference designators, even if they are duplicated"
  selected: under Reference Designators, select "Assign unique reference designators to pasted
  symbols" instead. Tick "Clear net assignments" and press OK. Click anywhere on empty board,
  then right-click > Position > Position Relative To (Shift+P), untick "Use polar coordinates",
  press "Use Grid Origin", type Offset X 150 and Offset Y 60 mm, and press OK.
- **Save as:** `after-paste-special.kicad_pcb`
- **Leadframe:**
  `{"command": "paste", "text": <clip.txt>, "x": -8.115, "y": -42.235, "clear_nets": true}`
  (`references` is `"unique"` by default).
- **Compare:** the whole file, but for the pasted items' UUIDs. The pasted footprint is R22, the
  first number after R21 that the board doesn't have, and neither its pads nor the track has a
  net.

## issue22316 into pic_programmer

### 8. Paste text copied in KiCad

KiCad's paste through the API runs its move inside the request and never returns (see
`README.md`), so `paste` has no pair. Here KiCad copies from one board, and both paste into
another. KiCad's Copy takes the item point nearest the cursor as the copy's origin, so the two
pastes are lined up on R302's position rather than on the origin.

- **Directory:** `paste-kicad-copy`
- **Board:** `vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb`, set up as above.
  Also copy `vendor/kicad/qa/data/pcbnew/issue22316/issue22316.kicad_pcb` and its
  `.kicad_pro` into `target/tmp/hand/paste-kicad-copy/source/`.
- **In KiCad:** set the grid to 0.1 mm. Open `source/issue22316.kicad_pcb`, select R302 and the
  track from (107.4625, 113) (UUID `5a341f0a-33cd-4f6b-b817-6ab3d84fa3c7`), and Edit > Copy
  (Ctrl+C). Paste the clipboard into a text file and save it as
  `target/tmp/hand/paste-kicad-copy/clip.txt`. Open `kicad/pic_programmer.kicad_pcb`, Edit >
  Paste (Ctrl+V) and click anywhere on empty board. With the pasted items still selected,
  right-click > Position > Position Relative To (Shift+P), untick "Use polar coordinates",
  press "Use Grid Origin", type Offset X 150 and Offset Y 60 mm, and press OK.
- **Save as:** `after-paste.kicad_pcb`, from `pic_programmer`.
- **Leadframe:** read R302's `(translate px py)` in `clip.txt`, then
  `{"command": "paste", "text": <clip.txt>, "x": 150 - px, "y": 60 - py, "references": "keep"}`
- **Compare:** the whole file, but for the pasted items' UUIDs, which each side makes up. R302
  lands at (150, 60) with its nets: the demo has none of them, so both add them by name. Its
  path is gone.

## issue18878

Edit Track & Via Properties opens a dialog, so `edit_tracks_and_vias` has no pair. The board
for entries 9 and 10 is `vendor/kicad/qa/data/pcbnew/issue18878.kicad_pcb`.

### 9. Edit tracks and vias to set values

The dialog offers only the board's predefined sizes, so the values here are ones the QA board's
project lists.

- **Directory:** `edit-tracks-values`
- **In KiCad:** Edit > Edit Track & Via Properties... Under Scope, leave Tracks and Vias (and
  all four via types) ticked. Under Filter Items, tick "Filter items by net:" and pick
  `SPI1_MOSI`; leave the other filters unticked. Under Action, select "Set to specified
  values:", set Track width to the 0.300 mm entry and Via size to the 0.800 / 0.400 mm entry,
  and leave Layer, Via annular rings and Via protection features on "-- leave unchanged --".
  Press "Apply and Close".
- **Save as:** `after-values.kicad_pcb`
- **Leadframe:**
  `{"command": "edit_tracks_and_vias", "filter": {"net": "SPI1_MOSI"}, "set": {"track_width": 0.3, "via_size": 0.8, "via_drill": 0.4}}`
- **Compare:** the whole file. The net's tracks become 0.3 mm wide and its two vias 0.8 mm
  with a 0.4 mm drill; nothing else changes.

### 10. Edit tracks and vias to net class values

- **Directory:** `edit-tracks-net-class`
- **In KiCad:** Edit > Edit Track & Via Properties... Leave Scope as it opens, with everything
  ticked. Under Filter Items, tick only "Filter items by layer:" and pick B.Cu (untick "Filter
  items by net:" if KiCad remembered it ticked). Under Action, select "Set to net class /
  custom rule values". Press "Apply and Close".
- **Save as:** `after-net-class.kicad_pcb`
- **Leadframe:**
  `{"command": "edit_tracks_and_vias", "filter": {"layer": "B.Cu"}, "set": "net_class"}`
- **Compare:** the whole file. Every B.Cu track becomes 0.15 mm wide: `netclass_01` and
  `netclass_02` set no width, so their nets take the `Default` class's. Every via starts on
  F.Cu, so the layer filter leaves the vias as they are.

## orientation_drc

Edit Text & Graphics Properties opens a dialog, so `edit_text_and_graphics` has no pair. The
board for entries 11 and 12 is `vendor/kicad/qa/data/pcbnew/orientation_drc.kicad_pcb`.

### 11. Edit text and graphics to set values

- **Directory:** `edit-text-values`
- **In KiCad:** Edit > Edit Text & Graphics Properties... Under Scope, tick only "Reference
  designators". Under Filter Items, tick "By layer:" and pick F.SilkS; leave the other filters
  unticked. Under Action, select "Set to specified values:", set Text width to 1.2 mm and Text
  height to 1.3 mm, and leave every other value on "-- leave unchanged --" and its tick box
  undecided. Press "Apply and Close".
- **Save as:** `after-values.kicad_pcb`
- **Leadframe:**
  `{"command": "edit_text_and_graphics", "filter": {"references": true, "layer": "F.SilkS"}, "set": {"text_width": 1.2, "text_height": 1.3}}`
- **Compare:** the whole file. R1's and R2's references become 1.2 by 1.3 mm. Their
  `${REFERENCE}` texts are on F.Fab, so the layer filter leaves them as they are.

### 12. Edit text and graphics to layer defaults

- **Directory:** `edit-text-defaults`
- **In KiCad:** Edit > Edit Text & Graphics Properties... Under Scope, tick all nine boxes.
  Untick every filter under Filter Items. Under Action, select "Set to layer and dimension
  default values:" (the label once the dimension boxes are ticked). Press "Apply and Close".
- **Save as:** `after-defaults.kicad_pcb`
- **Leadframe:** `{"command": "edit_text_and_graphics", "set": "layer_defaults"}`
- **Compare:** the whole file. The project's defaults apply: the silk lines go from 0.12 to
  0.1 mm and the references' thickness from 0.15 to 0.1 mm; the `${REFERENCE}` texts and the
  datasheet fields take the fab size, 1 mm, and thickness, 0.15 mm. The board text keeps its
  bold, which the defaults don't set.

## issue8883

### 13. Cleanup tracks and vias

Cleanup Tracks & Vias opens a dialog, so `cleanup_tracks_and_vias` has no pair.

- **Directory:** `cleanup`
- **Board:** `vendor/kicad/qa/data/pcbnew/issue8883.kicad_pcb`
- **In KiCad:** Tools > Cleanup Tracks & Vias... Under Actions, untick "Refill zones before and
  after cleanup" and tick the other six boxes: "Delete tracks connecting different nets",
  "Delete redundant vias", "Delete vias connected on only one layer", "Merge co-linear
  tracks", "Delete tracks unconnected at one end" and "Delete tracks fully inside pads". Untick
  every box under Filter Items. Press "Build Changes", note the list under "Changes to be
  applied:", then press "Update PCB".
- **Save as:** `after-cleanup.kicad_pcb`
- **Leadframe:** first
  `{"command": "cleanup_tracks_and_vias", "delete_tracks_in_pads": true, "dry_run": true}`,
  whose `items` should match the list, then
  `{"command": "cleanup_tracks_and_vias", "delete_tracks_in_pads": true}`.
- **Compare:** the list against the dry run's `items`, by reason and item, then the whole file.
  Where two tracks merge, KiCad keeps the one it holds first in memory and Leadframe the one
  earlier in the file, so the merged track's UUID, and the direction of its ends, can differ.
  A track at the very edge of a pad can be judged inside it by one and not the other.

## issue4257

### 14. Remove unused pads

Remove Unused Pads opens a dialog, so `remove_unused_pads` has no pair.

- **Directory:** `remove-unused-pads`
- **Board:** `vendor/kicad/qa/data/pcbnew/issue4257.kicad_pcb`
- **In KiCad:** first save the board unchanged as `before-unused-pads.kicad_pcb`. With nothing
  selected, Tools > Remove Unused Pads... Tick "Vias" and "Pads", leave "Selected only"
  unticked and "Keep outside layers" ticked, as it opens. Press "Remove Unused Layers".
- **Save as:** `after-unused-pads.kicad_pcb`
- **Leadframe:** `{"command": "remove_unused_pads", "mode": "keep_start_end"}`
- **Compare:** the whole file. U1's 40 through-hole pads go from `(remove_unused_layers no)` to
  `yes` and gain `(keep_end_layers yes)` and `(zone_layer_connections)`; the two through vias
  gain `(remove_unused_layers yes)`, `(keep_end_layers yes)` and `(zone_layer_connections)`.
  The blind via from F.Cu to In1.Cu spans one layer pair, so it stays as it was. Then open
  Remove Unused Pads again, press "Restore All Layers" and save again; run
  `{"command": "remove_unused_pads", "mode": "restore"}` on Leadframe's board too and save.
  Both files match `before-unused-pads.kicad_pcb`.

## creepage

Rename Net and Delete Net are in the net inspector, a panel the API can't drive, so
`rename_net` and `delete_net` have no pair. The board for entries 15 and 16 is
`vendor/kicad/qa/data/pcbnew/creepage/creepage.kicad_pcb`. Its project puts GND in the GND class
by name.

### 15. Rename a net

- **Directory:** `rename-net`
- **In KiCad:** View > Panels > Net Inspector. In the panel, right-click GND > Rename Selected
  Net..., replace the `GND` it shows with `AGND` and press OK.
- **Save as:** `after-rename.kicad_pcb`
- **Leadframe:** `{"command": "rename_net", "net": "GND", "name": "AGND"}`
- **Compare:** the whole board file. C1's and R2's GND pads and the GND tracks name AGND. The
  saved `creepage.kicad_pro` still assigns GND, not AGND, to the GND class, as KiCad's rename
  leaves the assignments; Leadframe doesn't write the project. Undo isn't compared: KiCad's
  rename can't be undone.

### 16. Delete a net

- **Directory:** `delete-net`
- **In KiCad:** View > Panels > Net Inspector. In the panel, right-click `Net-(R1-Pad2)` >
  Delete Selected Net. KiCad asks "Net 'Net-(R1-Pad2)' is in use.  Delete anyway?" (two
  spaces): press Yes.
- **Save as:** `after-delete.kicad_pcb`
- **Leadframe:** `{"command": "delete_net", "net": "Net-(R1-Pad2)"}`
- **Compare:** the whole board file. Pad 2 of R1 and of R2 and the net's two tracks are on no
  net, and nothing else changes. The board has no zones to go stale.
