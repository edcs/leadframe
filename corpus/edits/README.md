# Reference edits

Each directory here is one edit, made by KiCad and replayed by Leadframe. It holds:

- `edit.toml`: the source board, the KiCad build that made the files, the edit as KiCad steps
  (`kicad`) and as Leadframe commands (`leadframe`), and `new_ids`.
- `before.kicad_pcb`: KiCad's own save of the source board, with no edit.
- `after.kicad_pcb`: KiCad's save after the `kicad` steps; or, for a `compare = "copy"` pair,
  `copy.txt`: the text KiCad copies for the selection.

## Making a pair

`cargo xtask kicad-refs` makes every pair, and `--only <name>` makes one. It needs the
`kicad-nightly` package that `corpus/oracle.toml` records. For each pair it:

1. copies the source board and its project into `target/tmp/kicad-refs/<name>/`, so nothing
   KiCad writes beside them lands in `vendor/`;
2. starts `kicad-cli-nightly api-server` on that copy, headless, with its socket and temporary
   files in `target/tmp/kicad-refs/`, or for a `driver = "gui"` pair the board editor (see
   below), and saves the board as `before`;
3. sends the items the edit touches back unchanged (`UpdateItems`) and saves again. If that
   save differs from `before`, the API itself changes those items, so the pair is refused and
   the property that moved is named;
4. runs the `kicad` steps in order, saves `after` (or copies the selection into `copy.txt`),
   and writes the installed package into `kicad_build`.

KiCad is killed when the pair is done. `--check` makes every pair again into `target/tmp`
and fails if a `before` or `after` differs from the committed one, for when the KiCad pin moves.

## Writing `edit.toml`

```toml
source = "vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"
kicad_build = "..."   # written by kicad-refs
new_ids = "none"      # or "in_order"

[[kicad]]
"@type" = "type.googleapis.com/kiapi.common.commands.UpdateItems"
items = [
    { "@type" = "type.googleapis.com/kiapi.board.types.FootprintInstance", id = { value = "<uuid>" }, position = { x_nm = 120000000, y_nm = 80000000 } },
]

[[leadframe]]
command = "move_footprint"
id = "U1"
x = 120.0
y = 80.0
```

KiCad requests are protobuf JSON for the messages in `vendor/kicad/api/proto`, with proto
field names. A request's document is filled in when it leaves it out. An `UpdateItems` item
names its item by `id` and gives only the fields that change: it is laid over the item as
`GetItemsById` returns it, tables merged key by key and anything else replaced. The API reads
every point of a footprint's children as absolute, so when an item moves a footprint's
`position` and gives no `definition`, the board points of its children and fields move by the
same offset, as the board editor's move does. A pad's custom shapes are relative to the pad and
stay put. Only child types the tool knows are moved; a footprint with any other kind of child
is refused, naming the type.

A pair the headless server can't make says `driver = "gui"`, and its `kicad` steps can also
be:

```toml
[[kicad]]
select = ["<uuid>", ...]        # the editor's selection becomes exactly these items

[[kicad]]
action = "pcbnew.InteractiveEdit.rotateCw"   # the editor runs one of its actions

[[kicad]]
key = "Return"   # a key pressed on the editor's display, by its X keysym name
```

A `key` step goes to the display through XTEST, with `libX11` and `libXtst` opened when it
runs. When one follows an `action`, the pointer is put over the canvas before the action, and
the action may leave an interactive tool running for the key to end; kicad-refs then waits up to
10 s for KiCad to stop answering busy.

With `compare = "copy"`, nothing is saved after the steps: the text KiCad's
`SaveSelectionToString` gives for the selection goes in `copy.txt`, and the replay compares it
with the `text` of the last Leadframe command's result (`copy_items`).

Leadframe commands are envelopes as the public interface takes them, run in order on the
`before` board. KiCad opens the source with its project, but the replay opens `before` without
one, so a command whose result rests on the project's settings, such as the default net class's
via size, gives those values itself. A command that takes no such values, such as
`change_track_width`, needs the project: with `project = true`, kicad-refs writes the source's
`.kicad_pro` beside the pair as `before.kicad_pro`, which the replay opens with `before`. When the edit adds items, each side makes up its own UUIDs: with
`new_ids = "in_order"` the UUIDs new in Leadframe's save are renamed, in file order, to those
new in KiCad's before the two are compared.

## Edits KiCad's API can't make

`UpdateItems` refuses a pad on its own: the reply is `IRS_OK`, but the item's status is
`ISC_INVALID_TYPE` ("Tried to create a pad in UNDEFINED, which is not a footprint"), and the
board doesn't change. A pad's own properties, such as its shape, can only change through its
footprint's `definition`, so `set_properties` has no pair for a pad.

`ParseAndCreateItemsFromString` creates nothing in this build: the handler checks the document
and returns an empty `CreateItemsResponse` (`handleParseAndCreateItemsFromString` in
`pcbnew/api/api_handler_board.cpp`), and the board saves unchanged. So `add_items` has no pair
for pasted text, such as a footprint copied from another board. `add-track` gives a track as
pasted text, and KiCad makes it through `CreateItems`.

## The board editor

A `driver = "gui"` pair is made by `pcbnew-nightly` on a virtual display: `Xvfb` picks a free
display, and the editor opens the board copy there with the API server on. Each session lives
in `target/tmp/kicad-gui/<pid>/`: `KICAD_CONFIG_HOME` is a copy of `xtask/kicad-gui-config/`,
and `TMPDIR`, where the editor puts its socket (`kicad/api.sock`), is beside it. The config
holds only what the harness needs, and KiCad fills in the rest with its defaults:

