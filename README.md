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
  <a href="#how-it-compares">How it compares</a> ·
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#development">Development</a> ·
  <a href="#security">Security</a> ·
  <a href="#licence">Licence</a>
</p>

---

Leadframe is at the start. It serves a project's boards to your browser, where you can move and rotate footprints while an agent edits the same board over MCP.

<p align="center">
  <img src=".github/assets/hero.png" alt="The Leadframe board view in its dark theme, showing the PIC programmer demo board fitted to the window. A layer list with colour swatches is on the left, the board with copper, silkscreen and outline in the middle, and a footprint list with a properties panel is on the right. One footprint, U3, is selected, with a ring on its anchor and its position and angle in the properties panel. The status bar shows the board's revision and an open connection." width="100%">
</p>

An agent that edits a PCB today has two poor choices. It can generate a file and hope, because it can't update a design a person has open in KiCad. Or it can use KiCad's IPC API, which in KiCad 10 only covers the PCB editor. Neither lets you watch the agent work and step in yourself.

Leadframe is a port of KiCad's PCB editor core to Rust, compiled to WebAssembly, with a Svelte interface. A person and an agent drive the same open design through one public command interface, and each sees the other's changes as they happen.

## Why Leadframe

- **Agents are first-class users.** Commands are defined once and exposed as MCP tools and over the browser's live connection. Their JSON Schemas sit in `schemas/v0/`, a versioned public contract. The browser has no private back doors.
- **KiCad-compatible files.** It reads and writes KiCad 11 board files, and a saved board should match what KiCad itself would write. Saving fails if a value can't be written back, so data is never dropped silently.
- **Runs in the browser, and you host it.** One native binary, `leadframe serve`, holds the open design, serves the web UI and keeps every connected browser in sync. It binds to localhost by default.
- **Ported from KiCad.** Each module names the KiCad file and commit it came from, and is checked against `kicad-cli`. Where KiCad decides something, Leadframe copies the decision.
- **Open source.** GPL-3.0-or-later, in public from the first commit.

### What it does today

The libraries read every board in KiCad's demos and test data into typed items and write them back, and the conformance checks compare the result with `kicad-cli`. What still differs is listed in the allowlist and the porting backlog.

`leadframe serve` holds a project's boards open and serves the web app. In the app you pan, zoom, hide layers, pick a footprint from the list or the board, drag it, turn it, undo, redo and save. Any client on the WebSocket or MCP can do the same, and each one sees the others' changes. If KiCad or another program writes a board while it is open, the server reloads it, or reports a conflict when you have unsaved edits.

### Not there yet

The work comes in six stages, each usable on its own:

1. **Open and move.** Read a KiCad 11 board, draw it in the browser, let a person or an agent move and rotate footprints, and save a file KiCad opens cleanly.
2. **A full viewer.** Every board item type drawn, with tools to inspect them.
3. **Board editing.** Connectivity, design rule checks, zone filling, and commands for arrays, per-cell edits and chains.
4. **Routing.** A port of KiCad's push-and-shove router.
5. **Schematics.** The schematic editor and electrical rule checks, with the schematic synced to the board.
6. **Libraries and outputs.** Footprint and symbol editors, fabrication outputs, 3D and a desktop app.

There is no release yet.

## How it compares

