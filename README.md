<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/leadframe-mark-on-dark.svg">
    <img src=".github/assets/leadframe-mark-on-light.svg" alt="Leadframe" width="96" height="96">
  </picture>
</p>

<h1 align="center">Leadframe</h1>

<p align="center">
  A KiCad-compatible PCB editor for the browser, built for people and agents to work on the same board.
</p>

<p align="center">
  <a href="#why-leadframe">Why Leadframe</a> ·
  <a href="#what-it-does-today">What it does today</a> ·
  <a href="#not-there-yet">Not there yet</a> ·
  <a href="#how-it-compares">How it compares</a> ·
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#development">Development</a> ·
  <a href="#security">Security</a> ·
  <a href="#licence">Licence</a>
</p>

---

Leadframe serves a project's KiCad boards to your browser. You move and rotate footprints there while a coding agent edits the same board over MCP, and each of you sees the other's changes as they land.

<p align="center">
  <img src=".github/assets/hero.png" alt="The Leadframe board view in its dark theme, showing KiCad's PIC programmer demo board fitted to the window. A toolbar across the top has undo, redo, fit, save and a light-theme switch. On the left, a layer list gives each layer by the board's own name, such as top_layer and bottom_layer, with a colour swatch; below it, the view options offer layer presets, zone display, the active layer, high contrast, the back view, pad numbers and net names. The board fills the middle with copper, silkscreen, outline and pad numbers. On the right, a search box sits above tabs of footprints and nets, and a properties panel. Footprint U3, a 7805 regulator, is selected: the panel lists its position in millimetres, layer, orientation, reference, value and library link. The status bar shows revision 0, an origin picker set to Page with a Y up switch, and a live connection." width="100%">
</p>

An agent that edits a PCB today has two poor choices. It can generate a file and hope, because it can't update a design a person has open in KiCad. Or it can use KiCad's IPC API, which in KiCad 10 only covers the PCB editor. Neither lets you watch the agent work and step in yourself.

Leadframe ports KiCad's PCB editor core to Rust, compiles it to WebAssembly for the browser, and puts a Svelte interface on top. You and an agent drive the same open design through one public command interface.

## Why Leadframe

- **Agents are first-class users.** Each command is defined once, in Rust, and offered both as an MCP tool and over the browser's live connection. [`interface/v0.md`](interface/v0.md) is the versioned public contract, and the JSON Schemas in `schemas/v0/` say the same in machine-readable form. The browser sends the same commands, plus two frames that only the live connection has: `subscribe`, to follow a board, and `reload`, to read its file again.
- **KiCad-compatible files.** Leadframe reads and writes KiCad 11 board files, and the conformance checks compare what it writes with what KiCad writes. If a board can't be written back without loss, Leadframe refuses to save it rather than drop data.
- **Runs in the browser, and you host it.** One native binary, `leadframe serve`, holds the open design, serves the web app and keeps every connected browser in sync. It listens on localhost by default.
- **Ported from KiCad.** Each ported file names the KiCad source file and commit it came from, and the tests check the results against `kicad-cli`. Where KiCad decides something, Leadframe copies the decision.
- **Open source.** GPL-3.0-or-later, in public from the first commit.

## What it does today

You can open a KiCad board, see every item on it as KiCad's editor draws it, inspect it, edit it in the browser (properties, item dialogs, Board Setup, board-wide tools and the clipboard), edit it from an agent with KiCad's edit actions and board tools, and save a file KiCad reads.