- `kicad_common.json`: the API server on, and the first-run questions answered;
- `pcbnew.json`: a 0.1 mm grid, magnetic snapping off, and a 90° rotation step;
- empty `sym-lib-table`, `fp-lib-table` and `design-block-lib-table`, without which the
  first-run wizard opens and blocks the editor.

Kicad-refs refuses two kinds of action, killing the session and naming the action:

- one that doesn't return within 10 s: a dialog, or a move run inside the request, as paste
  does;
- one that returns `RAS_OK` but leaves an interactive tool waiting for the mouse, as
  duplicate does, unless a `key` step follows it. After each action kicad-refs asks
  `GetBoardBoundingBox` once, with no retry, and an `AS_BUSY` answer means a tool is still
  running.

Kicad-refs needs `Xvfb` and `pcbnew-nightly` for these pairs, and stops if either is missing.

What the editor does through the API, found with this build:

- `RunAction` runs the action with `true` as its parameter, in place of the action's own
  (`handleRunAction` in `pcbnew/api/api_handler_board.cpp`). An action that reads a number
  from it gets 0: `rotateCcw` and `rotateCw` both turn clockwise, so pairs use `rotateCw`.
- The rotation centre of a lone item is its position, not snapped to the grid
  (`EDIT_TOOL::updateModificationPoint`). A footprint turned by the editor also has its text
  kept upright (`FOOTPRINT::Rotate`), so `rotate-footprint` picks a footprint whose text ends
  upright, and setting its orientation gives the same file.
- The centre of several items is snapped to the grid, and also to points on the edges of
  shapes and reference images on the active layer (F.Cu), even with magnetic snapping off
  (`PCB_GRID_HELPER::computeAnchors`'s points on elements). How near counts depends on the
  zoom, so a pair's selection keeps such edges away from its centre: `mirror-v-text` mirrors an
  image on Edge.Cuts for this reason.
- `flip`, `mirrorHoriontally` (KiCad's spelling) and `mirrorVertically` read no parameter, so
  they run as in the editor. `rotateCcw` is on the hand-check list.
- `common.Interactive.duplicate` returns `RAS_OK` with the copy following the cursor. Until
  the move ends, KiCad answers `AS_BUSY` to every request that edits or saves, `RunAction` with
  `common.Control.cursorClick` too, so the API can't end it. An Enter key (a `key` step) does.
  The move warps the pointer to a point of the copy, then snaps the pointer's position to the
  grid, so the copy can move by about a pixel, rounded to the grid: at the zoom the editor opens
  with, R21 at (158.115, 102.235) went to (157.9, 102). The duplicate pairs run
  `common.Control.zoomFitSelection` first, which makes a pixel far smaller than the 0.1 mm
  grid, and duplicate D1, whose pads sit on the grid, so the copy lands on the original.
  `pcbnew.InteractiveEdit.duplicateIncrementPads` reads no parameter, and on a board gives the
  same file as Duplicate. The demo's UUIDs all start with zeros, so a copy's random UUID sorts
  after every footprint on its layer in both saves, and the new UUIDs match in file order.
- The `pcbnew.AlignAndDistribute` actions read no parameter, so they run as in the editor.
  An alignment lines up on a locked item first, then on one whose box holds the cursor, and
  only then on the extreme item. Leadframe has no cursor and always takes the extreme item, so
  the align pairs keep their items away from the pointer; they match, so none is under it.
- `pcbnew.InteractiveEdit.swap` and `pcbnew.InteractiveEdit.swapPadNets` read no parameter,
  and both take the selection in the order it was made, which a `select` step sets to the order
  of its list. Swap leaves tracks out, so the three-item pair swaps vias. Swap Pad Nets asks
  whether to change unselected pads that the copper of a swapped net reaches, so its pair picks
  pads that no copper joins on their nets.
- `common.Interactive.group`, `common.Interactive.ungroup` and the `common.Control` justify
  actions read no parameter. Group selects nothing for a footprint's child and checks no
  locks; Ungroup takes the selection as it is. A justified text keeps its position, so only
  its `justify` changes, but KiCad's save sorts texts with their attributes, so the text can
  move in the file.
- `pcbnew.InteractiveEdit.changeTrackWidth` and `pcbnew.Control.changeTrackLayerNext` read no
  parameter. Change Track Width gives the current track width and via size, which with no size
  picked in the toolbar are the project's default net class's, so its pair sets
  `project = true`. Change Track Layer moves every selected track to the layer after the active
  one, F.Cu as the editor opens, not after each track's own; its pair selects F.Cu tracks first,
  as Leadframe takes the first named track's layer for the active one.
- A `select` step can name a footprint's field. `AddToSelection` answers a field with its
  field number as `id` and its UUID in `text.id`, which kicad-refs reads.
- A pair can start from another pair's `after`: `ungroup` ungroups the group `group` made, and
  `justify-center` centres the texts `justify-left` justified, as the demo has no groups and
  only centred texts. Git stores the shared files once.
- `common.Interactive.paste` (after `common.Interactive.copy`) doesn't return: the pasted
  items follow the cursor inside the request, and neither an Enter key nor a left click sent
  through XTEST ends the move. The 10 s limit catches it.
- `SaveSelectionToString` copies the selection as it stands: no reference point is set after a
  `select` step, so the copy's origin is (0, 0) and every point stays where the board has it.
  The copy pairs give `copy_items` that origin (`x` and `y` 0). A selection holds its items in
  pointer order (`SELECTION::Add`), not the order of the `select` list, and for a board just
  read that is the file's order, which `copy_items` follows. A group's members come after it
  last listed first, which is how the hash set KiCad walks orders a group read from a file.

## Checking

`cargo test -j 8 -p lf-conformance --test edit_pairs` replays every pair from the committed
files and lists each one whose save differs from `after`. It needs no KiCad.
