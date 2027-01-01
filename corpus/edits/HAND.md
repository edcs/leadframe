# Checks by hand

These are the checks between Leadframe and KiCad that no script can make: copy and paste
through the system clipboard in both directions, Board Setup read by eye beside KiCad's own
dialog, and the footprint chooser's top results for a fixed set of queries. Each item has exact
steps and a result line. Write on the result line what you saw: "same", or what differed.

## Before you start

Run everything from the root of the Leadframe checkout, on a Linux desktop with the KiCad
nightly that `corpus/oracle.toml` pins (`pcbnew-nightly`, `kicad-cli-nightly`).

1. Check the KiCad build: `cargo xtask oracle-check`. It must say the oracle matches the
   baselines.
2. Build Leadframe: `cargo build --release -p lf-server && pnpm -C web build`.
3. Make the scratch folders:

   ```sh
   mkdir -p target/hand/source target/hand/kicad target/hand/leadframe \
     target/hand/reverse target/hand/reference target/hand/setup
   cp vendor/kicad/demos/pic_programmer/pic_programmer.kicad_{pcb,pro} target/hand/source/
   cp vendor/kicad/demos/pic_programmer/pic_programmer.kicad_{pcb,pro} target/hand/reverse/
   for d in kicad leadframe reference; do cp corpus/edits/empty.kicad_pcb target/hand/$d/target.kicad_pcb; done
   cp target/hand/leadframe/target.kicad_pcb target/hand/leadframe/second.kicad_pcb
   cp corpus/edits/setup-stackup/before.kicad_pcb target/hand/setup/setup.kicad_pcb
   cp corpus/edits/setup-stackup/before.kicad_pro target/hand/setup/setup.kicad_pro
   ```

4. Use a free port for Leadframe, such as 4320, and open it as `http://127.0.0.1:<port>`, not
   by the machine's name: a browser gives a page the system clipboard only on `localhost` or
   over `https`. Allow the clipboard when the browser asks.

In both programs, "Position Relative To" is Shift+P. Set it to the grid origin with an offset
of X 100 mm and Y 100 mm. That puts what was pasted at the same point in both, wherever the
click dropped it.

To compare two saved boards, leave out the UUIDs, which differ by design:

```sh
diff <(grep -v '(uuid ' A.kicad_pcb) <(grep -v '(uuid ' B.kicad_pcb)
```

## 1. Copy in KiCad, paste in Leadframe

1. Serve the Leadframe folder:
   `target/release/leadframe serve target/hand/leadframe --bind 127.0.0.1:4320`, and open
   `http://127.0.0.1:4320/?board=target.kicad_pcb` in Chrome.
2. Open `target/hand/source/pic_programmer.kicad_pcb` in `pcbnew-nightly`.
3. In KiCad, click R1, then Shift-click C1 and one track that ends on a pad of R1. Press
   Ctrl+C with the pointer over R1's anchor.
4. In Leadframe's tab, press Ctrl+V, click on the sheet, then press Shift+P and place the
   pasted items at X 100, Y 100 from the grid origin. Press Ctrl+S.
