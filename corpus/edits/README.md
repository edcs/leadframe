# Reference edits

Each directory here is one edit, made by KiCad and replayed by Leadframe. It holds:

- `edit.toml`: the source board, the KiCad build that made the files, the edit as KiCad steps
  (`kicad`) and as Leadframe commands (`leadframe`), and `new_ids`.
- `before.kicad_pcb`: KiCad's own save of the source board, with no edit.
- `after.kicad_pcb`: KiCad's save after the `kicad` steps; or, for a `compare = "copy"` pair,
  `copy.txt`: the text KiCad copies for the selection; or, for a `compare = "search"` pair,
  `results.txt`: the footprints KiCad's chooser lists for a query.
- For a `compare = "project"` pair, also `before.kicad_pro`, the source's project as it was,
  and `after.kicad_pro`, the project KiCad saved after the steps.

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
field names. A request's document is filled in when it leaves it out, as is the `board` of a request that names its board outright (`SetBoardEnabledLayers`). An `UpdateItems` item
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
key = "shift+m"   # a key, by its X keysym name, with any of ctrl, shift and alt held

[[kicad]]
type = "SPI1_MOSI"   # text typed into whatever has the focus

[[kicad]]
menu = ["Edit", "Edit Track & Via Properties..."]   # a menu bar item, then each item it opens

[[kicad]]
window = "Move Item"   # wait for a window whose title holds this; look there first after

[[kicad]]
window_gone = "Footprint Chooser"   # wait for no window whose title holds this to show

[[kicad]]
click = "OK"   # the widget with this name; `role = "menu item"` narrows it, `button = "right"`

[[kicad]]
click = "Tracks"      # with `offset`, that many pixels right of and below the widget's middle,
offset = [0, 80]      # for a control KiCad draws that isn't on the bus, such as a grid

[[kicad]]
click_after = "Filter items by net:"   # the first widget with `role` from this label on
role = "panel"

[[kicad]]
click_canvas = [0.5, 0.5]   # the canvas, at fractions of its width and height; `button` too

[[kicad]]
fill = "Move X:"   # the first text box from this label on gets this text
text = "2.54"

[[kicad]]
fill = "Dielectric 2"   # `skip` passes over that many text boxes first, for a row of boxes
skip = 1                # that only its first label names
text = "1.2"

[[kicad]]
check = "Use polar coordinates"   # tick or untick a check box, or select a radio button
value = false

[[kicad]]
choose = "Track width:"   # pick an item in the first drop-down list from this label on
item = "Track: 0.300 mm (11.81 mils)"

[[kicad]]
clipboard = "clip.txt"   # this file, from the pair's directory, goes on the clipboard

[[kicad]]
save_table = "Changes to be applied:"   # the cells of the table after this label, one a line,
file = "changes.txt"                     # go in this file beside edit.toml

[[kicad]]
save_widgets = "Board Setup"   # what this window shows, one widget a line, goes in this file
file = "shown.txt"             # beside edit.toml, or check.toml for a setup check

