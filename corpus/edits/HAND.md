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