- **[KiCad](https://www.kicad.org)** is the real thing, and Leadframe depends on it as the source it ports from and the oracle it tests against. Use KiCad for real work today. Leadframe aims to open the same files in a browser, with an open agent interface.
- **[ZiroEDA](https://github.com/ZiroEDA/ziro-designer)** is the closest relative: a GPL-3.0 TypeScript port of KiCad 10's C++, mirrored file by file, running in the browser at [designer.ziroeda.com](https://designer.ziroeda.com). It covers the schematic and PCB editors and is far ahead of Leadframe. Its interface is React around a rebuild of KiCad's wxWidgets layout, and its AI agent server is a separate private repository, which is the gap Leadframe targets.
- **[PCBJam](https://github.com/PCBJam/pcbjam)** compiles KiCad's own C++ and wxWidgets to WebAssembly with Emscripten, so it follows upstream closely. The interface stays KiCad's, drawn into a canvas, so it can't be restyled much. atopile keeps a [PCB-only fork](https://github.com/atopile/pcbjam).
- **[PCBCraft](https://github.com/tangency-labs/pcbcraft-gpl)** is a GPL-3.0 Rust EDA application, built MCP-first, with one window and tabbed workspaces. Its own README calls it an early foundation and not yet a KiCad replacement. The interface and engine compile to WebAssembly, though browser file open and save aren't implemented yet. It exports KiCad boards and reads KiCad's installed libraries.

## Install

Leadframe has no release yet, so you build it from source. You need Git and Rust; `rustup` installs the toolchain the repository pins.

```sh
git clone https://github.com/edcs/leadframe.git
cd leadframe
git submodule update --init
cargo install --path crates/lf-server
```

That puts the `leadframe` binary in `~/.cargo/bin`. The submodule holds KiCad's demo boards, which the quick start uses.

## Quick start

Copy one of KiCad's demo projects out of the submodule, so your edits don't touch it, and serve the copy:

```sh
mkdir -p target/demo
cp vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb target/demo/
cp vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pro target/demo/
leadframe serve target/demo
```

Build the web app with `pnpm install` and `pnpm -C web build`, then open http://127.0.0.1:4310. The server listens there until you press Ctrl-C. If the folder holds one board, the app opens it. If it holds several, you pick one, or add `?board=name.kicad_pcb` to the address. `--bind` picks another address. It only opens boards inside the directory you give it, and it never writes the `.kicad_pro`.

Clients talk to it at `ws://127.0.0.1:4310/ws` in JSON text frames. Subscribe to a board, then send a command in an envelope:

```json
{"type": "subscribe", "board": "pic_programmer.kicad_pcb"}
{"type": "command", "id": 1, "envelope": {"board": "pic_programmer.kicad_pcb", "command": "move_footprint", "id": "U3", "x": 120, "y": 80}}
```

You get a `snapshot` of the board, a `result` for command 1, and a `change_set` that every subscriber receives too. The JSON Schemas in `schemas/v0/` describe each command and its result. Send `{"type": "command", "id": 2, "envelope": {"board": "pic_programmer.kicad_pcb", "command": "save"}}` to write the file.

Until the app is built, that address shows a page that says how to build it.

In the app: drag a footprint to move it, press `R` to turn the selected one by 90 degrees, `F` to fit the board, Ctrl or Cmd with `Z` to undo (add Shift to redo) and Ctrl or Cmd with `S` to save. The wheel zooms at the cursor, and the middle button or Space with a drag pans. If another program changes the file while you have unsaved edits, a banner offers to reload the file or keep your edits and save.

### From a coding agent

The server also speaks MCP at `/mcp`, so a coding agent can drive the board you have open. For Claude Code:

```sh
claude mcp add leadframe --transport http http://127.0.0.1:4310/mcp
```

A client that only speaks stdio can run `leadframe mcp` instead. It relays to the server at `http://127.0.0.1:4310/mcp`, and `--url` points it elsewhere:

```sh
claude mcp add leadframe -- leadframe mcp
```

Each command is a tool, such as `list_footprints`, `move_footprint` and `batch`, and the agent's changes reach the browser as change sets with the agent's client name as their origin. The tools' schemas are the files in [`schemas/v0/`](schemas/v0/).

## Development

You need Git, Rust (the repository pins its toolchain in `rust-toolchain.toml`, so `rustup` installs the right one), Node and pnpm.

### Check out and build

```sh
git clone https://github.com/edcs/leadframe.git
cd leadframe
git submodule update --init
cargo build
pnpm install
```

`vendor/kicad` is KiCad's source at the commit Leadframe ports from. It is large, so the first update takes a while.

### Test

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -j 8
cargo build --target wasm32-unknown-unknown -p lf-board -p lf-pcb-io -p lf-api
```

The JSON Schemas in `schemas/v0/` come from the Rust command types. After you change a command or a result, regenerate them and commit the result. CI fails if they don't match:

```sh
cargo xtask schema
```

The renderer draws text with KiCad's stroke font. Its glyph table, `crates/lf-render/src/font/newstroke.bin`, is generated from `vendor/kicad/common/newstroke_font.cpp` and committed, so a build doesn't need `vendor/`. Regenerate it only when the KiCad pin moves:

```sh
cargo xtask gen-font
```

Text in an outline font that has no cached glyph outlines in the board file also draws in the stroke font, because Leadframe has no outline fonts. `Scene::build_with_variables` takes the project's `text_variables` so that `${NAME}` in text resolves; `Scene::build` resolves only what the board itself holds.

The browser bindings in `crates/lf-wasm` build into `web/src/lib/wasm/`, which is generated and not committed. The script installs `wasm-bindgen-cli` at the version in `Cargo.lock` under `target/tools`, so nothing goes in globally. It needs the `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`). Build it before the web tests, which read the demo board from `vendor/kicad`:

```sh
pnpm -C web build:wasm
pnpm -C web test --maxWorkers=4
```

`pnpm -C web build` builds the wasm bindings if they are missing, then the app into `web/dist`, which `leadframe serve` serves. `pnpm -C web dev` runs the app on Vite's dev server and proxies the WebSocket to a `leadframe serve` on the default address. The TypeScript types in `web/src/lib/api.ts` come from the schemas, so after `cargo xtask schema` run `cargo xtask ts-types` and commit both.

`Viewer` is the browser's copy of the open board. Give it the server's snapshot with `load_snapshot(text, revision, text_variables_json)`, feed it each `change_set` frame's JSON to `apply_change_set`, and call `render()` for a frame. `Viewer.headless(width, height)` has no canvas, so it runs in Node, where `render()` does nothing.

The browser view draws with WebGL2. WebGPU is opt-in: add `?gpu=webgpu` to the address. It isn't checked on real desktop GPUs yet, and on the software adapter in headless Chromium it draws a blank canvas, so leave it off unless you are testing it. A GPU error or a lost device is logged to the browser console.

Three scripts in `web/scripts/browser/` drive a real Chromium (through `playwright-core`) against a running `leadframe serve` on a scratch copy of a demo project. Set `LEADFRAME_CHROMIUM` to a Chromium binary, or install one with `pnpm -C web exec playwright-core install chromium`; `LEADFRAME_URL` points at a server that isn't on the default address.

```sh
pnpm -C web browser:hero --select U3 --out .github/assets/hero.png   # regenerate the README screenshot
pnpm -C web browser:drag     # drag in one browser, check a second one sees it; keys and save
pnpm -C web browser:perf --board big.kicad_pcb   # load time, heap, pan and zoom frame times
```

`pnpm -C web check` type-checks the app and runs in `pnpm -C web build`.

Conformance tests compare Leadframe's output with `kicad-cli pcb upgrade --force` from KiCad's nightly build. On Fedora, install it with:

```sh
sudo dnf copr enable @kicad/kicad
sudo dnf install kicad-nightly
```

Set `LEADFRAME_KICAD_CLI` to the `kicad-cli` path, or leave `kicad-cli-nightly` or `kicad-cli` on your `PATH`. Then:

```sh
cargo xtask corpus   # rescan vendor/kicad into corpus/manifest.toml, and build kicad-yaml's examples
cargo xtask oracle   # run kicad-cli over the current-format boards, cached in target/oracle/
cargo xtask census   # list the raw nodes each board still keeps, by tier
cargo test -j 8 -p lf-conformance
```

The oracle output is cached by input hash, along with the `kicad-cli version` that made it. Without it, the oracle checks skip the boards they have no output for and print a count. Three checks use it:

- Reading each oracle output into a board and writing it back must give the same bytes.
- Converting each current-format corpus board must give KiCad's output. The boards that don't yet are listed under `[conversion_pending]` in `corpus/allowlist.toml`, with the head of the first difference and a class: `raw` (the difference sits inside a family the model still keeps as raw nodes), `random-uuid` (KiCad invents a UUID for an item that has none, so no writer can match it; the board must match once those UUIDs are left out of KiCad's side) or `other`. The test fails when a listed board starts to match, when an unlisted board differs, and when a listed board differs anywhere but at its stored head. The per-board report goes to `target/conformance/conversion.txt`.
- Boards older than the current format are written, and KiCad's re-save of that output must equal it. Differences are listed under `[resave_pending]` in the same way. KiCad is not always a fixed point of its own output: it writes `F.Adhes` without a user name, then adds `F.Adhesive` when it reads that back, so the boards with that layer are listed.

The corpus has tiers. Tier 1 is KiCad's demos and test boards, and tier 3 is any other board in the manifest. Tier 2 is the boards that kicad-yaml builds from its examples. `cargo xtask corpus` builds them into `target/corpus/kicad-yaml/` and lists them in `target/corpus/tier2.toml`, so the checked-in manifest is the same with or without kicad-yaml. It looks for kicad-yaml at `../kicad-yaml`, or at `LEADFRAME_KICAD_YAML`, runs it with `uv`, and takes `KICAD_SHARE` from the `kicad-cli` install unless you set it. With any of those missing, it prints that tier 2 is skipped.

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
| `crates/lf-geom` | Units and geometry |
| `crates/lf-board` | The board model |
| `crates/lf-pcb-io` | Reading and writing `.kicad_pcb` files |
| `crates/lf-commit` | Commits and undo history |
| `crates/lf-api` | The public command interface |
| `crates/lf-server` | The `leadframe serve` design server |
| `crates/lf-render` | The `wgpu` renderer |
| `crates/lf-wasm` | WebAssembly bindings for the browser |
| `crates/lf-conformance` | The harness that checks the port against `kicad-cli` |
| `xtask` | `cargo xtask`: codegen (keywords, schemas, the stroke font), the test corpus and oracle runs |
| `schemas/v0` | JSON Schemas of the public commands and results, generated |
| `web` | The Svelte app |
| `vendor/kicad` | KiCad's source, as a submodule |

### Contributing

Read [PORTING.md](PORTING.md) first. It sets out the provenance header every ported file carries, how modules mirror KiCad's files, and how the KiCad pin moves. Commits and pull request titles are [Conventional Commits](https://www.conventionalcommits.org/).

## Security

Leadframe has no accounts or authentication, so `leadframe serve` binds to `127.0.0.1` by default. Don't expose it to a network you don't trust. The server answers only requests addressed to its own host and port, which stops a web page from reaching it through DNS rebinding, and it refuses WebSocket and MCP connections from pages on other origins. To report a vulnerability, email the maintainer or open a private security advisory on GitHub rather than a public issue.

## Licence

Leadframe is under the [GPL-3.0-or-later](LICENSE), because it contains code ported from KiCad. KiCad's libraries, if Leadframe ever bundles them, stay under CC-BY-SA 4.0 with their library exception. KiCad is a registered trademark of its owners, and Leadframe is not affiliated with or endorsed by the KiCad project.