[[kicad]]
save_chooser = "0603"   # the first `rows` footprints the footprint chooser lists for this
rows = 10               # query, as `Lib:Name`, one a line, go in this file beside edit.toml
file = "results.txt"
```

Input goes to the display through XTEST, with `libX11` and `libXtst` opened when it runs. Widgets
are found by name on an accessibility bus of the session's own (AT-SPI, see below): a button's
or check box's label, a list cell's text, a drop-down list's current item. A label names the
text box or list after it. A look searches the window of the last `window` step first, then any
window the editor shows, among the widgets on the screen. While nothing matches it looks again,
for up to 10 s; several matches fail the step at once. A step that sets something (`fill`,
`check`, `choose`) reads it back. When no widget matches, the error lists the names it found
instead. `click_canvas` finds the canvas as the largest window the editor maps. A pair that
clicks an item zooms to it first (`common.Control.zoomFitSelection`) and picks the point per
pair: the middle lands on the item zoomed to, but where another item lies there too, as a track
ending on a pad, a point off the middle can be needed.

Input steps don't wait for what they start, with two exceptions. A `click_canvas` waits up to
10 s for the window of the last `window` step to go, as a dialog the step before closed may
still cover the canvas; after other input, such as Ctrl+V or a dialog button that hands over to
the canvas, it also waits for the tool that input starts (KiCad answers busy). A `menu` step
waits for each item it opens to stay in place on two looks, then for 600 ms from the click that
opened its menu in all: GTK ignores a click on a menu it opened less than 500 ms before
(`MENU_SHELL_TIMEOUT` in `gtkmenushell.c`), which no look can show. Each `select`, `action` and
request step, and the save at the end, first waits up to 10 s for the editor to be idle: no
window open but the editor's own, and no tool running. When an input step follows an `action`,
the pointer is put over the canvas before the action, and the action may leave an interactive
tool running for the input to end.

A `save_table` step reads every cell of the table, rows scrolled out of it included, once two
looks running give the same cells, and kicad-refs writes the file with the pair's boards (and
`--check` compares it). The replay doesn't read it: a test does. `cleanup` saves Cleanup Tracks
& Vias' "Changes to be applied" list as `changes.txt`, and `cleanup_lists_the_changes_kicad_lists`
in `edit_pairs.rs` checks that it is the dry run's `items`: the same reasons in the same order,
each naming the item Leadframe names by its net, layer and length.

A `save_widgets` step writes what a window shows, once two looks running give the same: each
label, text box, drop-down list, spin box, check box and radio button on the screen, in tree
order, one a line, as its role, its name and its value separated by tabs, with `greyed` after a
control that is. A text box's value is its text, a check box's `ticked` or `unticked`; a list
shows its current item as its name. The Board Setup checks read it (see below).

A `clipboard` step owns the display's CLIPBOARD selection from a thread of kicad-refs' own,
serving the text as UTF8_STRING, STRING, TEXT and text/plain until the session ends.

With `compare = "copy"`, nothing is saved after the steps: the text KiCad's
`SaveSelectionToString` gives for the selection goes in `copy.txt`, and the replay compares it
with the `text` of the last Leadframe command's result (`copy_items`).

## Project pairs

A `compare = "project"` pair checks an edit to the project file, such as a Board Setup change.
kicad-refs opens the source as `before.kicad_pcb` with its project as `before.kicad_pro`, since
KiCad writes the project's name into the file (`meta.filename`) and the replay opens files of
those names. After the steps it saves the board in place (`SaveDocument`), which writes the
project beside it too when it changed, and keeps both: the board as `after.kicad_pcb` and the
project as `after.kicad_pro`. The source's project goes in `before.kicad_pro` unchanged. The
replay copies `before.kicad_pcb` and `before.kicad_pro` to a scratch folder, runs the Leadframe
commands there, ends with a `save`, and compares the saved project with `after.kicad_pro` byte
for byte, as well as the board with `after.kicad_pcb`.

A request whose document is `{ type = "DOCTYPE_PROJECT" }`, with no project, gets the open
board's. The board's document gives the project's folder without the trailing `/` KiCad
compares a project request's path with (`validateProject` in
`common/api/api_handler_common.cpp`), so kicad-refs adds it. `SetTextVariables` writes the
project at once (`SETTINGS_MANAGER::SaveProject`); the save after it finds nothing more to
write. KiCad also copies the project's text variables into the board as `(property ...)` nodes
when it saves (`BOARD::SynchronizeProperties`), so `text-variable-add`'s board changes too.

A request with a `project` field of its own (`SetNetClassAssignments`, which refuses one
without it, and `SetNetClasses`) gets the open board's project the same way. The `net-class-*`
pairs change net classes through those two requests; KiCad saves them with the board. A class
`SetNetClasses` is given takes the request's `priority`, unset meaning 0, so a pair that edits
the Default class in place gives it the Default class's own, 2147483647.

KiCad's API sets neither the Defaults nor the Formatting page of Board Setup, so `setup-defaults`
and `setup-formatting` are made by the board editor (`driver = "gui"`): File > Board Setup...,
then the page. The dialog opens with the focus in its search box, and a search reads every page
in the background, after which OK stores every page's settings: the board gains a stackup and
an empty `(zone_defaults)` whichever page changed. So the pairs press Tab to reach the page tree
and type the start of a page's title, which the tree's type-ahead selects, and only the pages
shown store anything. The Defaults page's grid is drawn by KiCad and isn't on the accessibility
bus, so `setup-defaults` changes the dimension fields only; the project KiCad saves still holds
every grid value as the panel stores it.

KiCad's API can set the pre-defined sizes and microvia stacks (`SetBoardDesignRules`), but the
request also replaces every violation severity and DRC exclusion, so `setup-sizes` and
`setup-microvia-stacks` use the board editor too. The tree's type-ahead drops a letter that
comes after its prefix has lapsed, and a page that is slow to build (Physical Stackup) lets it
lapse mid-word, so the pairs pick Formatting first, wait out the prefix with looks at the window,
and type "Pre". The pages' grids and buttons aren't on the bus and the dialog's Tab order skips
the page, so the pairs click a grid below its label (`offset`), or the add button from the
Import button, and fill the grids with the keyboard. A page that has been shown stores its
settings at OK: Pre-defined Sizes stores its lists behind the "use net class" slot even when
nothing changed, so the microvia pair starts from a board whose project already holds them.

KiCad's save writes the project when its settings no longer match what it read, not only when
a setting changed (`JSON_SETTINGS::SaveToFile`, which also skips a write whose bytes equal the
file's). A save that changes nothing writes out most corpus projects whole, such as the short
`empty-styled.kicad_pro`, but leaves a few alone though a forced write would differ, such as
`pic_programmer.kicad_pro`, whose board settings KiCad migrates from version 3 without counting
it as a change. The project oracle (`cargo xtask project-oracle`) always forces the write.

A pair whose Leadframe command doesn't exist yet says `pending = "<command>"`, and may leave
out its `leadframe` steps. The replay skips it with a message while the command doesn't exist,
and fails once it does, until the pair gets its commands and drops `pending`.

The `setup-layers-*` pairs change the board's layers in the board editor's dialog, which needs
the board's project: without one every page is read-only. The copper count is set on Physical
Stackup, which spreads the board's thickness over the dielectric layers again; KiCad's API
(`SetBoardEnabledLayers`) leaves the stackup alone, so it can't make these pairs. Their boards
are small ones with a project: `stackup-4` (four layers with a stackup, made from Leadframe's
`inner_layers` test fixture without its items), `stackup-2` (KiCad's save of `stackup-4` taken to
two layers by `setup-layers-stackup-2`) and `layers-2` (`stackup-2` without its stackup).
`setup-layers-stackup-2` and `setup-layers-stackup-4` go from four layers to two and back,
`setup-layers-4` takes the board with no stackup to four layers, which gives it one, and
`setup-layers-2` makes items on the inner layers and off them through the API, goes to two
layers and accepts KiCad's warning that the items on the removed layers go. Each pair presses
Tab to reach the page tree and types "P", whose type-ahead picks Physical Stackup. Showing that
page builds Board Setup's Zones page too, which stores zone defaults for each copper layer at OK,
written as an empty `(zone_defaults)` when none holds a value: the boards carry a zone default of
their own, so the section is there before and after. `setup-layers-rename` renames a layer: Up
from the page tree reaches Board Editor Layers whichever page the dialog opens on, and the pair
renames a row near the top, as rows further down are scrolled out of the panel.

`new-board.kicad_pro` and `new-board.kicad_pcb` are what KiCad's New Project writes for a project
called `new-board`, which `new_board` is checked against. `cargo xtask new-project` makes them.
New Project copies the default template's project file (`{"meta": {"version": 1}}`), loads it
into a project of its own with no board and saves it with a forced write, then writes the board
stub. The project manager's template chooser is a web view, so the tool takes those steps
through the headless API server instead: it opens the copied template as a project document
and saves it with `SetTextVariables`, once with a variable and once without, since a plain save
finds nothing changed. The stub is the text New Project formats, with the board file version
and KiCad's major.minor version read from `vendor/kicad`. `setup-new-board-4` sets four copper
layers on that board through Board Setup, as `setup-layers-stackup-4` does; the board has no
zone defaults of its own, so the empty `(zone_defaults)` appears in `after` only.

KiCad's API sets none of the Physical Stackup, Board Finish and Drill Chart pages, and sets the
mask and paste values only with every other design rule, so the `setup-stackup`,
`setup-finish`, `setup-mask-paste` and `setup-drill-chart` pairs use the board editor too, typing
"P", "Board F", "Sold" and "Dr" in the page tree. The stackup page names its rows by the board's
names for their layers (`F.Silkscreen`, and `GND` for `In1.Cu` on `stackup-4`), and a row's text
boxes after the first are reached with `skip`. The loss tangent's box lies past the panel's
right edge, out of reach of a click, so `setup-stackup` leaves it. Showing Board Finish builds
Physical Stackup, which stores a stackup at OK, so `setup-finish` starts from `layers-2`, which
has none, and the board gains one. The finish list opens with its current item, None, under
the pointer; a click on ENIG, near the top of the long list, didn't take, so the pair picks
Immersion gold, near None. Drill Chart's Apply IPC-6012 Class 2 fills both tolerance rows.

KiCad's API doesn't set component classes either, so `setup-component-classes` uses the board
editor, typing "Com" in the page tree. Each assignment's add condition button is drawn by KiCad
and isn't on the accessibility bus, so the pair clicks it from the Custom Assignments label, a
row lower for each condition added, and picks the condition from the menu it opens. A click on
the side list's text doesn't open it, so the pair clicks the list's arrow.

## Board Setup checks

`corpus/setup-checks/<page>/` checks that KiCad's Board Setup shows a page as Leadframe set it.
Its `check.toml` gives a `source` board with its project beside it (without one KiCad shows
every page read-only), the `set_board_setup` commands Leadframe runs (`[[leadframe]]`), and the
`[[kicad]]` steps that open the dialog at the page, as the GUI pairs' steps do.
`cargo xtask kicad-refs --only setup-checks` (or `--only setup-checks/<page>`, and plain
`kicad-refs` after the pairs) runs the commands on a copy of the source named `board.kicad_pcb`,
saves, and writes Leadframe's `board.kicad_pcb` and `board.kicad_pro` beside `check.toml`. The
board editor opens those files and runs the steps, then, as the check asks:

- A check that reads the page ends with a `save_widgets` step writing `shown.txt`, and Cancel.
  Each `[[shown]]` entry names a `field`, as a path into the commands' `fields` (`a.b` for a key
  of an object, `layers[layer=F.Mask].color` for the row whose `layer` is `F.Mask`), and the
  control that shows it: the first widget whose name or text is `label`, then, with `role`, the
  control of that role after it, past `skip` others; without `role`, the widget itself when it
  is a check box or radio button, else the first text box or list after it. A radio button's
  `means` is the value it stands for. The paste clearance box shows its offset and percentage
  together (`-0.03 - 5%`), so its entry names both (`percent_field`). The test compares a number
  as a number in the panel's units (millimetres, with or without ` mm` after it), text as it is,
  and a check box's state with a true or false. Every field the commands set needs an entry,
  unless the check also resaves. `shows` lists labels the page must show, as a sign the steps
  reached it.
- A check with `resave = true` ends with OK, and kicad-refs saves the board in place, which writes
  the project too when KiCad's settings no longer match what it read. KiCad's files go in
  `resaved.kicad_pcb` and `resaved.kicad_pro`, and the test compares them with Leadframe's byte
  for byte. This is for values that aren't on the accessibility bus: the page's
  `TransferDataToWindow` puts Leadframe's values in its controls and `TransferDataFromWindow`
  stores them back, so a value the page reads or stores differently, or drops, sorts or
  renumbers, comes back different. A value Leadframe stored that the page keeps as it is passes,
  so these pages rest on their pairs too (`setup-sizes`, `setup-microvia-stacks`,
  `text-variable-add`, the `net-class-*` pairs), which check the files against KiCad's own edit.
  Equal files would also pass if the steps never reached the page, so every resaving check also
  reads the page before OK: some of its values, or else labels only that page shows, listed in
  `shows`, which `shown.txt` must hold.

The `setup_in_kicad` test reruns the commands and fails when Leadframe's save is no longer the
`board.kicad_pcb` and `board.kicad_pro` KiCad opened, so a change to a page's output has to be
shown to KiCad again. A check whose files kicad-refs hasn't written is skipped, or fails with
`LEADFRAME_REQUIRE_ORACLE` set. Every page `set_board_setup` offers has a check.

How each page is checked:

- Read: Board Editor Layers, Physical Stackup, Board Finish, Drill Chart, Formatting,
  Solder Mask/Paste and Component Classes.
- Read and resaved: Defaults, Text Variables and Microvia Stacks. Defaults' dimension fields are
  read, and its grid of line widths and text styles is resaved. Text Variables' grid is resaved,
  and one cell is read: a click on REV's value cell and F2 open the cell's editor, a text box on
  the bus, and Escape closes it. Microvia Stacks' grid is resaved, and its first preset is read
  from KiCad's microvia stack dialog, which the page's edit button opens (clicked from the
  Import button, as the page's bitmap buttons aren't on the bus), then Cancel; the dialog's end
  layer list shows the board's name for the layer (`GND`), so that value rests on the resave.
- Resaved, with the page's labels read (`shows`): Pre-defined Sizes and Net Classes, whose
  values are all in grids.

The grids are KiCad's `WX_GRID`, which shows nothing on the accessibility bus.

How the pages are reached and read:

- Board Editor Layers' rows have no widget naming their layer: each row is a check box, the
  layer's name in a text box and its type, so a row is found from the row before it, such as
  F.Fab's from F.CrtYd's type label, "Off-board, testing".
- Physical Stackup names each row by a label holding the board's name for the layer (`GND` for
  `In1.Cu` on `stackup-4`), its controls after it in the column order; a thickness shows its
  unit, as `1.2 mm`. The loss tangent's box lies past the panel's edge, out of a click's reach,
  but the bus still shows its text.
- Board Finish's via boxes are named `front` and `back` only, so each is found from its row's
  label.
- Showing Board Finish or Net Classes builds Physical Stackup, and Net Classes builds Zones too,
  which store the stackup, the board's thickness as the stackup's sum and zone defaults at OK.
  Those checks start from boards that already hold them as KiCad stores them: `stackup-4` and
  `setup-layers-stackup-4`'s `after`, whose thickness is its stackup's sum (`stackup-4`'s isn't).
- Microvia Stacks is reached from Pre-defined Sizes (typing its title passes over rule pages),
  which stores its lists at OK, so that check sets a track width there first.
- The Text Variables cell and the microvia edit button are clicked at pixel offsets from the
  Import button, which need measuring again if KiCad's layout changes.

## Place pairs

The `place-footprint*` pairs place a footprint from the stock library on `empty.kicad_pcb`, as
a person does: Place > Place Footprints opens the chooser, the lib id typed in its search box
finds the footprint, and Return picks it. A `window_gone` step waits for the chooser to close,
as a key pressed before then goes to the chooser: `place-footprint-rotated` presses R and
`place-footprint-flipped` presses F while the footprint follows the pointer. A click on the
canvas places it, Escape ends the place tool and Ctrl+A selects the footprint, the board's only
item, so Position Relative To puts its anchor at a known point from the grid origin, which the
empty board leaves at (0, 0). The `place_footprint` command takes that point, with `angle = 90`
for R and `side = "back"` for F. `place-footprint-styled` opens `empty-styled.kicad_pcb`, whose
project sets Board Setup's "Apply defaults to footprints" for fields, text and shapes, and
replays with that project (`project = true`). The replay reads the libraries the harness's KiCad
reads, as the search pairs do, and skips these pairs where the stock library isn't installed.

## Exchange pairs

The `exchange-*` pairs open `exchange.kicad_pcb`: two copies of the stock R_0603_1608Metric and
one of SOIC-8, taken from the place pairs' boards, given references, values and nets, and edited
by hand to drift from the library, then saved by KiCad. `exchange-update-all` and
`exchange-update-reference` run Tools > Update Footprints from Library, and `exchange-change`
runs Edit > Change Footprints. KiCad pairs a new footprint's items with the old ones by how alike
they are, and two equally alike pairs go by pointer order, which no replay can follow, so each
drift leaves one best pairing: R1's top silkscreen line sits where R_0805_2012Metric has its own
rather than both lines moving. A changed item keeps its UUID and an unpaired one gets a new
one, so the pairs use `new_ids = "in_order"`. `exchange-change-rotated` opens `exchange-rotated.kicad_pcb`, one R_0603_1608Metric turned 90°, and checks that the pad-position shift turns with the footprint. The replay reads the libraries the harness's KiCad
reads, as the place pairs do.

## Search pairs

A `compare = "search"` pair checks `search_footprints` against KiCad's footprint chooser. The
`search-*` pairs open `empty.kicad_pcb`, so the chooser's "Already Placed" group is empty, and
the harness's config is fresh, so "Recently Used" starts empty. The harness's global
`fp-lib-table` is the table KiCad's first-run wizard writes: one `Table` row named `KiCad`
pointing at `${KICAD11_TEMPLATE_DIR}/fp-lib-table`, the stock table of the installed
`kicad-nightly`, which KiCad defines itself.

The chooser's tree draws its cells itself (`LIB_TREE_RENDERER`, a `wxDataViewCustomRenderer`),
so GTK gives them no names on the accessibility bus, and `save_table` can't read it. Each cell
still says whether its row can expand, which tells library rows from footprint rows. So
`save_chooser` picks each footprint in turn: it opens the chooser (Place > Place Footprints),
types the query, waits for the tree to change and settle, moves the selection with Up and Down
from the search box to the next footprint row, checking the selected row on the bus, and
presses Return. The place tool selects the footprint it attaches to the pointer, and
`GetSelection` gives its lib id while the tool runs. Two Escapes drop the footprint and end the
tool, so nothing is placed. Each pick goes in the chooser's history, whose "Recently Used" group
heads the tree from the second pick on, so the step skips the first group, and fails unless it
holds as many footprints as were picked (at most 7, what the history shows). When the chooser
lists fewer footprints than `rows`, the file holds all it lists. A row takes about 5 s.

The replay runs the pair's `search_footprints` (with `limit = 10`) on `before.kicad_pcb`, with
libraries read as the harness's KiCad reads them: the global table of
`xtask/kicad-gui-config/11.0`, with `/usr/share/kicad-nightly` as the install. It compares the
lib ids of the result's `items` with `results.txt`, line by line. Where that library isn't
installed, as in CI, the pair is skipped and says so. Leadframe doesn't port the chooser's
"Recently Used" and "Already Placed" groups, which these pairs keep empty.

Leadframe commands are envelopes as the public interface takes them, run in order on the
`before` board. KiCad opens the source with its project, but the replay opens `before` without
one, so a command whose result rests on the project's settings, such as the default net class's
via size, gives those values itself. A command that takes no such values, such as
`change_track_width`, needs the project: with `project = true`, kicad-refs writes the source's
`.kicad_pro` beside the pair as `before.kicad_pro`, which the replay opens with `before`. When
the edit adds items, each side makes up its own UUIDs: with `new_ids = "in_order"` the UUIDs new
in Leadframe's save are renamed, in file order, to those new in KiCad's, and the board is read
and saved again, so a new item sorts among the others by KiCad's UUID, before the two are
compared. The reader rewrites some things an edit can leave, such as a negative text angle, so
that second save may only move lines: if it changes one, the pair fails, naming the line. A table that is only `{ file = "<name>" }` in a Leadframe command stands for the text of
that file, from the pair's directory: the paste pairs give the clipboard text this way, from a
copy pair's `copy.txt`, which a `clipboard` step shares.

The replay assumes KiCad saves `before` unchanged when it reads it again. Two source boards
aren't so, and their pairs start from KiCad's own save of the board, `source.kicad_pcb` in the
pair's directory: issue8883 gives no item a UUID, so KiCad makes up new ones on every read, and
issue4257, an older file, has its layers written without user names until KiCad reads its own
save, which writes them, as Leadframe does.

To make a `source.kicad_pcb` again, after a KiCad whose save differs, point the pair's `source` at
the vendor board for one run, keep KiCad's save of it, and point `source` back:

```sh
sed -i 's|^source = .*|source = "vendor/kicad/qa/data/pcbnew/issue8883.kicad_pcb"|' corpus/edits/cleanup/edit.toml
cargo xtask kicad-refs --only cleanup
cp corpus/edits/cleanup/before.kicad_pcb corpus/edits/cleanup/source.kicad_pcb
git checkout corpus/edits/cleanup/edit.toml
cargo xtask kicad-refs --only cleanup
```

The same goes for `remove-unused-pads` with `issue4257.kicad_pcb`, then
`remove-unused-pads-restore`, which starts from its `after`.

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
- `sym-lib-table`, `fp-lib-table` and `design-block-lib-table`, without which the first-run
  wizard opens and blocks the editor. The symbol and design block tables are empty; the
  footprint table names KiCad's stock table, as the wizard would, for the search pairs.

For the menu and dialog steps the session also runs an accessibility bus: `dbus-daemon` with
AT-SPI's own configuration (`/usr/share/defaults/at-spi2/accessibility.conf`, its socket moved
into the session's directory) and `at-spi2-registryd` on it. The editor gets its address as
`AT_SPI_BUS_ADDRESS`, and no session bus, so GTK puts its widgets there and nothing else is on
it. Each look at the widgets is a child process, `xtask kicad-gui-a11y`, which opens `libatspi`
with `dlopen`: libatspi keeps a cache only its main loop updates, and joins one bus per process.
KiCad's canvas and its other drawn controls show no children there; the net picker, a drawn
control, is reached with `click_after` from its label, and takes typed text and Return.

Kicad-refs refuses two kinds of action, killing the session and naming the action:

- one that doesn't return within 10 s: a dialog, or a move run inside the request, as paste
  does. Its hotkey or menu item opens it outside the request, and the steps after drive it;
- one that returns `RAS_OK` but leaves an interactive tool waiting for the mouse, as
  duplicate does, unless an input step follows it. After each action kicad-refs asks
  `GetBoardBoundingBox` once, with no retry, and an `AS_BUSY` answer means a tool is still
  running.

Kicad-refs needs `Xvfb`, `pcbnew-nightly`, `dbus-daemon` and `at-spi2-registryd` (at-spi2-core)
for these pairs, and stops if any is missing.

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
  they run as in the editor. `rotate-ccw` presses Rotate Counterclockwise's hotkey, R, instead.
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
  pads that no copper joins on their nets. `swap-pad-nets-unselected` picks pads that copper
  does join, runs Swap Pad Nets from the canvas's context menu, and answers "Ignore Unselected
  Pads", which is what Leadframe always does.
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
  only centred texts, and `remove-unused-pads-restore` restores the layers `remove-unused-pads`
  removed. Git stores the shared files once.
- `common.Interactive.paste` (after `common.Interactive.copy`) doesn't return: the pasted
  items follow the cursor inside the request, and neither an Enter key nor a left click sent
  through XTEST ends the move. The 10 s limit catches it. Ctrl+V pressed on the display runs
  the same paste outside the request, and a click on the canvas ends its move. The paste pairs
  then put the pasted items at a known point with Position Relative To, from the grid origin.
- Edit > Paste and Paste Special read the clipboard's text, so the paste pairs put a copy
  pair's `copy.txt` there: `copy-demo-footprint-track`, which Leadframe's `copy_items` matches,
  for Leadframe's copy, and `copy-footprint-track`, from issue22316, for KiCad's copy from
  another board. KiCad's own Ctrl+C takes the item point nearest the cursor as the copy's
  origin, where the API's copy takes (0, 0), but the paste is moved to an absolute point after,
  so the origin doesn't change the board.
- `SaveSelectionToString` copies the selection as it stands: no reference point is set after a
  `select` step, so the copy's origin is (0, 0) and every point stays where the board has it.
  The copy pairs give `copy_items` that origin (`x` and `y` 0). A selection holds its items in
  pointer order (`SELECTION::Add`), not the order of the `select` list, and for a board just
  read that is the file's order, which `copy_items` follows. A group's members come after it
  last listed first, which is how the hash set KiCad walks orders a group read from a file.

## Checking

`cargo test -j 8 -p lf-conformance --test edit_pairs` replays every pair from the committed
files and lists each one whose save differs from `after`. It needs no KiCad.