- **Server.** `leadframe serve` opens the boards in a project folder and serves the web app, a WebSocket at `/ws` and MCP at `/mcp`. If KiCad or another program changes a board file while it is open, the server reloads it, or reports a conflict when the board has unsaved edits.
- **Browser.** You pan, zoom, hide layers, select any item on the board, read and edit its properties in a panel like KiCad's (values typed or picked from a list, one change for every selected item), select many with KiCad's modifiers or a box, widen a selection along its copper with `U`, move any of them by drag or with `M`, turn footprints, [place footprints from the libraries](#add-footprint), undo, redo and save. A drag on an item in a group moves the whole group, as in KiCad. The item browser lists footprints and nets, and searches references, values, net names and text. Choose a net, or press `` ` `` over an item or with it selected, to highlight its net as KiCad does; Esc clears the selection, then the highlight. The browser draws with WebGL2, and with WebGPU as an option. As you zoom in, pads show their numbers and net names, and vias and tracks their net names, at the zoom KiCad shows them. The layer list hides layers one by one. Next to it, view options set how zones draw (filled, outline or hidden), high contrast (`H`, or `Ctrl+H`, which cycles normal, dimmed and hidden), the back view, whether pads show their numbers, and where net names show (off, pads, tracks or both, as in KiCad), and its presets show KiCad's layer sets (all, front, back, copper, inner copper, front assembly, back assembly and no layers); the back presets turn the board over, and a preset without the active layer makes its first layer the active one, as in KiCad. The ratsnest shows the missing connections for all layers, for visible layers only, or not at all, in straight or curved lines, and its lines follow a part as you drag it. The status bar counts the missing connections. The net list gives each net's count, opens a net to list its missing connections and moves the view to the one you choose, and hides a net's lines. The Local ratsnest tool, as in KiCad, hides a pad's or a footprint's lines with a click, or with the ratsnest off shows them; a click on empty board, Esc or the button again puts them all back. The browser keeps these options per browser.
- **Agents.** The MCP tools are `open_board`, `list_open`, `board_summary`, `list_footprints`, `find_items`, `get_item`, `list_nets`, `list_unconnected`, `list_connected`, `measure`, `board_outline`, `move_footprint`, `rotate_footprint`, `move_group`, `describe_properties`, `set_properties`, `add_items`, `delete_items`, `transform_items`, `arrange_items`, `duplicate_items`, `group_items`, `clipboard`, `board_tools`, `libraries`, `board_setup`, `batch`, `undo`, `redo`, `save` and `render_png`, which returns a picture of the board. The grouped tools each take an `action`, one of the commands in [`interface/v0.md`](interface/v0.md), so the tool list stays short. The editing tools are under [Editing by agents](#editing-by-agents). `render_png` can fit the view to chosen items, highlight items or a net, take KiCad's view options (active layer, high contrast as `normal`, `dimmed` or `hidden`, zone display, the back view, net names), and draw an overlay of lines, outlines, circles and labelled points in the agent's frame, so an agent can check the board against an enclosure drawing or a list of target points. `find_items` finds items by kind, layer, net, footprint, text or area. `get_item` gives an item's exact shape and its properties as KiCad's Properties panel lists them. `list_nets` gives each net's classes, what is on it and how many of its connections are missing. `list_unconnected` lists the missing connections, KiCad's ratsnest lines, and `list_connected` gives what a pad, track or zone is joined to through copper, whatever the nets say. `measure` gives the distance, angle and gap between two points or items. `board_outline` gives the outline and its holes. `list_libraries` lists the footprint libraries KiCad would load for the board, global then project, and says why any doesn't load. `search_footprints` searches the libraries as KiCad's footprint chooser does, with its scores and its order. `get_library_footprint` reads one footprint from a library: its pads, size and file text, read at the file's own format version. Any command with coordinates takes a `frame`, so an agent can work from the drill/place origin with Y up. `move_group` moves a group and everything in it by an offset, as KiCad's group move does. A `batch` applies up to 1000 edits as one revision and one undo step; [`interface/v0.md`](interface/v0.md#batches) lists the commands it takes. Undo history is shared, so a person can undo an agent's change and the other way round.
- **Files.** The reader takes every board in the test corpus, which is KiCad's demos and test data, into typed items, and the writer puts them back. For boards in the current format, the tests compare the output byte for byte with what `kicad-cli` writes. Older boards must come back unchanged when KiCad saves Leadframe's output again. The boards that still differ are listed in `corpus/allowlist.toml`, each with a digest of every line that differs.
- **Lossless saves.** When Leadframe opens a board, it checks that the board survives a write and a read. If it doesn't, `open_board` returns `lossless_save: false` with a reason, and `save` refuses with `lossy_save`. When KiCad's own reader would drop or change something, such as a track on a layer that isn't copper or a zone with no outline, Leadframe does the same and lists it in `open_board`'s `warnings`, by kind and count. Those boards still save.
- **Nets follow copper.** As in KiCad, a track, arc, via or copper shape takes the net of the pads its copper joins. When a board opens, the server spreads nets before anyone sees it and `open_board` counts the items it changed under `warnings` as `net_reassigned`. An edit spreads them too: moving a part so that a pad lands on a loose track gives the track the pad's net, in the same revision and undo step, and the result lists the track with the part. Undo and redo put back the nets they recorded. Zone fills aren't refilled after an edit, as in KiCad with automatic refill off.
- **Item details.** `get_item` returns an item's KiCad S-expression as a saved file writes it, with every item's id written as its `uuid` even where the file gave the item none. Change sets carry Leadframe's replica text instead (see [`interface/v0.md`](interface/v0.md)).
- **Drawing.** The renderer ports KiCad's painter for every item type a board holds: footprints, pads, tracks, arcs, vias, zones, shapes, text, text boxes, tables, dimensions, points, targets, drill maps and charts, groups and generators when selected, reference images and barcodes. Barcodes are stand-ins (see [Not there yet](#not-there-yet)). Table borders draw dashed where the file says so. On the back view, outline-font text is reflected from the file's cached glyphs at KiCad's restroke anchor, and knockout text reads mirrored, as in KiCad. A drill chart is rebuilt from the board's holes when you save and after each edit, undo and redo, as KiCad rebuilds its generated tables; opening a board leaves the charts as the file has them. `cargo xtask render-check` compares each layer with KiCad's own plot of it, so a drawing that drifts from KiCad's fails a check (see [Conformance](#conformance)).

### Editing by agents

An agent changes a board with these commands. Each change is one revision and one undo step; copying changes nothing.

- `describe_properties` lists the properties of a kind of item, or of one item, as KiCad's Properties panel names them, with their types, units and choices.
- `set_properties` sets them on one or many items, such as `{"Width": 0.3, "Net": "GND"}`. Values are in millimetres and degrees, as `get_item` gives them.
- `add_items` adds tracks, arcs, vias, lines and text by kind and properties, or any top-level item, a whole footprint included, as the S-expression KiCad copies to the clipboard. It also adds a user field, such as `MPN`, to a footprint, which `set_properties` then sets by its name. Every added item gets a new UUID.
- `delete_items` deletes items by UUID, reference or `REF.PAD`. Deleting a field hides it, as in KiCad, or with `remove_fields` takes it off its footprint.
- `transform_items` moves, turns, flips or mirrors any selection, as KiCad's editor does.
- `duplicate_items` duplicates items as KiCad's Duplicate does, and can move the copies by an offset. Copies get new UUIDs and keep their references.
- `arrange_items` aligns items on an edge or centre, or distributes them evenly, as KiCad's Align and Distribute do. An alignment lines up on a locked item and leaves it in place. It also places items relative to another item or an origin, swaps items' positions and swaps pads' nets, as KiCad's Position Relative To, Swap and Swap Pad Nets do, and justifies text left, centre or right.
- `group_items` groups items, or ungroups groups, as KiCad's Group and Ungroup do.
- `clipboard` copies items as the text KiCad's Copy puts on the clipboard, and pastes such text at a point, as KiCad's Paste does. Text copied in KiCad pastes in Leadframe, and the other way round. Pasted items get new UUIDs, nets are matched by name, and references are made unique unless you ask to keep them.
- `board_tools` runs KiCad's board-wide tools. `edit_tracks_and_vias` sets the width and layer of tracks and the size of vias across the board, picked by net, net class, layer or size, or sets them to their net classes' values, as KiCad's Edit Track & Via Properties does. `edit_text_and_graphics` sets the layer, line width and text style of footprint fields and text, board text, graphics and dimensions, picked by kind, layer or footprint, or sets them to Board Setup's defaults for their layers, as KiCad's Edit Text & Graphics Properties does. `cleanup_tracks_and_vias` deletes shorting, redundant, dangling and duplicate tracks and vias and merges co-linear tracks, as KiCad's Cleanup Tracks & Vias does, or lists what it would do. KiCad refills zones before it cleans up and Leadframe can't, so the cleanup is refused while a zone's fill is missing or stale, unless the agent asks to use the fills as they are. `remove_unused_pads` sets which copper layers vias and through-hole pads keep where nothing connects, as KiCad's Remove Unused Pads does. `change_track_width` gives tracks and vias Board Setup's current sizes and `change_track_layer` moves tracks to the next or previous copper layer, as KiCad's Change Track Width and Change Track Layer actions do. `rename_net` and `delete_net` rename a net or delete it, leaving its items on no net, as KiCad's net inspector does. `set_padstack` replaces a pad's layers and copper shapes, or a via's diameters and annular rings, in the Normal, Front/Inner/Back and Custom padstack modes, as OK in KiCad's Pad Properties and Track & Via Properties do; `get_item` gives a pad's or a via's padstack in the same shape. `set_zone_settings` changes a zone's layers, name, net, fill and connection settings, or a rule area's keep-outs, as OK in KiCad's zone dialogs does.
- `libraries` places a footprint from a library at a point (`place_footprint`), as KiCad's Place Footprint does: on the front at angle 0, then turned and flipped to the back if asked, with new UUIDs, no nets and the library's reference unless one is given. Board Setup's "apply defaults to footprints" choices restyle it as KiCad does.
- `libraries` also updates footprints from their library footprints, or changes them to another one (`exchange_footprints`), as KiCad's Update Footprints from Library and Change Footprints do: pads keep their nets where they pair up, the footprint keeps its UUID, reference and place, and the dialog's reset options say what else comes from the library. Each footprint is reported as updated, unchanged or not found, with the pads an update moves, adds or removes, and `dry_run` reports that without changing the board. `set_footprint_models` replaces a footprint's 3D model list, as OK in KiCad's Footprint Properties does.
- `libraries` also lists the footprint libraries a board sees with whether each loads (`list_libraries`), searches their footprints as KiCad's footprint chooser does (`search_footprints`), and returns a library footprint's details and file text (`get_library_footprint`).
- `libraries` adds, changes or removes a row of the board's `fp-lib-table`, or of KiCad's global table when asked (`set_library_table`), with the checks KiCad's Manage Footprint Libraries makes on nicknames and URIs, and writes the file as KiCad does. The table is a file, not part of the board, so this one isn't undone by `undo` and can't go in a batch.
- `board_setup` reads and changes KiCad's Board Setup one page at a time, by the page's title (`get_board_setup` and `set_board_setup`). The Board Editor Layers, Physical Stackup, Board Finish, Drill Chart, Defaults, Formatting, Text Variables, Solder Mask/Paste, Pre-defined Sizes, Microvia Stacks, Net Classes, Component Classes and Embedded Files pages are offered so far. Board Editor Layers sets the number of copper layers, which layers the board has and their names and types; a layer that goes takes the board's items on it in the same undo step, and the stackup follows a new copper count as KiCad's Physical Stackup page leaves it. Physical Stackup sets each stackup layer's material, thickness, colour and dielectric values, and the board's thickness follows; Board Finish sets the copper finish, the board's edge and how vias are filled, capped, plugged, tented and covered, as IPC-4761 allows; Drill Chart sets how holes are grouped and marked and their tolerances; Solder Mask/Paste sets the mask and paste clearances. Defaults sets the line widths and text styles new items take by layer class, and the defaults of new dimensions; Formatting sets the dashed line ratios and which footprint children take those defaults when a footprint is placed; Pre-defined Sizes and Microvia Stacks set the track, via and differential pair sizes and the microvia stack presets offered for routing; Component Classes sets the rules that give footprints component classes, which are kept in the project and checked as KiCad compiles them, though Leadframe doesn't yet work out which footprints they match; Embedded Files adds and removes the files the board carries and sets whether it embeds its fonts, which on a server with a font lookup embeds the fonts the board's own text uses, then and at each save. A net class change reaches everything that reads a net's class at once: `list_nets`, the width of a new track on the net and the size of a new via on it, the drill of a via that has none of its own, and the zone fills near copper whose clearance changed, which go stale. A change goes through the panel's own checks, with KiCad's messages, and the next save writes the `.kicad_pro`, making one for a board that had none. KiCad keeps Board Setup changes out of its undo history; here each is one revision and one undo step like any edit. The pages that hold design rules, zones, teardrops and length tuning keep their settings as the project had them and save them back unchanged, but can't be read or changed yet (see [Not there yet](#not-there-yet)). `new_board`, an action of the same tool, starts a board as KiCad's New Project does: it writes the project, the schematic stub and the board stub New Project writes, opens the board, and can set its copper layer count in its first revision.

The library commands read the tables as KiCad does: the global table from KiCad's settings directory, then the board's `fp-lib-table`, whose rows hide global rows of the same name. They read only KiCad's own `.pretty` libraries; a row of another type is listed as not loadable. A machine without KiCad can fetch the library with `leadframe libraries fetch` (see [Footprint libraries without KiCad](#footprint-libraries-without-kicad)). A search over the whole library answers in at most 100 ms once the libraries are loaded.

`undo` and `redo` take back and replay any of these, apart from `set_library_table`, whoever made the change. A `batch` puts edits together so the whole set is one undo step; [`interface/v0.md`](interface/v0.md#batches) lists the commands it takes. `copy_items` and a cleanup's dry run change nothing, so they can't go in one.

A few rules follow KiCad:

- A command on named items refuses a locked item (`exchange_footprints` is the exception: it ignores locks, as KiCad's does), an item in a locked group, or a pad of a locked footprint. Unlock it first, or pass `include_locked: true`. A footprint's field or drawing isn't locked through its footprint, as KiCad's `IsLocked()` has it. `group_items` groups locked items, as KiCad's Group does, and `align_items` lines items up on a locked one and leaves it in place.
- The board-wide tools leave locked items alone and list them in `skipped`. `change_track_width`, `change_track_layer` and `delete_net` refuse them instead, and `cleanup_tracks_and_vias` leaves them alone without listing them. Renaming a net renames it on locked items too, as KiCad's net inspector does.
- A net the board doesn't have is refused. Pass `create_nets: true` to add it; undo takes it off again.
- Nets follow copper after every edit, and zones aren't refilled.
- Outline-font text can be typed and changed. Each change KiCad clears a text's glyphs for lays it out again in the same edit, in the font the server finds for its face, and the result's `fonts_used` names that font, such as Noto Sans standing in for Ubuntu Sans. Undo puts the old glyphs back.
- KiCad snaps the centre of a turn, flip or mirror of several items to the editor's grid. Leadframe has no grid, so pass `grid` in millimetres to snap it; without `grid` the centre stays where it is.

What can't be done yet:

- A pad is made only in the footprint editor, which comes later. `add_items` takes a whole footprint with its pads, but not a pad on its own.

These medians come from `cargo test --release -p lf-api --test perf -- --ignored` on VCU118, on the machine below, measured on 20 December 2026, and the paste on 1 January 2027. They time the command layer in-process, without the MCP round trip.

| Action on VCU118 | Median | Limit |
| --- | --- | --- |
| `set_properties` on a track, by UUID | 0.05 ms | 50 ms |
| `set_properties` on a pad, by `REF.PAD` | 0.9 ms | 50 ms |
| `add_items` of one track | 0.12 ms | 5 ms |
| `delete_items` of one track | 0.14 ms | 5 ms |
| `delete_items` of one pad, by `REF.PAD` | 0.9 ms | 5 ms |
| Undo that pad's delete | 0.34 ms | 5 ms |
| Add one track and undo it | 0.16 ms | 5 ms |
| Move one footprint | 0.57 ms | 5 ms |
| `paste` of 1000 items copied with `copy_items` (100 footprints, 900 tracks and vias) | 170 ms | 1 s |

### Speed and memory

These figures come from a release build of `leadframe` on a Fedora machine with an AMD Ryzen 9 9955HX and 60 GB of RAM, measured on 18 December 2026. VCU118, from KiCad's test data, is a 48 MB file with 2,079 footprints, the largest board in KiCad's demos and test data by footprint count, and has no zones. vme-wren, from KiCad's demos, is a 66 MB file with large zones.

| Action | VCU118 | vme-wren |
| --- | --- | --- |
| Open the board, with the lossy-save check | 3.3 s | 4.1 s |
| Load it in the browser (`load_snapshot`, headless Chromium) | 4.0 s | 2.9 s |
| Move one small footprint | 0.4 ms | 0.5 ms |
| Move one with a pad on the ground net | 0.7 ms | 0.5 ms |
| A batch of 20 moves | 14 ms | 6.5 ms |
| Undo that batch | 14 ms | 5.6 ms |

The server settled at about 480 MiB with VCU118 open and 510 MiB with vme-wren, some 14 s after the open, once its allocator had handed freed memory back. It peaked at about 1,170 MiB and 1,280 MiB while it opened them, and reached about 1,500 MiB while three `render_png` calls ran at once on VCU118.

Every edit brings the connectivity engine up to date and spreads nets. The missing connections of the nets it touched are worked out when something next asks for them. Against the build before connectivity, timed side by side on the same day, opening takes about 0.45 s longer on the server for VCU118 and 0.4 s for vme-wren, and the browser's load 0.45 s and 0.15 s longer. Settled memory is 19% higher for VCU118 and 10% for vme-wren, and the peak 3% and 4.5% higher.

The command times are round trips over MCP to a local server, the medians of several runs. The small footprints are those at most 3 mm across, and the batch moves 20 of them. The query index that `find_items`, hit testing and selection use is built on its own thread alongside the open, from a copy of the board, and the first command that needs it waits for it. `cargo test --release -p lf-inspect --test perf -- --ignored` times the query core's `find_items` over the whole of VCU118: 23 ms for 10,000 items. `cargo test --release -p lf-render --test render -- --ignored vcu118_footprint_move_time` times what a move costs the scene and the query index; with `LEADFRAME_PERF=1` it fails when the median passes 1.5 ms.

In the browser, `pnpm -C web browser:perf` times the viewer's calls on VCU118, on the same machine, in headless Chromium. Chromium there draws through a software rasteriser, so the figures cover the CPU side of each call and say nothing about frame rates on a real GPU.

| Call in the browser | Median | 95th percentile |
| --- | --- | --- |
| `render()`, a frame while panning and zooming | 0.6 ms | 1.0 ms |
| `selection_candidates()`, what a click selects | 0.8 ms | 2.3 ms |
| `hits()`, the items under the pointer | 0.4 ms | 1.3 ms |
| `preview_move()`, one update of a footprint drag (a drag now calls `preview_items()`, not timed here) | 0.1 ms | 0.1 ms |
| `render()`, the frame after a drag update | 0.7 ms | 0.9 ms |
| `ratsnest_ms()`, the lines that follow a drag of a capacitor on the ground net | under 0.1 ms | 0.1 ms |
| `ratsnest_ms()`, the same for the 2,104-pad FPGA | 2.2 ms | 3.0 ms |
| A width typed into Properties, Enter to the change set applied | 18 ms | 30 ms |
| `apply_change_set()`, a paste of 1,000 items (100 passives with 200 pads, 900 tracks and vias) | 0.21 s | 0.22 s |
| A paste of the same 1,000 items, Ctrl+V to the page settled after the click (software rasteriser) | 13.8 s | 14.5 s |

The same paste on a MacBook Pro with an Apple M5 Max, in Chrome 159 with its window shown so it draws on the GPU, and the server on the same machine, measured on 31 December 2026:

| Paste of 1,000 items on VCU118 | Median | 95th percentile |
| --- | --- | --- |
| Click to the page settled | 444 ms | 605 ms |
| Click to the change set reaching the page | 113 ms | 127 ms |
| `apply_change_set()` | 193 ms | 220 ms |
| The ghost drawn at the pointer | 64 ms | 68 ms |

The picks time a grid of points over the fitted board, and the median stays under the 2 ms target. A drag leaves the board alone until the drop: the viewer draws the dragged footprint into meshes of its own once, hides its original triangles, and from then on moves those meshes on the GPU. So the frame after a drag update costs about what a frame with nothing changed does (0.7 ms against 0.6 ms), for a two-pad capacitor and for the board's 2,104-pad FPGA alike. Once the pointer rests for 100 ms, the footprint is tessellated again where it is and uploaded once, in a real frame; the figure above leaves that frame out, as it follows no drag update. The lines that follow a drag are timed by `pnpm -C web browser:drag`, which fails when they take more than 4 ms a frame at the 95th percentile. For the FPGA, most of that time falls in the preview call, 2.0 ms a move. Pasting 1,000 items takes about 0.6 s of work: the server's `paste` about 0.18 s with its round trip over `/ws`, the browser 0.21 s to apply the change set, and the ghost, the frames' own calls and the selection the rest. A change set writes to the GPU only what it added and blanked, about 8 MB for this paste rather than the layers it drew on again. To do that, the layer buffers keep room to grow, which reserves about 50 MB more GPU memory on VCU118 that isn't written. Under the software rasteriser, though, each of the paste's three frames (the click, the change set, the pasted items selected) keeps the page busy for over 4 s while the whole board is drawn on the CPU, so the page settles after about 14 s there. On a GPU the same paste settles in under half a second, inside the 1 s limit. `pnpm -C web browser:server-perf` times the server's side of the same paste, and `browser:paste-trace` shows where the browser's time goes. The hardware figures are under "Not there yet".

## Not there yet

In what Leadframe does today:

- **Some boards can't be saved yet.** Leadframe refuses to save some boards from KiCad's demos and test data because saving would lose data. The causes are dimension text inside footprints, which KiCad itself moves on a reload, legacy design rules, and the net classes of a board from before KiCad 6 with no project file beside it, both of which KiCad moves into the project file, and a 1 nm drift in some footprint fields. The corpus boards with this refusal are listed under `[lossy_refused]` in `corpus/allowlist.toml`.
- **WebGPU isn't in CI.** Add `?gpu=webgpu` to the address to use it. In Chrome on an Apple Silicon Mac it gets a Metal adapter, draws the same picture as WebGL2, and drags and undoes. That was checked by hand and with `pnpm -C web browser:webgpu`. The end-to-end tests cover only WebGL2, because Chrome on Linux has no WebGPU and headless Chromium's software adapter draws a blank canvas.
- **Dragging the largest footprint pauses twice.** On 2026-12-17, in Chrome 158 with WebGPU on an Apple Silicon Mac (a 60 Hz display, device pixel ratio 1, a 1280 by 1289 window), VCU118 ran at the display's rate:
  - **Wheel zoom.** Notches 40 ms apart at two points, zooming in and out, gave a 16.7 ms median frame gap, a worst gap of 17.8 ms, and no gap over 33 ms. Small, fast deltas did the same. The net-name layout job's slowest step took 4.1 ms.
  - **Dragging a two-pad capacitor.** Every frame drew in time: a 16.7 ms median gap, 18.3 ms at worst. The draw after each pointer move took a median 0.4 ms.
  - **Dragging the 2,104-pad FPGA.** Frames kept the same pace, except for two pauses of about 80 ms. The first comes as the drag starts, when the viewer builds the footprint's preview meshes (44 ms) and uploads them (29 ms). The second comes when the pointer rests and the footprint is drawn again where it is.
- **Outline fonts only on the server.** The server finds fonts as KiCad does, through the system's fontconfig, the board's embedded fonts first. When it opens a board, it lays outline-font text out again in those fonts, as KiCad does, and outline-font text you type or change is laid out again in the same edit, so the browser draws the server's glyphs and a save writes them. The browser doesn't lay text out itself: it draws the glyphs the file or the server gave, and outline-font text without them in KiCad's stroke font. Where the server can't lay text out (its font lookup finds nothing, as where fontconfig can't be loaded, or a workspace has no font lookup), a change to an outline-font text's font, size, style, angle, mirroring or justification is refused, and so is new outline-font text without glyphs; a change to the text alone goes through and drops the glyphs. The API marks text without matching glyphs `approximate`. The render check masks only text in a face the font lookup can't find.
- **Barcodes are stand-ins.** A barcode draws as the outline of its box with a `<kind>: <text>` label, not as the symbol KiCad builds with zint. The API marks it `approximate`, and the render check masks it.
- **Some of KiCad's view is missing.** A few layers draw differently from KiCad's plot, each listed with its reason under `[render_gaps]` in `corpus/allowlist.toml`.
- **Reference images must be PNG or JPEG.** An image in another format, one that won't decode, or one over 16384 pixels a side or 128 MiB decoded draws as a labelled outline and is marked `approximate`.
- **Zone fills go stale after an edit.** Leadframe doesn't fill zones. A zone whose settings change, or whose area has a pad, track, via, shape or zone added, removed or moved on one of its layers, keeps the fill the file holds, and `get_item` reports it as `fill_stale`. The browser's status bar says how many zone fills are out of date; click the note to select those zones. Connections through a zone use that fill, so a pad moved out of a fill shows a missing connection until KiCad fills the zone again, as in KiCad with automatic refill off.
- **Connections excluded in KiCad still show.** KiCad leaves a missing connection that someone has excluded in its design rule checks out of the ratsnest and the count. The exclusions are kept in the project file, which Leadframe doesn't read for them yet, so it shows and counts them.
- **Board Setup leaves out the rule pages.** Constraints, the rule families such as Clearance, Custom Rules and Violation Severity wait for design rule checks, Zones and Teardrops for zone filling, and Length-tuning Patterns and Tuning Profiles for routing. Their settings are kept as the project had them and saved back unchanged, but `get_board_setup` refuses them. Component classes are kept and checked, but which footprints a rule matches is left to design rule checks, which will evaluate them, and a custom condition's expression isn't compiled until then.
- **Footprint libraries are read-only apart from the tables.** Leadframe reads `.pretty` libraries and edits the library tables, but doesn't write footprint files. That is the footprint editor's job, which comes later. The chooser's "Recently Used" and "Already placed" groups aren't in search, which ranks only the libraries, and `exchange_footprints` refuses a footprint scaled by its transform unless `reset_transform` is set, as Leadframe can't rescale one yet.
- **Nothing is drawn with the mouse yet.** The browser selects, moves, turns, flips, copies, pastes, places footprints and edits properties, but tracks, vias, shapes, text and zone outlines are added by command (`add_items`) or pasted. Dragging a track moves it, as KiCad's Move does; the router's drag comes with routing.
- **The browser's editing differs from KiCad's in a few places.** There are no editor units: values show in millimetres and degrees, and fields take a unit suffix such as `10mil`. A selection that holds a locked item is refused with a message, where KiCad asks whether to override the locks. The footprint dialog edits the 3D model list as data, with no 3D preview.
- **There is no release.** You build it from source.

After that, the work comes in projects, each covering one subject and each usable on its own:

- **Board editing.** Every kind of item can already be created, changed and deleted by command, and changed in the browser's panel and dialogs. Still to come: drawing tracks, shapes, text and zones with the mouse, then the footprint editor.
- **Zone filling,** and the polygon maths under it.
- **Design rule checks,** with custom rules.
- **Routing.** A port of KiCad's push-and-shove router.
- **Schematics.** The schematic editor and electrical rule checks, with the schematic synced to the board.
- **Fabrication outputs.**

Arrays, per-cell edits and chains follow board editing as a small project of their own.

## How it compares

- **[KiCad](https://www.kicad.org)** is the real thing, and Leadframe depends on it as the source it ports from and the oracle it tests against. Use KiCad for real work today. Leadframe aims to open the same files in a browser, with an open agent interface.
- **[ZiroEDA](https://github.com/ZiroEDA/ziro-designer)** is the closest relative: a GPL-3.0 TypeScript port of KiCad 10's C++, mirrored file by file, running in the browser at [designer.ziroeda.com](https://designer.ziroeda.com). It covers the schematic and PCB editors and is far ahead of Leadframe. Its interface is React around a rebuild of KiCad's wxWidgets layout, and its AI agent server is a separate private repository, which is the gap Leadframe targets.
- **[PCBJam](https://github.com/PCBJam/pcbjam)** compiles KiCad's own C++ and wxWidgets to WebAssembly with Emscripten, so it follows upstream closely. The interface stays KiCad's, drawn into a canvas, so it can't be restyled much. atopile keeps a [PCB-only fork](https://github.com/atopile/pcbjam).
- **[PCBCraft](https://github.com/tangency-labs/pcbcraft-gpl)** is a GPL-3.0 Rust EDA application, built MCP-first, with one window and tabbed workspaces. Its own README calls it an early foundation and not yet a KiCad replacement. The interface and engine compile to WebAssembly, though browser file open and save aren't implemented yet. It exports KiCad boards and reads KiCad's installed libraries.

## Install

Leadframe has no release yet, so you build it from source. You need Git, Rust through `rustup`, Node and pnpm. `rustup` installs the toolchain and the `wasm32-unknown-unknown` target that `rust-toolchain.toml` pins. The steps in this README were checked on Fedora Linux with Node 26 and pnpm 12.

```sh
git clone https://github.com/edcs/leadframe.git
cd leadframe
git submodule update --init
pnpm install
pnpm -C web build
cargo install --locked --path crates/lf-server
```

`pnpm -C web build` builds the WebAssembly bindings and then the web app into `web/dist`. The first time, it installs `wasm-bindgen-cli`, at the version `Cargo.lock` pins, under `target/tools`, so nothing goes in globally. It then shrinks the WebAssembly file with `wasm-opt -Oz` from the `binaryen` npm package, so nothing is installed globally for that either. The step is part of the build and has no switch to turn it off. `cargo install` puts the `leadframe` binary in `~/.cargo/bin`.

The binary serves the web app from `web/dist` in this checkout. If you move or delete the checkout, pass `--web-dir` with the path to a built `web/dist`. The submodule holds KiCad's source and demo boards, which the quick start uses. It is large, so the first update takes a while.

### Footprint libraries without KiCad

If KiCad is installed, Leadframe reads its libraries and its global table, and changes the table only when an agent asks it to (`set_library_table` with `global: true`). It finds the install from `KICAD11_FOOTPRINT_DIR` and `KICAD11_TEMPLATE_DIR`, then from the `kicad-cli` on your `PATH`, then where KiCad's installer puts it: `KiCad.app` in `/Applications/KiCad`, `/Applications` or `~/Applications` on a Mac, and `%ProgramFiles%\KiCad\11.0` on Windows. On Linux an install whose `kicad-cli` isn't on the `PATH` needs the two variables set.

On a machine without KiCad, `leadframe libraries fetch` downloads KiCad's footprint library at the commit that goes with the KiCad version Leadframe is checked against, and checks it against a pinned SHA-256. It unpacks the `.pretty` folders into `footprints/<commit>` in Leadframe's data directory, and writes a global `fp-lib-table` beside it with one `KiCad` row per folder, each named through `${KICAD11_FOOTPRINT_DIR}`. The data directory is `$LEADFRAME_DATA_DIR`, else `$XDG_DATA_HOME/leadframe` or `~/.local/share/leadframe` on Linux, and `~/Library/Application Support/leadframe` on a Mac. Once a library is fetched and no KiCad install is found, Leadframe reads its global table from the data directory instead of KiCad's settings, with `KICAD11_FOOTPRINT_DIR` pointing at the fetched folder. The fetch never writes KiCad's table; if one is there, the command says it isn't being read. The command prints the folder it filled. A second run does nothing, and leaves the table as it is. `--force` downloads again and replaces the copy, and keeps the rows of the table that don't point into it, such as ones you added. After upgrading Leadframe, run `leadframe libraries fetch` again: a new Leadframe may pin a new commit, and the fetch downloads it and points the table's fetched rows at it, keeping yours. Until you do, Leadframe keeps loading the copy you fetched before, and the server's log and `list_libraries` carry a notice naming both commits. A fetch that fails leaves nothing behind. A running server reads the libraries' setup when it starts, so restart it after a fetch.

## Quick start

Copy one of KiCad's demo projects out of the submodule, so your edits don't touch it, and serve the copy:

```sh
mkdir -p target/demo
cp vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb target/demo/
cp vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pro target/demo/
leadframe serve target/demo
```

Open http://127.0.0.1:4310. The server listens there until you press Ctrl-C, and unsaved edits are lost when it stops. If the folder holds one board, the app opens it. If it holds several, you pick one, or add `?board=name.kicad_pcb` to the address. `--bind` picks another address. To serve it through a local HTTPS proxy such as [Nearhost](https://nearhost.dev), name the proxy's host with `--allow-host`, for example `leadframe serve target/demo --allow-host leadframe.test`. Repeat it for each name the proxy uses, such as the network name Nearhost gives in network mode. The server logs the host of each request it refuses. The server only opens boards inside the folder you give it. Saving writes the board's `.kicad_pro` when KiCad's save would, which brings a project from an older KiCad to the current format, and gives a board without one a new one. If the web app hasn't been built, the address shows a page that says how to build it.

In the app:

- Click any item on the board to select it, or a footprint in the list. A click picks the item KiCad would: a pad rather than the footprint around it, a via rather than the track under it, the exact hit rather than a near one, and the active layer's item. Where KiCad would still ask, a list of the items there opens: the arrow keys move in it, Enter or the entry's number chooses, and Escape closes it. Escape on the board clears the selection.
- <a id="properties-panel"></a>Properties lists the selected items' properties as KiCad's panel groups them, such as a pad's number, net, shape, size and drill, or a track's net, width and segment length, and edits them. Type a value and press Enter, or leave the field, to send it; pick a layer or a choice from its list; tick a box. Each change is one `set_properties` for every selected item, and one undo step. With several items selected, only the properties they all have show, and a value they don't share reads `-- mixed values --`. Values are in millimetres and degrees, as `get_item` gives them: Leadframe has no editor units, but a field takes KiCad's unit suffixes and arithmetic, as the [dialogs](#dialogs) do. A value the server refuses stays in the field with the server's message until Esc puts the board's value back, and so does a value typed while another client changed the board. A net the board doesn't have asks before it is added. Read-only properties, such as a footprint's library link, show but can't be typed into. A click on a footprint in a group selects the group, as in KiCad.
- <a id="edit-actions"></a>KiCad's default keys edit the selection. Each action is one undo step, apart from Duplicate, whose drop is a second one.

  | Key | Action |
  | --- | --- |
  | `R`, Shift+`R` | Rotate by 90 degrees, counterclockwise or clockwise |
  | `F` | Change side (flip) |
  | `M` | [Move](#moving-items) |
  | Shift+`M` | [Move Exactly](#dialogs) |
  | Shift+`P` | [Position Relative To](#dialogs) |
  | `E` | [Properties](#footprint-properties) |
  | `A` | [Add Footprint](#add-footprint) |
  | `Delete` or `Backspace` | Delete. On a pad, the first press selects its footprint, as in KiCad |
  | Ctrl+`D`, Ctrl+Shift+`D` | Duplicate: the copies follow the pointer, and Esc takes them back |
  | Ctrl+`C`, Ctrl+`X`, Ctrl+`V` | [Copy, cut and paste](#copy-and-paste) |
  | Ctrl+Shift+`V` | Paste Special |
  | `L` | Lock, or unlock if any selected item is locked |
  | Alt+`S` | Swap positions |
  | Ctrl+`A`, Ctrl+Shift+`A` | Select all, or nothing |
  | Home (Cmd+`0` on a Mac) | Zoom to fit |

  Ctrl is Cmd on a Mac. In a text field the keys type. A pad of a footprint turns, flips and mirrors with its footprint. A field or drawing selected on its own doesn't move, turn, flip, mirror or distribute, and neither does a pad under distribute; the refusal says why. Locks are KiCad's with Override locks off: rotate, flip, mirror, delete, cut, duplicate, swap and distribute do nothing to a selection that holds a locked item, and say why. Align lines the others up with a locked item, and lock, group and ungroup work on locked items.
- <a id="copy-and-paste"></a>Ctrl+`C` puts KiCad's clipboard text on the system clipboard, with its origin at the anchor nearest the pointer, so what you copy here pastes in KiCad on the same computer, and the other way round. Ctrl+`X` copies and then deletes. Ctrl+`V` draws the clipboard's items at the pointer: `R`, Shift+`R` and `F` turn and flip them, a click puts them on the board with their references as they were, and Esc drops them. Ctrl+Shift+`V` asks first, as KiCad's Paste Special does, whether to make the references unique, keep them or clear them, and whether to clear the nets. A footprint's pad, field or drawing can't be copied on its own. A browser gives a page the system clipboard over `https` and on `localhost`; elsewhere, or if you refuse it, Leadframe says so and copy and paste stay inside the tab.
- <a id="add-footprint"></a>`A`, or Place > Add Footprint…, opens KiCad's footprint chooser: the libraries as a tree, a search with KiCad's scoring that opens the libraries it finds matches in, a preview, and the footprint's description, keywords and pad count. A library that doesn't load is listed with why. Up and Down move in the tree, Enter chooses a footprint or opens a library, and Esc clears the search, then closes. A footprint chosen with Enter, OK or a double click follows the pointer: `R`, Shift+`R` and `F` turn and flip it, and a click places it. The next click on the board opens the chooser again. Esc (or Ctrl+Z) drops the footprint under the pointer, and Esc with none there ends placing. Each placement is one undo step. The libraries are those [KiCad's tables list](#footprint-libraries-without-kicad).
- <a id="dialogs"></a>Shift+`M` opens KiCad's Move Exactly: an X and Y offset, or a distance and angle, and a turn about the item's anchor or the selection's centre, the local origin or the drill/place origin. Shift+`P` opens Position Relative To, which puts the selection at an offset from the grid origin, the local origin, or an item or point you click on the board; Esc gives up the click. The fields are in millimetres and degrees, with Y as the status bar's frame has it, and take what KiCad's fields take: a unit such as `0.1in`, `10 mils` or `100um`, a comma for the decimal point, and arithmetic such as `2*0.635`. A value they can't read stays as typed and OK says so. The dialogs keep their values until you reload the page. Enter is OK and Esc is Cancel. If the server refuses, the dialog stays open and says why. A selection that holds a locked item opens neither.
- <a id="footprint-properties"></a>`E`, or a double click, opens KiCad's Footprint Properties on the selected footprint: its fields, with their text, visibility, size, thickness and layer; its position, orientation, side, height and lock; its fabrication attributes; its clearance overrides and pad connection to zones; and its 3D model list, edited as data with no preview. OK is one undo step, and is refused if the board changed while the dialog was open. A locked footprint can be edited, as in KiCad. A field's name is set when you add it and can't be changed. Delete Field removes a user field, as KiCad's dialog does. Solder mask expansion, bridged mask apertures and jumper groups aren't offered yet. Shapes have no properties dialog yet.
- <a id="pad-properties"></a>`E`, or a double click, on a pad opens KiCad's Pad Properties: its type, number, net, position and orientation; its shape and size, with rounded and chamfered corners, offset and trapezoid delta; its hole; the layers it is on; the Normal, Front/Inner/Back and Custom padstack modes; and its clearance overrides and zone connection, with a preview. The pad shows as it lies on the board, where KiCad mirrors a back-side footprint's pad to the front. Teardrops, backdrills, post-machining and a custom pad's drawn primitives aren't offered.
- <a id="text-properties"></a>`E`, or a double click, on a text, a footprint's field, a text box or a dimension opens KiCad's dialog for it. A footprint's text has its offset in the footprint, as in KiCad. In a box of several lines Enter and Shift+Enter add a line, and Ctrl+Enter is OK. OK is one undo step. You type a font by its name. A dimension's text position can't be typed, the dimension dialog has no preview, and a driving dimension is refused. A text box isn't widened to fit its text.
- <a id="track-properties"></a>`E` on any number of tracks and vias, or a double click on one, opens KiCad's Track & Via Properties: their positions, widths, layers, solder mask, via sizes, types, padstacks, protection, backdrills and post-machining, and their net. A value the items don't share shows as mixed and is left alone. Choosing another net asks first if the copper, as it lies before OK, would short other nets or take pads with it; a short that a new width, size or position makes isn't asked about. OK is one undo step.
- <a id="zone-properties"></a>`E`, or a double click, on a zone opens KiCad's copper zone, non-copper zone or rule area dialog, for its settings. Outlines aren't drawn or edited there, and zones aren't refilled, so a fill the change affects is left out of date.
- <a id="board-setup-dialog"></a>File > Board Setup… opens KiCad's Board Setup, with its page tree. The Board Stackup pages, the Text & Graphics pages (Defaults, Formatting and Text Variables), and Solder Mask/Paste, Pre-defined Sizes, Microvia Stacks, Net Classes and Component Classes under Design Rules, and Embedded Files work here; the other pages are greyed and say what they wait for. In the grids Enter moves down, Tab moves right and Delete clears a cell. Net Classes lists the nets the selected row's pattern matches, and also edits the nets' own colours and the classes assigned to nets by name. OK sends only what you changed, as one undo step. A check that fails keeps the dialog open on that page, with KiCad's message. Changing the copper layer count rebuilds the stackup at once, as KiCad does, so the new layers' materials and thicknesses can be set before OK. Before layers that hold items are removed, the dialog asks. Embedded Files takes files of up to about 48 MiB in one OK.
- <a id="board-tools"></a>Edit > Edit Track & Via Properties… and Edit Text & Graphics Properties…, Edit > Change Footprints…, and Tools > Update Footprints from Library…, Cleanup Tracks & Vias… and Remove Unused Pads… open KiCad's dialogs for those tools; Footprint Properties and the right-click menu update or change the selected footprints. The update and change dialogs stay open and list what happened to each footprint. Updating asks first when pads will move, appear or go, as KiCad's does. Cleanup lists what it would change at Build Changes and applies it at Update PCB, and ticking a box empties the list; it has no item filters, and where a zone's fill is missing or stale it refuses until you tick the box that uses the stored fills, as zones can't be refilled here.
- A right click on a net in the Nets list renames or deletes it, as KiCad's net inspector does; deleting a net that pads use asks first. Renaming edits the part of the name after the last `/` and refuses a name already in use.
- Preferences > Manage Footprint Libraries… edits the global and project footprint library tables: add, remove, move and enable rows, and set their nickname, path, format and description. OK writes the rows that changed one at a time, and if one is refused it says which were written.
- A right click opens a menu of what applies to the selection, taking the item under the pointer when nothing is selected. It has the actions above, and mirroring, grouping, aligning and distributing. The File, Edit, View, Place, Tools and Preferences menus sit in the toolbar.
- `U` selects the connection, as KiCad's Select Connection does. Each press widens the selection along the copper: to the next junctions, vias and pads first, then up to the pads, then over everything connected. Zones are never selected. With nothing connected selected, it starts from the copper under the pointer. Properties says how many items are selected and the length of their tracks; Escape clears them all.
- Ctrl or Cmd with `Z` undoes, and adding Shift redoes. Ctrl or Cmd with `S` saves, even from a text field.
- The item browser lists footprints and nets, and searches references, values, net names and text. Choosing a net, or pressing `` ` `` over copper or with an item selected, highlights the net, as in KiCad; Escape with nothing selected, or `~`, clears it.
- The status bar shows the cursor position in the frame you choose next to it: from the page, the drill/place origin, the grid origin, or a local origin, with Y down or up. Space sets the local origin at the pointer, as in KiCad, and the picker offers it from then on. Properties shows positions in the same frame.
- Ctrl+Shift+M (Cmd+Shift+M on a Mac) starts the measure tool, KiCad's key. Click the start, then the end; both snap to pad centres and other item anchors within 25 pixels. It shows `dx`, `dy`, the distance and the angle in the chosen frame, the numbers the `measure` command gives. A drag measures too. Hold Shift to snap the end to a multiple of 45 degrees from the start, which also turns off the snap to anchors, and press Space to set the local origin at the pointer. Escape drops a measurement in progress, and otherwise leaves the tool.
- The View panel's Local ratsnest button starts KiCad's tool of that name, which has no key. A click on a pad switches its ratsnest lines, and a click on a footprint switches all of its pads. With the ratsnest on, the lines hide; with it off, they show. Starting the measure tool ends this one and leaves the lines as they are. A click on empty board, Esc or the button puts them all back, and so does a change of ratsnest mode.
- Shift-click adds to the selection, Ctrl-click (Cmd on a Mac) toggles an item and Ctrl+Shift-click removes it, as in KiCad. A drag from empty board, or from a zone's fill, draws a box: left to right it takes what it encloses, right to left what it crosses. With a modifier held, a drag draws a box from anywhere and does the same to what the box takes. Esc drops the box. As with KiCad's selection filter as it starts, locked items are left out: a click or a box passes over them, though a click still takes a pad of a locked footprint. With several items selected, Properties counts them and gives their track length.
- <a id="moving-items"></a>A drag on an item moves it, and a drag on a selected item moves the whole selection; a pad of a footprint moves its footprint, and a group moves whole. A footprint's field or drawing doesn't move on its own. A track or via moves as KiCad's Move does, without the router. `M` moves the selection without a button held: it follows the pointer and a click puts it down. With nothing selected, `M` takes what is under the pointer, as KiCad's does, asking which where a click would, and leaves nothing selected afterwards. Either way the items are picked up by their anchor nearest the pointer, such as a footprint's origin, a pad's centre or a track's end. While they move, `R` turns them by 90 degrees about that anchor, Shift+`R` the other way, and `F` flips them left to right: a single item about that anchor, several about the middle of the box around them, as KiCad does. Esc, or Ctrl or Cmd with `Z`, puts them back. The whole move, turns and flips included, is one undo step. A selection that holds a locked item doesn't move.
- The wheel zooms at the cursor. The middle button, or Space with a drag, pans. Space sets the local origin at the pointer when you press it; if you then drag with it held, the drag pans and the origin goes back to what it was.

If another program changes the file while you have unsaved edits, a banner offers to reload the file, or to keep your edits and save over it.

### From a coding agent

The server speaks MCP at `/mcp`, so a coding agent can drive the board you have open. For Claude Code:

```sh
claude mcp add --transport http leadframe http://127.0.0.1:4310/mcp
```

A client that only speaks stdio can run `leadframe mcp` instead. It relays to the server at `http://127.0.0.1:4310/mcp`, and `--url` points it elsewhere. If the server restarts, the relay starts a new MCP session on the next request, so the client keeps working.

```sh
claude mcp add leadframe -- leadframe mcp
```

The agent's changes reach the browser as change sets, labelled with the agent's client name. [`interface/v0.md`](interface/v0.md) describes each tool, its errors and the conventions for units, frames, IDs and revisions. The tools' schemas are the files in [`schemas/v0/`](schemas/v0/).

#### Example: LEDs behind an enclosure graphic

Say a 4×4 matrix of LEDs lights a graphic on the enclosure, and you give the agent the graphic as an SVG with the board's corner marked. The agent reads the 16 LED centres off the SVG in millimetres from that corner, with Y up. The board's drill/place origin sits on the same corner, so the agent works in the `aux` frame with `y_up`. These are the tool calls, with their arguments:

```jsonc
// Which footprints sit over the graphic, and where.
find_items   {"kinds": ["footprint"], "frame": {"origin": "aux", "y_up": true},
              "area": {"x_min": -2.5, "y_min": -2.5, "x_max": 17.5, "y_max": 17.5}}

// How far D6 is from its target: anchors.dx and anchors.dy, in millimetres.
measure      {"from": [5, 5], "to": "D6", "frame": {"origin": "aux", "y_up": true}}

// A picture of the LEDs with each target drawn as a labelled cross.
render_png   {"frame": {"origin": "aux", "y_up": true}, "px": 800,
              "focus": ["D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8",
                        "D9", "D10", "D11", "D12", "D13", "D14", "D15", "D16"],
              "overlay": [{"type": "point", "at": [0, 0], "label": "D1 target", "color": "cyan"},
                          {"type": "point", "at": [5, 0], "label": "D2 target", "color": "cyan"}]}
```

The agent sends a `measure` and an overlay point for each LED; the example shows the first few. When an LED sits off its target, the agent reports the offset and you see it in the picture. Either of you can then move the part, the agent with `move_footprint` in the same frame. The test `led_matrix_check` in `crates/lf-server/tests/acceptance.rs` runs this flow over MCP on `crates/lf-server/tests/fixtures/led_grid/led_grid.kicad_pcb` and checks each position against the board file to within 1 nm.

### Over the WebSocket

Other clients talk to `ws://127.0.0.1:4310/ws` in JSON text frames. Subscribe to a board, then send a command in an envelope:

```json
{"type": "subscribe", "board": "pic_programmer.kicad_pcb"}
{"type": "command", "id": 1, "envelope": {"board": "pic_programmer.kicad_pcb", "command": "move_footprint", "id": "U3", "x": 120, "y": 80}}
```

You get a `snapshot` of the board, a `change_set` that every subscriber receives, and a `result` for command 1. Send `{"type": "command", "id": 2, "envelope": {"board": "pic_programmer.kicad_pcb", "command": "save"}}` to write the file.

## Development

You need what [Install](#install) needs. KiCad's nightly build is optional, for the conformance checks.

### Check out and build

```sh
git clone https://github.com/edcs/leadframe.git
cd leadframe
git submodule update --init
cargo build
pnpm install
```

`vendor/kicad` is KiCad's source at the commit Leadframe ports from.

### Test

These match the CI jobs:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -j 8
cargo build --target wasm32-unknown-unknown -p lf-sexpr -p lf-geom -p lf-font -p lf-board -p lf-props -p lf-inspect -p lf-pcb-io -p lf-project -p lf-commit -p lf-api -p lf-render -p lf-wasm -p lf-library
```

The render tests need a graphics adapter, and a software one such as Mesa's lavapipe will do. Without one they skip, unless `LEADFRAME_REQUIRE_RENDER=1` is set, as it is in CI. That variable also switches on `every_item_type_draws`, which builds every corpus board and takes minutes, so a plain local `cargo test` skips it. Run it with `LEADFRAME_REQUIRE_RENDER=1 cargo test -j 8 -p lf-render --test render every_item_type_draws`.

The JSON Schemas in `schemas/v0/` come from the Rust command types, and the TypeScript types in `web/src/lib/api.ts` come from the schemas. After you change a command or a result, regenerate both and commit them. CI fails if either differs from what these write:

```sh
cargo xtask schema
cargo xtask ts-types
```

The renderer draws text with KiCad's stroke font. Its glyph table, `crates/lf-board/src/font/newstroke.bin`, is generated from `vendor/kicad/common/newstroke_font.cpp` and committed, so a build doesn't need `vendor/`. CI checks that it matches KiCad's source. Regenerate it when the KiCad pin moves:

```sh
cargo xtask gen-font
```

### Web app

The browser bindings in `crates/lf-wasm` build into `web/src/lib/wasm/`, which is generated and not committed. `pnpm -C web build` rebuilds them when any Rust source is newer. The web tests read the demo board from `vendor/kicad`:

```sh
pnpm -C web build:wasm
pnpm -C web check
pnpm -C web test --maxWorkers=4
```

`pnpm -C web check` type-checks the app and the browser tests. `pnpm -C web dev` runs the app on Vite's dev server and proxies `/ws` and `/boards.json` to a `leadframe serve` on the default address, so start one first.

`Viewer` is the browser's copy of the open board. Give it the server's snapshot with `load_snapshot(text, revision, text_variables_json, net_settings_json, nets_json)`, feed it each `change_set` frame's JSON to `apply_change_set`, and call `render()` for a frame. `Viewer.headless(width, height)` has no canvas, so it runs in Node, where `render()` does nothing.

`Viewer` also answers the server's inspection questions from the board it holds, in the server's JSON shapes and with the same query core, so the browser and the server agree. Coordinates go in and out in millimetres in a frame (`{"origin": "page" | "aux" | "grid" | [x, y], "y_up": false}`, or `""` for the page frame):

- `hits(px_x, px_y)` lists the items under a pixel, those on the active layer first; `selection_candidates(px_x, px_y)` gives `{items, more}`, what a click there selects once KiCad's selection tool has narrowed the hits (groups promoted, then `GuessSelectionCandidates`), with one item to select or several to offer, and the items the narrowing set aside (a group's entry names in `from` the item under the click it was promoted from, so a drag on a grouped footprint moves that footprint); `items_in_box(x1, y1, x2, y2, crossing)` gives the IDs a box selection takes, between two corners in page mm; `cursor(px_x, px_y, frame)` gives the board point there; `snap(px_x, px_y, radius_px)` gives the nearest anchor within the radius, as KiCad's snapping finds it (pad centres and outline points, via centres, track ends, a drawn shape's ends, corners, centres and quadrants, footprint origins), or `undefined`.
- `describe(id, frame)` gives what `get_item` carries (kind, owner, net, net classes, properties, geometry, `approximate`), `find(query, frame)` is `find_items`, `nets(filter)` is `list_nets`, `unconnected(net)` gives `list_unconnected`'s entries for the board or a net, all of them in page millimetres, and `measure(from, to, frame)` is `measure`, each end a point `[x, y]` or an item's UUID or footprint reference as JSON. `unconnected_changes()` gives the board's count of missing connections and the counts of the nets whose connections changed since it was last asked, for the status bar and the net list after each change set.
- `expand_connection(ids)` is KiCad's Select Connection (`U`) on the selected items, giving `{items, length_mm}` with each press reaching further; `select_connection(px_x, px_y)` does the same for the copper item under a pixel when nothing connected is selected; and `connection_summary(ids)` gives `{items, length_mm}` for the IDs the board still has, what a connection keeps after a change set.
- `set_selection(ids)`, `set_highlight({ids} | {net} | null)`, `set_view_options({high_contrast, active_layer, zone_display, from_back, ratsnest, ratsnest_curved})` (a patch: a field left out keeps its value, and `"active_layer": null` goes back to F.Cu) and `apply_preset("all" | "front" | "back" | "copper" | "inner_copper")` set what `render()` draws, `toggle_local_ratsnest(id | null)` switches a pad's or a footprint's ratsnest lines, or puts them all back, `set_hidden_nets(names)` hides the ratsnest lines of the nets named in a JSON array (their missing connections still count), and `show_box(x1, y1, x2, y2)` fits the view to a box in page millimetres, as the net list does to show a missing connection; `view_options()` gives the view options as they stand, with the active layer by its name in `layers()`, which a preset can change. The layer list's "Pad numbers" and "Pad net names" switch the pads' numbers and net names apart. Pixel conversions follow `from_back`, which mirrors the view. `ratsnest_ms()` gives how long the last frame spent on ratsnest lines, for measuring.

The browser view draws with WebGL2. WebGPU is opt-in with `?gpu=webgpu`, and a GPU error or a lost device is logged to the browser console.

### Browser tests

The Playwright tests in `web/e2e/` start their own `leadframe serve`, from `target/debug/leadframe`, on a free port over a scratch copy of a demo project in `target/tmp/e2e/`. Two pages and an MCP client edit the same board, and the tests check that each sees the others' changes and that undo reverts them. Build the server and the app first:

```sh
cargo build -p lf-server
pnpm -C web build
pnpm -C web exec playwright install chromium
pnpm -C web exec playwright test --workers=2
```

A failed run keeps its trace in `target/tmp/playwright-results/` and an HTML report in `target/tmp/playwright-report/`. Set `LEADFRAME_CHROMIUM` to use another Chromium binary. Chromium refuses to start its sandbox when run as root, as in a container. Set `LEADFRAME_CHROMIUM_NO_SANDBOX=1` there to pass `--no-sandbox`; CI does this already. The scripts below read the same variable.

The scripts in `web/scripts/browser/` drive a real Chromium, or an MCP client, against a running `leadframe serve` on a scratch copy of a demo project. Set `LEADFRAME_CHROMIUM` to a Chromium binary, or install one with `pnpm -C web exec playwright-core install chromium`. `LEADFRAME_URL` points them at a server that isn't on the default address.

```sh
pnpm -C web browser:hero --select U3   # regenerate the README screenshot in .github/assets/hero.png
pnpm -C web browser:drag     # drag in one browser, check a second one sees it; keys and save
pnpm -C web browser:perf --board big.kicad_pcb   # load time, heap, frame times, pick, drag, property and paste timings
pnpm -C web browser:server-perf --board big.kicad_pcb   # copy, paste and move timed on the server, no browser
pnpm -C web browser:paste-trace --board big.kicad_pcb   # where one paste's time goes in the page
pnpm -C web browser:webgpu --board demo.kicad_pcb --large big.kicad_pcb --headed   # WebGPU against WebGL2
```

`browser:drag` expects a board nobody has edited since the server opened it. `browser:perf` exits non-zero when the median pick takes 2 ms or more, or a property change or paste misses its limit; it changes the board, so give it a scratch copy too, and a fresh server for each of `--property-only` and `--paste-only`. `browser:server-perf` and `browser:paste-trace` change the board too. The pastes copy the same fixed set of 1,000 items, which `paste-set.mjs` picks.

`browser:webgpu` checks that `?gpu=webgpu` gets a hardware adapter, draws the same picture as WebGL2, and drags and undoes. With `--large` it also times pan and zoom on both renderers. It exits non-zero on any failure. It needs a machine whose Chrome has WebGPU, so CI can't run it. On a Mac, set `LEADFRAME_CHROMIUM="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"` and pass `--headed`, which gives Chrome the real GPU. It moves a footprint and undoes the move, which leaves the board unsaved.

### Conformance

Conformance tests compare Leadframe's output with `kicad-cli pcb upgrade --force` from KiCad's nightly build. On Fedora, install it with:

```sh
sudo dnf copr enable @kicad/kicad
sudo dnf install kicad-nightly liberation-mono-fonts lato-fonts gnu-free-mono-fonts google-noto-sans-vf-fonts google-noto-sans-mono-vf-fonts
```

KiCad lays outline-font text out again when it loads a board, so its output depends on the fonts installed. The corpus names Liberation Mono, Lato and FreeMono, which those packages install, and Ubuntu Sans and Calibri, which fontconfig then replaces with Noto Sans. CI installs the same packages. With fewer or other fonts installed, fontconfig picks another face, and the boards with outline-font text stop matching their `corpus/allowlist.toml` entries. Run `fc-match FreeMono` and `fc-match Lato` to check: they should print FreeMono and Lato.

`corpus/text/outline-fonts.kicad_pcb` is Leadframe's own board of outline-font text: each of those faces, bold, italic and a faked bold, overbars, superscript and subscript, tabs, several lines, all nine alignments, turned and mirrored text, a footprint field, a text box, a long text and an empty one. The `outline_text` test lays out every outline-font text of that board and of the corpus boards that have some, and compares the shape with KiCad's resave to within 50 µm. The resave test lays the old-format boards' text out again too, and counts a glyph cache as equal to KiCad's when it fills the same shape to within 50 µm, since KiCad joins a glyph's holes to its outline before writing it and Leadframe writes them as holes. It runs only with `LEADFRAME_REQUIRE_FONTS=1`, as the Oracle workflow sets it, since the result depends on the fonts installed.

Set `LEADFRAME_KICAD_CLI` to the `kicad-cli` path, or leave `kicad-cli-nightly` or `kicad-cli` on your `PATH`. Then:

```sh
cargo xtask oracle-check   # check the installed kicad-nightly is the one the baselines were made with
cargo xtask corpus   # rescan vendor/kicad and corpus/text into corpus/manifest.toml and corpus/projects.toml, and build kicad-yaml's examples
cargo xtask oracle   # run kicad-cli over the current-format boards, cached in target/oracle/
cargo xtask project-oracle   # have KiCad resave each project of corpus/projects.toml, cached in target/oracle/projects/
cargo xtask census   # list the raw nodes each board still keeps, by tier
cargo xtask pending  # list the boards on each pending list of corpus/allowlist.toml
LEADFRAME_REQUIRE_ORACLE=1 cargo test -j 8 -p lf-conformance
```

The nightly moves every day. `corpus/oracle.toml` records the package the baselines in `corpus/allowlist.toml` were made with, and `cargo xtask oracle-check` fails with the steps to re-baseline when the installed one differs. Once the baselines are updated, `cargo xtask oracle-check --record` writes the new package. CI keeps its own copy of the recorded build in an Actions cache, downloaded from COPR while COPR still has it (about a week), and the `KiCad cache` workflow reads that cache daily so GitHub doesn't evict it. Without a copy it installs the newest, and the check fails until someone re-baselines.

The oracle output is cached by input hash, with the `kicad-cli version` and the package that made it. `cargo xtask oracle` clears the cache when that package isn't the installed one, so output from an older build can't stand in for the new one's. Without the output, the oracle checks skip the boards they have none for and print a count. `LEADFRAME_REQUIRE_ORACLE=1` turns a skip into a failure, as in CI. Three checks use the output:

- Reading each oracle output into a board and writing it back must give the same bytes.
- Converting each current-format corpus board must give KiCad's output. The boards that don't yet are listed under `[conversion_pending]` in `corpus/allowlist.toml`, with the head of the first difference, a count and digest of the lines that differ, and a class: `raw` (the difference sits inside a family the model still keeps as raw nodes), `random-uuid` (KiCad invents a UUID for an item that has none, so no writer can match it; the board must match once those UUIDs are left out of KiCad's side) or `other`. The test fails when a listed board starts to match, when an unlisted board differs, and when a listed board differs in any other way than its entry says. A failure prints the entry to add or change. The per-board report goes to `target/conformance/conversion.txt`.
- Boards older than the current format are written, and KiCad's re-save of that output must equal what Leadframe writes once it has spread the board's nets as KiCad does on load. Differences are listed under `[resave_pending]` in the same way. KiCad is not always a fixed point of its own output: it writes `F.Adhes` without a user name, then adds `F.Adhesive` when it reads that back, so the boards with that layer are listed.

The project oracle does the same for project files. `corpus/projects.toml` lists each `.kicad_pro` beside a board of the manifest, and each one beside a board under `corpus/edits/`. `cargo xtask project-oracle` (`--only <stem>` for one) has a headless `kicad-cli api-server` open each board with its project, from a copy in `target/tmp/project-oracle/`, and save a copy of both into an empty folder, which always writes the project. The resave is the file KiCad writes whenever it writes a project: the whole tree at its current schema versions, after its migrations. It is cached in `target/oracle/projects/`, keyed by the SHA-256 of the project's file name, its bytes and its board's (KiCad writes the file's name into the project, and a board from before KiCad 6 holds net classes that move into the project as it loads), and cleared when the installed package isn't the one that made it. The set also lists each board of the manifest with no `.kicad_pro` beside it: the oracle opens it alone and saves it in place, which writes a project beside it, as every KiCad save of such a board does, and caches that project too. A test checks that `corpus/projects.toml` is the set `cargo xtask corpus` would build now.

The lossy-save check runs over the corpus too. The boards it refuses must be the ones under `[lossy_refused]`, no more and no fewer.

Reference edits in `corpus/edits/` are boards KiCad saved before and after an edit it made through its API. The `edit_pairs` test runs each edit as Leadframe commands on the `before` board and compares the save with `after` byte for byte. It needs no KiCad. `cargo xtask kicad-refs` makes the pairs again with the installed nightly: `--only <name>` makes one, and `--check` compares without writing. Most pairs come from the headless API server. Edits made by the board editor's own actions, menus and dialogs, such as Rotate, Move Exactly or Cleanup Tracks & Vias, come from `pcbnew-nightly` running under Xvfb, driven by key presses and clicks on widgets found through an accessibility bus of its own, so those pairs need Xvfb and at-spi2-core too. `corpus/edits/README.md` says how to add a pair.

The `setup_in_kicad` test checks that KiCad's Board Setup dialog shows what Leadframe set, one check per page in `corpus/setup-checks/`. Leadframe sets the page on a copy of a small board and saves; `cargo xtask kicad-refs --only setup-checks` (`--only setup-checks/<page>` for one) opens that save in `pcbnew-nightly` under Xvfb, goes to the page and writes what its controls show to `shown.txt`. The test compares each control with the value set, as numbers in the panel's units or as text. Where a page draws its values in a grid that isn't on the accessibility bus, KiCad also presses OK and saves, and the test compares KiCad's files with Leadframe's byte for byte: the page has read Leadframe's values and stored them back unchanged. The grids of Text Variables, Pre-defined Sizes, Microvia Stacks, Net Classes, Defaults and Embedded Files are checked this way. Those checks also read the page before OK, to show the steps reached it: a text variable through its cell editor, the first microvia preset through KiCad's edit dialog, Defaults' dimension fields, the grids' labels on Pre-defined Sizes and Net Classes, and the "Embed fonts" box of Embedded Files. The other pages are read. The test needs no KiCad, and skips a check KiCad hasn't read yet unless `LEADFRAME_REQUIRE_ORACLE` is set. `corpus/edits/README.md` says how the checks are made.

`cargo test -p lf-conformance --test random_edits` runs seeded random edits on three boards: adds, property changes, deletes, every edit action, paste, the board-wide tools, batches, undo and redo. Commands that the board refuses, such as an edit to a locked item, count as normal outcomes. After every step the connectivity engine and the query indices must equal ones built from scratch. Each board is then saved, and `kicad-cli pcb upgrade` must resave it without a warning and to the same bytes, or to the bytes Leadframe gives when it reads and writes its own save, where KiCad's load rewrites something its own edit left, such as a negative text angle. A board takes 300 commands, or the number in `RANDOM_EDITS`. The commands each board was sent are written to `target/tmp/random-edits/<board>/commands.jsonl`.

The library round trip places every footprint of KiCad's library, one board per library, each footprint on a 25 mm grid of an empty two-layer board, and saves. `kicad-cli pcb upgrade` must resave each board without a warning and to the same bytes. The test lists the footprints KiCad's own load rewrites, each with its reason; for those, KiCad's resave must equal Leadframe's read and write of its save. It runs a kicad-cli per library, so it is ignored by default:

```sh
cargo test --release -j 8 -p lf-conformance --test library_roundtrip -- --ignored --test-threads=8
```

It reads the folder of `.pretty` folders `LEADFRAME_FOOTPRINT_DIR` names, such as `footprints/<commit>` from `leadframe libraries fetch`, or else the installed nightly's library, and skips with a message when there is neither. `LIBRARY_ROUNDTRIP_ONLY=Resistor_SMD,Package_SO` checks those libraries only. The reference edits that search, place or exchange footprints read the same library. The search pairs compare `search_footprints` with the footprints KiCad's chooser lists for the same queries, with the first ten in the same order. The place pairs pick a footprint in the chooser under `pcbnew-nightly`, and the exchange pairs run its Update Footprints from Library and Change Footprints dialogs. Leadframe's save must equal KiCad's byte for byte. KiCad's table dialog can't be driven through the accessibility bus, so `set_library_table` has no such pair. The `Oracle` workflow's `libraries` job fetches the pinned library, cached by its commit, and runs both against it.

The new board acceptance test has an agent build a board from nothing over MCP: `new_board` with two copper layers, a 1.6 mm FR4 stackup with an ENIG finish, a `Power` net class with 0.5 mm tracks for the nets matching `+*`, twelve footprints searched for and placed from the library, references and nets, and tracks of each class's width with vias. After the save, `kicad-cli pcb drc` must read the board and find no unconnected items and no violation beyond the library warnings of its empty settings, the `.kicad_pro` must hold the class, and `kicad-cli pcb upgrade --force` must resave the board to the same bytes. It reads the same library as the round trip, skips without a library or `kicad-cli`, and the `libraries` job runs it:

```sh
cargo test -j 8 -p lf-server --test new_board_acceptance
```

The render check compares each layer as Leadframe draws it with KiCad's plot of it:

```sh
cargo xtask render-check                 # the CI set in corpus/render.toml
cargo xtask render-check --set all       # tiers 1 and 2 (also: tier1, tier2)
cargo xtask render-check --board <path>  # one board
```

For each board it has `kicad-cli pcb export svg` plot every enabled layer in black and white on the full page, without the drawing sheet or drill marks. The plots are cached under `target/oracle/svg/`, keyed by the board's bytes and its project's, the `kicad-cli version` and the installed fonts (as the system's `/usr/bin/fc-list` lists them), so a plot is only reused by a machine that would make it again. A machine without `kicad-cli` can't reuse them and skips every board. It rasterises each plot with `resvg` at 0.05 mm a pixel, over the box either side draws in on that layer with a millimetre round it, and draws the same box and layer offscreen with only what KiCad plots: no holes, points, images, zone outlines or net names. At that scale a line a pixel too wide on each side, a dash drawn solid or a gap filled in shows. A box more than 4094 pixels along a side is cut into tiles, each drawn and compared in turn with a pixel of the next one round it, so a run holds one tile's pictures at a time (about 200 MB). The largest boards (the 48 MB VCU118) take the run to about 2 GB, most of it the board and its scene. Before it draws a board, it lays the board's outline-font text out again in the fonts fontconfig finds, as the server and KiCad do, so both sides set a face the machine lacks, such as Ubuntu Sans or Calibri, in the same substitute. It compares coverage, not colour, since KiCad's plot colours aren't its editor's. Leadframe draws KiCad's view, not its plotter, so the metric is looser than pixel equality in a few ways, each for a reason:

- **Hairlines.** Lines in the plot thinner than a pixel are widened to one. The view draws every line at least a pixel wide (`GAL`'s minimum line width), where the plot antialiases a thin line too faint to count.
- **Thresholds.** A pixel is covered at about 6% ink. A pixel that one side covers is a difference only if the other side has no ink at all (about 1%) there. A plot's antialiased edge or faint hairline is not enough to count as covered, but it is enough to show the view drew something there.
- **Neighbourhood.** A pixel differs only when the other side has no ink within a pixel (0.05 mm) of it. Two rasterisers place an edge up to a pixel apart: with no neighbourhood, two thirds of the CI set's layers fail on edges alone. A missing or extra shape, a dash drawn solid, or a line more than a pixel too wide on a side is still a difference.
- **Masks.** Some boxes are left out of the comparison:
  - *Barcodes and outline-font text without a matching cache.* Leadframe draws these as stand-ins or approximately.
  - *Text whose glyphs Leadframe keeps from the file.* That is text in a face the font lookup finds no font for at all (where fontconfig can't be loaded), and outline-font table cells, which aren't laid out again. kicad-cli lays them out, where Leadframe draws the file's render cache. The box grows by half a text height across the lines and, along them, by a text height or a quarter of the run, whichever is more (kicad-cli sets the text in a font of its own, which can run longer than the cached glyphs, all to one side when the text is anchored at an end). The check prints the share of each layer this mask hides, and a layer fails when it hides more than 10% of what either side draws (unless `[font_cap]` raises the cap for it, below): past that the layer is barely checked, and an `fc-list` that fails would mask every outline-font text.
  - *A drill chart, on every layer but its own.* KiCad's plotter draws a chart's symbols on every layer it plots (`PlotChartSymbols` doesn't check the layer), and the view only on the chart's.
  - *A via's hole, on the copper layers it spans.* The view draws a via's copper as a ring with the hole on a layer of its own, and the plot with no drill marks fills the disc.
  - *An unfilled circle narrower than its line, whole, grown by half its line.* `SVG_PLOTTER::Circle` fills such a circle out to its radius and half its line after it has written a style that strokes it a line wide as well, so the SVG draws it half a line wider all round than KiCad means. Such a circle is a dot, all of it inside that difference, so the whole of it is masked rather than a ring round it; a missing or misplaced dot isn't caught.

  The boxes of the first two kinds also get a margin, because a stand-in, an approximation or another font can sit a little outside the box.
- **Tolerance.** A layer fails when the pixels that differ are more than 0.5% of those KiCad covers.

Two lists in `corpus/allowlist.toml` let a layer fail, and a third lets a layer mask more text, each entry with its board, layer and a reason:

- `[render_exceptions]` holds the places where KiCad's plot and view differ that the check can't draw around. The plot joins mask openings closer than the board's minimum web width and leaves out an NPTH pad as big as its hole. One Allegro import's mask layers hold only pads of negative size, which the plot draws as specks a micrometre across that the rasteriser now and then counts. Two differences it draws around, with the offscreen renderer's `as_plotted` option: the view draws a pad's mask opening at the pad's size (`PCB_PAINTER::draw( const PAD* )` zeroes the margin on mask layers), where the plot opens it by the mask margin; and the view shifts left- and right-aligned text by 0.16 of its pen width (`PCB_PAINTER::strokeText`), where the plot places it where `FONT::Draw` does.
- `[font_cap]` raises the 10% cap on the missing-font mask for a layer, with the cap and why. The rest of the layer is still compared at the usual tolerance, and an entry whose layer stays within 10% fails the check. It lists no layer: with fontconfig, every face finds a font.
- `[render_gaps]` holds what Leadframe doesn't draw as KiCad does yet. A custom pad isn't grown or shrunk by a margin. A zone filled before KiCad 6 with a stroked fill isn't grown by half its minimum width on load, which needs polygon offsetting.

The summary line counts the two lists apart. An entry for a layer that passes, or that has nothing to compare, fails the check, so the lists stay current. Only the boards being checked are held to that; an entry for a board no set names fails on any run, except a tier-2 board on a machine that hasn't built tier 2. A plot past the million elements `resvg` reads is reported and left out. Pictures of each failing layer go to `target/tmp/render-check/`, one for each tile with differences: grey where both cover, bright red or cyan where a pixel differs (only KiCad or only Leadframe covers it), dull red or cyan where one side covers a pixel and the other has ink within a pixel of it, and dark blue where masked. The CI set is KiCad's demos plus tier 1 boards that hold the item types the demos lack, and the check fails when the set stops holding one. The `Oracle` workflow runs it on each change and sweeps all of tier 1 weekly. Tier 2 is checked locally only, as CI doesn't build it.

The connectivity check compares the missing connections, and the tracks and vias that dangle, with KiCad's DRC report:

```sh
cargo xtask connectivity-check                 # the CI set in corpus/connectivity.toml
cargo xtask connectivity-check --set all       # tiers 1 and 2 (also: tier1, tier2)
cargo xtask connectivity-check --board <path>  # one board
```

For each board it runs `kicad-cli pcb drc` on a copy, with a project that turns on only the three checks it compares. The board's own project and rules file are left out, because either can switch a check off. Zones aren't refilled. The reports are cached under `target/oracle/drc/` by the board's bytes, the build of `kicad-cli`, the program run as `kicad-cli` (so a script round it has reports of its own) and the settings, and `cargo xtask oracle` clears those that another build made. The check needs `kicad-cli` even when the reports are cached.

- **Missing connections** must join the same items, on the nets the report names, and start at the same places. The two ends can be in either order, because KiCad's sort doesn't keep the order of equal distances. The report gives only the place a line starts, so for the other end the check makes sure that Leadframe's line ends on an anchor of its item.
- **Dangling tracks and vias** must be the same items, on the same nets, at the same places.
- **Items without a usable UUID** get a random one from KiCad, so they go by kind, position and net.
- **Ties.** Two lines of the same length can be swapped without either being wrong. A net whose lines differ passes if it has as many as KiCad's, KiCad's join all of its groups of joined items, and the total lengths are the same. A net with a line to a zone skips the length, because the report doesn't say where on the zone the line ends, but its lines must still start where Leadframe's between the same items do, and on an anchor unless they start on a zone. `[ties]` in `corpus/connectivity.toml` lists the nets expected to pass only as ties, by board, each with what differs. A tie it doesn't list fails, and so does an entry for a net that isn't a tie.
- **Limits.** KiCad stops at 499 missing connections, 199 dangling tracks and 199 dangling vias. It finds missing connections one net at a time, in order of net code, and dangling tracks and vias in the order of the file, and checks the limit before each. So in a full list every net before the last one listed is compared in full, and so is every dangling item before the last one listed. In the last net, the lines must start on anchors and join groups that are apart, with no line repeated and no loop; a line there that isn't Leadframe's makes the net a tie, as the order of lines that start at one place can't be told. Nets after it aren't compared. The check prints these boards.

`[connectivity_exceptions]` in `corpus/allowlist.toml` lists the nets allowed to differ, by board, each with a reason. An entry that isn't needed, or that names an unknown board or net, fails the check. So does a board that is missing, that Leadframe can't read (unless `[malformed]` lists it) or that KiCad gives no report on, and a run that compares nothing. Without `kicad-cli` the boards are skipped, or fail with `LEADFRAME_REQUIRE_ORACLE=1`. The `Oracle` workflow runs the CI set on each change and all of tier 1 weekly.

The corpus has tiers. Tier 1 is KiCad's demos and test boards, and tier 3 is any other board in the manifest. Tier 2 is the boards that kicad-yaml builds from its examples. `cargo xtask corpus` builds them into `target/corpus/kicad-yaml/` and lists them in `target/corpus/tier2.toml`, so the checked-in manifest is the same with or without kicad-yaml. It looks for kicad-yaml at `../kicad-yaml`, or at `LEADFRAME_KICAD_YAML`, runs it with `uv`, and takes `KICAD_SHARE` from the `kicad-cli` install unless you set it. With any of those missing, it prints that tier 2 is skipped. A board that won't parse stops the scan, unless it is listed under `[malformed]`.

`cargo xtask census` prints, for each board, the heads of the raw nodes left, then totals per head and tier. Every tier 1 and tier 2 board now reads with none left, and `demos_fully_typed` holds that. A raw node can still appear in a file the corpus doesn't hold: a dimension in the format before 6.0, or a stackup table.

The other checks need no KiCad. Every current-format board that KiCad wrote must survive a parse and write unchanged from its first item on. The writer stamps the header lines and rebuilds the board-level sections the way KiCad 11 does, so those are checked against the oracle. Boards edited by hand go under `[non_canonical]` in `corpus/allowlist.toml`. A few boards that KiCad saved are left out of that check because KiCad 11 rewrites their drawings on load, such as arcs whose points sit on a line and text angles below zero. Bold text widths in older boards are migrated on the expected side, so the rest of those boards is still compared. The oracle check covers those.

You can get KiCad's output without installing it. Each run of the `Oracle` workflow keeps it for 14 days as the `kicad-oracle` artifact:

```sh
gh run download <run-id> --name kicad-oracle --dir target/oracle
```

### Layout

| Path | Contents |
| --- | --- |
| `crates/lf-sexpr` | S-expression lexer, node tree and writers |
| `crates/lf-geom` | Units and geometry, and KiCad's polygon approximations of shapes |
| `crates/lf-board` | The board model, pad shapes, text variables and the stroke font |
| `crates/lf-font` | Outline-font glyphs as KiCad gets them from FreeType and HarfBuzz: loading, shaping, hinted outlines, fake bold and italic, and text laid out in them as KiCad lays it out. Finds a text's font as KiCad does, through the system's libfontconfig, opened at run time so building needs no fontconfig headers |
| `crates/lf-props` | KiCad's item properties, one table per class: how each is read and set, and when it shows; and the coordinate frames they use |
| `crates/lf-inspect` | The query core for the server and the browser: item geometry and properties, hit testing and what a click selects |
| `crates/lf-library` | KiCad's library tables, and the libraries a board sees |
| `crates/lf-pcb-io` | Reading and writing `.kicad_pcb` files |
| `crates/lf-project` | Reading and writing `.kicad_pro` project files as KiCad does, migrations included |
| `crates/lf-commit` | Commits and undo history |
| `crates/lf-api` | The public command interface |
| `crates/lf-server` | The `leadframe` binary: `leadframe serve` and the `leadframe mcp` relay |
| `crates/lf-render` | The `wgpu` renderer |
| `crates/lf-wasm` | WebAssembly bindings for the browser |
| `crates/lf-conformance` | The harness that checks the port against `kicad-cli` |
| `xtask` | `cargo xtask`: codegen (keywords, schemas, TypeScript types, the stroke font), the test corpus, the census, the pending lists and oracle runs |
| `interface` | The public interface contract, one page per version |
| `schemas/v0` | JSON Schemas of the public commands and results, generated |
| `web` | The Svelte app |
| `web/e2e` | Playwright tests of browsers and an agent on one board |
| `vendor/kicad` | KiCad's source, as a submodule |

### Contributing

Read [PORTING.md](PORTING.md) first. It sets out the provenance header every ported file carries, how modules mirror KiCad's files, and how the KiCad pin moves. Commits and pull request titles are [Conventional Commits](https://www.conventionalcommits.org/).

## Security

Leadframe has no accounts or authentication, so `leadframe serve` listens on `127.0.0.1` by default. Don't expose it to a network you don't trust. The server answers only requests addressed to its own host and port, which stops a web page from reaching it through DNS rebinding, and it refuses WebSocket and MCP connections from pages on other origins. Each `--allow-host` name is also answered, on any port and from its `http://` or `https://` origin, so give it only names that point at your own proxy.

To report a vulnerability, open a [private security advisory](https://github.com/edcs/leadframe/security/advisories/new) on GitHub. Please don't open a public issue.

## Licence

Leadframe is under the [GPL-3.0-or-later](LICENSE), because it contains code ported from KiCad. KiCad's libraries, if Leadframe ever bundles them, stay under CC-BY-SA 4.0 with their library exception. `crates/lf-font` also ports parts of FreeType, which it takes under the GPL-2.0-or-later option of FreeType's dual licence. The Liberation Mono font its tests use is under the SIL Open Font License 1.1, in `crates/lf-font/tests/fonts/LICENSE`. KiCad is a registered trademark of its owners, and Leadframe is not affiliated with or endorsed by the KiCad project.
