# Reference edits

Each directory here is one edit, made by KiCad and replayed by Leadframe. It holds:

- `edit.toml`: the source board, the KiCad build that made the files, the edit as KiCad API
  requests (`kicad`) and as Leadframe commands (`leadframe`), and `new_ids`.
- `before.kicad_pcb`: KiCad's own save of the source board, with no edit.
- `after.kicad_pcb`: KiCad's save after the `kicad` requests.

## Making a pair

`cargo xtask kicad-refs` makes every pair, and `--only <name>` makes one. It needs the
`kicad-nightly` package that `corpus/oracle.toml` records. For each pair it:

1. copies the source board and its project into `target/tmp/kicad-refs/<name>/`, so nothing
   KiCad writes beside them lands in `vendor/`;
2. starts `kicad-cli-nightly api-server` on that copy, headless, with its socket and temporary
   files in `target/tmp/kicad-refs/`, and saves the board as `before`;
3. sends the items the edit touches back unchanged (`UpdateItems`) and saves again. If that
   save differs from `before`, the API itself changes those items, so the pair is refused and
   the property that moved is named;
4. sends the `kicad` requests in order, saves `after`, and writes the installed package into
   `kicad_build`.

The server is killed when the pair is done. `--check` makes every pair again into `target/tmp`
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

Leadframe commands are envelopes as the public interface takes them, run in order on the
`before` board. KiCad opens the source with its project, but the replay opens `before` without
one, so a command whose result rests on the project's settings, such as the default net class's
via size, gives those values itself. When the edit adds items, each side makes up its own UUIDs: with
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

## Checking

`cargo test -j 8 -p lf-conformance --test edit_pairs` replays every pair from the committed
files and lists each one whose save differs from `after`. It needs no KiCad.
