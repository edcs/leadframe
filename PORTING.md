# Porting from KiCad

Leadframe is a port of KiCad's code to Rust. These rules keep the port faithful, traceable and easy to hand out in small pieces. They apply to every file that comes from KiCad.

KiCad is pinned as a submodule at `vendor/kicad`. The current pin is `717864d`.

## Provenance header

Every ported file starts with these three lines:

```rust
// Ported from KiCad: <path in vendor/kicad> @ 717864d
// Deliberate differences: <none | list>
// SPDX-License-Identifier: GPL-3.0-or-later
```

- **Path.** The file's path inside `vendor/kicad`, such as `pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp`. A module made from several files lists each one.
- **Commit.** The commit the port was taken at, which is the pin at the time. When the pin moves, files are re-checked against it and their headers updated one by one (see "Moving the pin").
- **Deliberate differences.** `none`, or a list of where and why the Rust diverges from the C++. A difference nobody wrote down is a bug.

A file with no KiCad source, such as build tooling, says `none` after "Ported from KiCad" and still carries the SPDX line.

## One module per source file

Mirror KiCad's layout. Port one KiCad source file as one Rust module, or, when a file is large, one module per named part of it (a class or a group of related functions). Keep each module recognisable next to its original, so a reviewer can read the two side by side.

Don't merge modules because the C++ looks repetitive, and don't split them to suit Rust taste. Restructure only when a difference is listed in the header.

## Names

Keep KiCad's names, in Rust casing:

| KiCad | Rust |
| --- | --- |
| `FOOTPRINT` | `Footprint` |
| `PCB_TRACK` | `PcbTrack` |
| `GetPosition()` | `position()` |
| `SetPosition()` | `set_position()` |
| `F_Cu` | `FCu`, as an enum variant |

Constants keep their KiCad meaning and value. Where Rust's rules force a different name, note it in the header.

## Ownership: an arena and IDs

KiCad's object graph is full of raw pointers: items point to their parent, to their nets and to each other. Rust does not allow that shape directly, and Leadframe does not work around it with `Rc<RefCell<...>>`.

- Items live in an arena, keyed by `Kiid`, KiCad's stable item ID.
- Parent and child links are IDs, not references.
- Code that needs a neighbour looks it up in the arena.
- Nothing holds a borrow across a call that edits the board. Edits go through a commit.

## Units and numbers

- **Internal units** are `i32` nanometres, as in KiCad's default build: 1 mm is 1,000,000 IU.
- **Angles** are `f64` degrees, as in `EDA_ANGLE`.
- **Rounding** goes through a ported `KiROUND`. Don't use `as i32` or `.round()` where the C++ calls `KiROUND`, because they differ at the half-way point and on overflow.
- **Number formatting** in files follows KiCad's formatter, not Rust's default `Display`.

Match the C++ integer widths and overflow behaviour. Where it relies on wrapping or saturation, say so with the explicit Rust operation.

## Port it, don't reinvent it

Where KiCad's code decides something (file layout, number formatting, defaults, ordering), port that decision. Don't improve it, simplify it or rewrite it from what you think it should do. The goal is that a board round-trips to the same bytes KiCad itself writes, and that comes from copying behaviour, quirks included.

If KiCad's behaviour looks wrong, port it as it is, add a test that pins it, and write the oddity in the header. Fix it later in its own change, once the port is checked against `kicad-cli`.

A port is done when it agrees with `kicad-cli` on the corpus, not when it looks right.

## Moving the KiCad pin

Move the pin on purpose, in a change of its own:

1. Update the submodule: `git -C vendor/kicad fetch && git -C vendor/kicad checkout <commit>`.
2. Replace the commit in this file, in `README.md` and in every provenance header (`cargo xtask` will check and update them once it has that subcommand).
3. Diff the KiCad files each module was ported from between the old and new pin, and port the differences.
4. Record the format changes the new pin brings in the pull request.
5. Refresh the oracle outputs and run the conformance suite.

The footprint library pin moves with it: `FOOTPRINTS_PIN` in `crates/lf-library/src/settings.rs` and `footprints_commit` and `footprints_sha256` in `corpus/oracle.toml` name the `kicad-footprints` commit whose `.pretty` folders match the new KiCad package. Find it by comparing a clone's `.kicad_mod` files with the package's `footprints` folder, download that commit's GitLab archive to get its SHA-256, and run `cargo xtask oracle-check --record`. `cargo xtask oracle-check` refuses a pin that disagrees with the code.

When KiCad 11 is tagged, move the pin to the `11.0` tag.