5. In KiCad, open `target/hand/kicad/target.kicad_pcb` (File > Open, don't save the demo).
   Press Ctrl+V, click on the sheet, then Shift+P to X 100, Y 100 from the grid origin. Save.
6. Compare `target/hand/kicad/target.kicad_pcb` with `target/hand/leadframe/target.kicad_pcb`
   using the `diff` above.

- Leadframe drew the pasted R1, C1 and track at the pointer before the click:
  Result:
- The two saved boards match apart from UUIDs (same footprints, positions, nets, track):
  Result:

Then the same with Paste Special:

1. Make a fresh KiCad target: `cp corpus/edits/empty.kicad_pcb target/hand/kicad/special.kicad_pcb`.
2. In Leadframe, open `http://127.0.0.1:4320/?board=second.kicad_pcb`.
3. Copy in KiCad as in step 3 above. In Leadframe's tab press Ctrl+Shift+V, choose "Clear
   reference designators on all pasted symbols", tick "Clear net assignments" and press OK.
   Click on the sheet, press Shift+P for X 100, Y 100 from the grid origin, and press Ctrl+S.
4. In KiCad, open `target/hand/kicad/special.kicad_pcb`, press Ctrl+Shift+V with the same
   choices, click, Shift+P to X 100, Y 100 from the grid origin, and save.
5. Compare `target/hand/kicad/special.kicad_pcb` with `target/hand/leadframe/second.kicad_pcb`
   using the `diff` above.

- Paste Special gives the same board in both:
  Result:

## 2. Copy in Leadframe, paste in KiCad

1. Serve the demo copy: `target/release/leadframe serve target/hand/reverse --bind
   127.0.0.1:4320`, and open `http://127.0.0.1:4320/` in Chrome.
2. In Leadframe, click R1, then Shift-click C1 and the same track as in check 1. Put the
   pointer over R1's anchor and press Ctrl+C. The status bar says "Selection copied".
3. Open `target/hand/kicad/target.kicad_pcb` in `pcbnew-nightly` (restore it first with
   `cp corpus/edits/empty.kicad_pcb target/hand/kicad/target.kicad_pcb`). Press Ctrl+V, click on
   the sheet, then Shift+P to X 100, Y 100 from the grid origin. Save.
4. For the reference, open `target/hand/source/pic_programmer.kicad_pcb` in KiCad, copy the
   same three items there with Ctrl+C over R1's anchor, open
   `target/hand/reference/target.kicad_pcb`, paste, click, Shift+P to X 100, Y 100, and save.
5. Compare `target/hand/kicad/target.kicad_pcb` with `target/hand/reference/target.kicad_pcb`.

- KiCad pasted Leadframe's copy with no warning or error:
  Result:
- The board pasted from Leadframe's copy matches the one pasted from KiCad's own copy:
  Result:

## 3. Board Setup by eye

1. Serve the four-layer board: `target/release/leadframe serve target/hand/setup --bind
   127.0.0.1:4320`, open `http://127.0.0.1:4320/` in Chrome, and open File > Board Setup….
2. Open `target/hand/setup/setup.kicad_pcb` in `pcbnew-nightly` and open File > Board Setup….
   Put the two dialogs side by side.
3. Go through the pages below in both. For each, check the same fields in the same order, with
   the same values, units and choices.
4. Then on each page change one value in Leadframe, press OK, and Ctrl+S. Close pcbnew without
   saving, open the board in it again, and check that Board Setup shows the new value. File >
   Revert isn't enough: it reloads the `.kicad_pcb` and not the `.kicad_pro`.

| Page | Same fields and values when opened | KiCad shows Leadframe's change after a save |
| --- | --- | --- |
| Board Stackup > Board Editor Layers | | |
| Board Stackup > Physical Stackup | | |
| Board Stackup > Board Finish | | |
| Board Stackup > Drill Chart | | |
| Text & Graphics > Defaults | | |
| Text & Graphics > Formatting | | |
| Text & Graphics > Text Variables | | |
| Design Rules > Solder Mask/Paste | | |
| Design Rules > Pre-defined Sizes | | |
| Design Rules > Microvia Stacks | | |
| Design Rules > Net Classes | | |
| Design Rules > Component Classes | | |
| Board Data > Embedded Files | | |

- The pages Leadframe greys out (the rule pages, Zones, Teardrops, Length-tuning Patterns and
  Tuning Profiles) each say what they wait for:
  Result:

## 4. The chooser's top ten

1. Serve any project, such as `target/hand/source`, and open it in Chrome. Leadframe reads the
   same footprint library tables as the KiCad on this machine.
2. In Leadframe press A; in `pcbnew-nightly` choose Place > Add Footprint….
3. For each query below, type it into both search boxes and compare the first ten footprints
   in the tree, in order. `corpus/edits/search-*/results.txt` holds KiCad's list as the
   scripted check saved it.

| Query | Same ten footprints, same order |
| --- | --- |
| `0603` | |
| `crystal` | |
| `LED` | |
| `pinheader 2x05` | |
| `QFN-32 5x5` | |
| `R_0805` | |
| `SOIC-8` | |
| `SOT-23` | |
| `TO-220` | |
| `usb c` | |

- The preview, description, keywords and pad count shown for the first result of each query
  match KiCad's:
  Result:
