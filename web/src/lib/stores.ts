// SPDX-License-Identifier: GPL-3.0-or-later
// The app's state, and what the server's frames and the user's actions do to it.
import type { NetChange } from './trackvia';
import { derived, get, writable, type Readable, type Writable } from 'svelte/store';

import type {
  Command,
  Envelope,
  FoundItems,
  Frame,
  FootprintModel,
  ItemDetail,
  Measured,
  NetInfo,
  NetList,
  Origin,
  PropertyList,
  UnconnectedItem,
  PointMm,
} from './api';
import { frameFor, frameJson, PAGE_FRAME, choiceOf, toNm, type FrameChoice, type Point } from './frame';
import type { DialogMemory } from './dialogs';
import { skippedNotice } from './tools';
import { MeasureTool } from './measure';
import { panelRows, positionCommands, type PanelGroup, type PanelItem, type Placed } from './panel';
import { LocalRatsnestTool } from './ratsnest';
import {
  applySelection,
  choiceNote,
  footprintOf,
  itemTitle,
  PICK_LIMIT,
  type Candidates,
  type HitSummary,
  type SelectMode,
  LOCKED,
} from './selection';
import {
  loadViewOptions,
  nextHighContrast,
  NET_LAYERS,
  saveViewOptions,
  type PresetId,
  type StorageLike,
  type ViewOptions,
} from './view';
import { CommandError, type ConnectionState, type ServerFrame } from './ws';

export interface LayerInfo {
  /** The user's name for the layer, or else its canonical one. */
  name: string;
  /** The name the interface takes, such as `F.SilkS`. */
  canonical: string;
  color: string;
  visible: boolean;
}
export interface FootprintInfo {
  id: string;
  reference: string;
  value: string;
  x: number;
  y: number;
  angle: number;
  layer: string;
  pad_count: number;
}

/** What `describe` gives: `get_item`'s fields, with the item's `net` (null for none), which
 * the generated type leaves out. */
export type Described = ItemDetail & {
  net?: string | null;
  /** A footprint's field items, in its order. */
  fields?: { id: string; name: string; mandatory: boolean }[];
  /** A footprint's 3D models, as `get_item` gives them in `footprint.models`. */
  models?: FootprintModel[];
};

/** `preview_pad`: the pad's position and each copper layer's shape, in mm on the page. */
export interface PadPreviewShapes {
  position: PointMm;
  layers: { layer: string; polygons: PointMm[][] }[];
}

/** The part of the wasm `Viewer` the app uses. */
export interface ViewerLike {
  /** `netsJson` is the server's net names as a JSON array; empty keeps the text's order.
   * `projectClasses` says whether the board reads its nets' classes from the net settings. */
  load_snapshot(
    text: string,
    revision: number,
    textVariablesJson: string,
    netSettingsJson: string,
    netsJson: string,
    projectClasses?: boolean,
  ): void;
  apply_change_set(json: string): boolean;
  /** Takes a snapshot's `stale_fills`, as a JSON array, for `describe`'s `fill_stale`; a
   * change set carries its own. */
  set_stale_fills(idsJson: string): void;
  is_stale(): boolean;
  layers(): LayerInfo[];
  footprints(): FootprintInfo[];
  set_layer_visible(name: string, visible: boolean): void;
  /** Changes the view options named in the JSON; the rest keep their values. */
  set_view_options(json: string): void;
  /** Shows one of KiCad's layer presets (and the back view, for the back preset). */
  apply_preset(name: string): void;
  /** KiCad's Local Ratsnest tool: a pad switches its lines, a footprint all its pads to the
   * opposite of its first pad's; null puts every pad back. */
  toggle_local_ratsnest(id: string | null): void;
  /** The nets whose ratsnest lines are hidden, as a JSON array of names; unknown names are
   * ignored. */
  set_hidden_nets(namesJson: string): void;
  /** Fits the view to a box in page mm, with a margin; a box under 5 mm either way is widened
   * to 5 mm about its middle. */
  show_box(x1: number, y1: number, x2: number, y2: number): void;
  /** The board's count of missing connections, and the count of each net whose missing
   * connections changed since the last call or snapshot. Cheap, unlike `nets`. */
  unconnected_changes(): { total: number; nets: Record<string, number> };
  /** The view options as `set_view_options` takes them; `active_layer` is the layer's name in
   * the layer list, null when none is set. */
  view_options(): { high_contrast: string; active_layer: string | null; from_back: boolean };
  /** What a click at a pixel selects, narrowed as KiCad narrows it. */
  selection_candidates(px: number, py: number): Candidates;
  /** Every item under a pixel. */
  hits(px: number, py: number, tolerancePx?: number): HitSummary[];
  /** `get_item`'s fields for an item, in a frame (`''` for the page frame). Throws for an
   * item the board doesn't have. */
  describe(id: string, frameJson: string): Described;
  /** `describe_properties` for an item: each property's type, choices, and whether it shows
   * and can be written. Throws for an item the board doesn't have. */
  describe_properties(id: string, frameJson: string): PropertyList;
  /** What giving the tracks and vias `idsJson` the net `net` would touch. */
  net_change(idsJson: string, net: string): NetChange;
  /** A pad's copper shapes as a `PadStack` (JSON) would give them, for the pad dialog's
   * preview. Throws for a padstack `set_padstack` can't read. */
  preview_pad(id: string, stackJson: string): PadPreviewShapes;
  /** Board Setup's Physical Stackup fields once the board's layers go from `oldJson` to
   * `newJson` (layer names), with the thickness of the dialog's `rowsJson` spread again. */
  stackup_for_layers(
    oldJson: string,
    newJson: string,
    rowsJson: string,
  ): Record<string, any>;
  set_selection(idsJson: string): void;
  /** KiCad's Select Connection on the selected items (a JSON array of IDs): the items selected
   * after the press, those given first, and their tracks' length. No items when none of them is
   * a footprint, a connected item or a graphic shape off copper. */
  expand_connection(idsJson: string): Connection;
  /** Select Connection with nothing connected selected: the first copper item under a pixel and
   * what the press adds to it, that item first; no items when there is none. */
  select_connection(px: number, py: number): Connection;
  /** The items of a JSON array of IDs that the board still has, and their tracks' length. */
  connection_summary(idsJson: string): Connection;
  set_highlight(json: string): void;
  /** `find_items`: the items matching a query, in a frame (`''` for the page frame). */
  find(queryJson: string, frameJson: string): FoundItems;
  /** `list_nets`: every net, or with a name that one net. Throws for a net the board lacks. */
  nets(filter?: string | null): NetList;
  /** The nets whose names contain the text, ignoring case: `list_nets`'s `name_contains`. */
  nets_matching(contains: string): NetList;
  /** The names of the nets a net class pattern matches, sorted. */
  nets_matching_pattern(pattern: string): string[];
  /** `{fields, sheets}`: the footprints' field names and sheet names. */
  component_class_choices(): { fields: string[]; sheets: string[] };
  /** Every missing connection, or a net's, in page mm, from the replica's own connectivity:
   * `list_unconnected`'s entries. Throws for a net the board lacks. */
  unconnected(net: string | null): UnconnectedItem[];
  /** Works on the net-name layout for about `budgetMs`: 0 when nothing is pending, 1 while
   * more work remains, 2 when finished names were swapped in (draw again). */
  step(budgetMs: number): number;
  to_screen(x: number, y: number): Float64Array | number[];
  /** `{x, y}`: the board point under a canvas pixel, in mm in the frame. */
  cursor(px: number, py: number, frameJson: string): { x: number; y: number };
  /** A point in page mm, in the frame. */
  to_frame(x: number, y: number, frameJson: string): { x: number; y: number };
  /** The item anchor nearest a pixel within the radius, in page mm, or undefined. */
  snap(px: number, py: number, radiusPx: number): { x: number; y: number; id: string } | undefined;
  /** The ids a box selection takes, between two corners in page mm: what lies wholly inside,
   * or with `crossing` what the box crosses. */
  items_in_box(x1: number, y1: number, x2: number, y2: number, crossing: boolean): string[];
  /** The server's `measure`: each end a JSON point in the frame or an item ID. */
  measure(fromJson: string, toJson: string, frameJson: string): Measured;
  /** Draws a footprint with its anchor at a point (mm) over the board, which stays put. */
  /** Draws items (a JSON array of IDs) moved by an offset (mm) over the board. */
  preview_items(idsJson: string, dx: number, dy: number): void;
  /** Draws items turned and flipped, then moved by an offset (mm); `turnsJson` is a JSON
   * array of `Turn`s, in order. */
  preview_turned(
    idsJson: string,
    turnsJson: string,
    dx: number,
    dy: number,
  ): void;
  /** `[x, y]` in page mm: the anchor of the items that a move picks up with the pointer at a
   * canvas pixel. */
  drag_origin(idsJson: string, px: number, py: number): ArrayLike<number>;
  /** `[x, y]` in page mm, before the move's offset: the point KiCad's Flip takes during a move
   * that has made these turns and picked the items up at `(grabX, grabY)`. */
  flip_pivot(idsJson: string, turnsJson: string, grabX: number, grabY: number): ArrayLike<number>;
  /** What M takes with nothing selected, the pointer at a pixel. */
  move_candidates(px: number, py: number): Candidates;
  /** Whether a move of the items is refused because of a lock. */
  holds_locked(idsJson: string): boolean;
  /** The items of the footprints among the ids that are locked themselves. */
  locked_children(idsJson: string): string[];
  /** The items a group holds itself; none for anything else. */
  group_members(id: string): string[];
  end_preview(): void;
  /** As `show_ghost`, for a library footprint's file text, drawn as it would be placed. */
  show_footprint_ghost(sexpr: string): [number, number, number, number];
  /** Draws the items of clipboard or footprint text over the board, their origin at (0, 0),
   * and gives their box in mm. Throws, drawing nothing, for text it can't read. */
  show_ghost(text: string): [number, number, number, number];
  /** Puts the ghost's origin at a page point, turned by `angle` degrees counter-clockwise
   * about it and then flipped left to right. */
  move_ghost(x: number, y: number, angle: number, flip: boolean): void;
  /** `[x, y]`: the middle of the ghost, which Flip turns several items about; empty when it
   * flips about the point they are held by. */
  ghost_flip_pivot(): ArrayLike<number>;
  end_ghost(): void;
  pan(dx: number, dy: number): void;
  zoom_at(px: number, py: number, factor: number): void;
  fit(): void;
  resize(width: number, height: number): void;
  /** Canvas pixels per CSS pixel, so the hit test reaches 5 CSS pixels. */
  set_pixel_ratio(ratio: number): void;
  render(): void;
}

/** A turn (degrees counter-clockwise) or a flip left to right made during a move. */
export type Turn =
  | { rotate: { degrees: number; about: [number, number] } }
  | { flip: { about: [number, number] } };

/** What the pointer offers the keys: KiCad's move tool. */
export interface Mover {
  /** KiCad's Move (`M`): the selection follows the pointer until a click drops it.
   * `abandoned` runs when the user gives the move up. */
  startMoveTool(abandoned?: () => void): void;
  /** Whether items are being moved, by a drag or the move tool. */
  moving(): boolean;
  /** Turns what is being moved 90 degrees about the point it was picked up by. */
  turn(clockwise: boolean): void;
  /** Flips what is being moved about that point. */
  flip(): void;
  /** Puts what is being moved back, or drops what is being pasted; false when there is
   * nothing to abandon. */
  escape(): boolean;
  /** The pointer over the board, or where it last was, in canvas pixels. */
  pointer(): { x: number; y: number } | null;
  /** KiCad's Paste: the items of the clipboard's text follow the pointer until a click puts
   * them on the board. `moving` holds meanwhile. False, saying why, for text it can't read. */
  startPaste(text: string, options: PasteOptions): boolean;
  /** KiCad's Place Footprint tool, started with nothing held: a click on the board opens the
   * chooser, and Esc ends it, as another tool starting does. `moving` doesn't hold. False while
   * something is moving. */
  placeTool(): boolean;
  /** The library footprint follows the pointer until a click places it, which leaves the tool
   * on with nothing held. Esc drops it. `moving` holds meanwhile. False, saying why, for text it
   * can't read. */
  startPlacing(footprint: LibraryChoice): boolean;
  /** Ends the placing tool, and drops what is being pasted or placed. */
  endPlacing(): void;
}

/** A library footprint picked in the chooser: its names, and its file's text. */
export interface LibraryChoice {
  library: string;
  name: string;
  sexpr: string;
}

/** Paste Special's choices. */
export interface PasteOptions {
  references: 'unique' | 'keep' | 'remove';
  clearNets: boolean;
}

/** Items selected together, and the summed length of their tracks and arcs, in mm. */
export interface Connection {
  items: string[];
  length_mm: number;
}

/** The box being dragged to select, between two corners in page mm. */
export interface SelectionBox {
  from: Point;
  to: Point;
  /** Drawn right to left: it takes what it crosses. */
  crossing: boolean;
}

/** What is highlighted in the picture: items brightened, a net, or both. */
export interface Highlight {
  ids?: string[];
  net?: string;
}

/** An item the search found. */
export interface SearchItem {
  id: string;
  kind: string;
  /** What the item is called: `Footprint U1`, `Text Hello`. */
  title: string;
  /** Its value or net, when it has one. */
  note: string;
}

/** What a search found: nets whose names contain the query, and items whose text does. */
export interface SearchResults {
  nets: NetInfo[];
  items: SearchItem[];
  /** More items matched than are listed. */
  truncated: boolean;
}

/** The most items a search lists. */
export const SEARCH_LIMIT = 100;

/** Item kinds that carry copper and a net, in the order KiCad's highlight looks for them
 * under the pointer; zones are tried only when none of these is there. */
const HIGHLIGHT_KINDS = ['pad', 'via', 'track', 'arc', 'shape'];

/** What the store needs from the connection. */
export interface Link {
  subscribe(board: string): boolean;
  reload(board: string): boolean;
  command(envelope: Envelope): Promise<unknown>;
}

export interface Notice {
  text: string;
  /** A sticky notice stays until dismissed; others fade. */
  sticky: boolean;
}

export function originLabel(origin: Origin | null): string {
  if (!origin) return '';
  if (origin.kind === 'agent') return `agent ${origin.client}`;
  return origin.kind;
}

/** Whether the server's name for a board is the one asked for: the same, or the same file
 * named from the project directory (`./a.kicad_pcb`) or by an absolute path. */
export function sameBoard(requested: string | null, served: string): boolean {
  if (requested === null) return true;
  const asked = requested.replace(/\\/g, '/').replace(/^(\.\/)+/, '');
  return asked === served || asked.endsWith(`/${served}`);
}

const NOTICE_MS = 4000;
/** How long a command waits for the change set of the one before it. */
const SETTLE_MS = 500;
/** How long `shows` waits for a change set before saying it hasn't come. */
export const SHOW_LIMIT_MS = 30_000;

/** The ratsnest's view options as `set_view_options` takes them: those given. */
function ratsnestJson(o: Partial<ViewOptions>): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  if (o.ratsnest !== undefined) out.ratsnest = o.ratsnest;
  if (o.ratsnestCurved !== undefined) out.ratsnest_curved = o.ratsnestCurved;
  return out;
}

/** A command's own fields; the store adds the board and the revision. */
export type Fields = { command: Command['command'] } & Record<string, unknown>;

/** What a half-typed edit started from. */
export interface EditStart {
  revision: number;
  frame: Frame;
  generation: number;
}

/** The dialog open over the board. */
export interface OpenDialog {
  name: string;
  props: Record<string, unknown>;
  /** Why the last OK failed, or empty. */
  error: string;
  /** An OK is on its way to the server. */
  busy: boolean;
  /** Tells one opening from the next. */
  key: number;
}

/** A dialog waiting for a click on the board: on an item, or on a point. `message` says so. */
export type Pick = { message: string } & (
  | { kind: 'item'; done: (id: string) => void }
  | { kind: 'point'; done: (at: Point) => void }
);

export class BoardStore {
  readonly revision = writable(0);
  readonly origin = writable<Origin | null>(null);
  readonly originLabel: Readable<string>;
  readonly board = writable<string | null>(null);
  /** The state of the link to the server. */
  readonly linkState = writable<ConnectionState>('connecting');
  readonly conflict = writable(false);
  readonly notice = writable<Notice | null>(null);
  readonly layers = writable<LayerInfo[]>([]);
  /** How the board is shown; kept per browser. The store pushes it to the viewer. */
  readonly viewOptions: Writable<ViewOptions>;
  readonly footprints = writable<FootprintInfo[]>([]);
  /** The selected items' IDs, in the order they were selected. */
  readonly selection = writable<string[]>([]);
  /** The zones whose fills are out of date, as the server last listed them. */
  readonly staleFills = writable<string[]>([]);
  /** How many items are selected and the length of their tracks and arcs, in mm, while more
   * than one is; null otherwise. */
  readonly selectionSummary = writable<{ count: number; length: number } | null>(null);
  /** The box being dragged over the board, while there is one. */
  readonly selectionBox = writable<SelectionBox | null>(null);
  /** The one selected item as `get_item` describes it, in `frame`; null with none or several. */
  readonly detail = writable<ItemDetail | null>(null);
  /** What the Properties panel shows of the selection. */
  readonly panel = writable<PanelGroup[]>([]);
  /** The frame the cursor, Properties and the measure tool read positions in. */
  readonly frame = writable<Frame>(PAGE_FRAME);
  /** The local origin Space sets, in page mm; null until it is set. */
  readonly localOrigin = writable<Point | null>(null);
  /** The origins the frame picker offers: the local one once it is set. */
  readonly frameChoices: Readable<FrameChoice[]>;
  /** The measure tool. */
  readonly measure: MeasureTool;
  /** The open dialog, or none. */
  readonly dialog = writable<OpenDialog | null>(null);
  /** What the open dialog waits for a click to give; the dialog is hidden meanwhile. */
  readonly picking = writable<Pick | null>(null);
  /** What the dialogs keep for the session. */
  readonly dialogMemory: DialogMemory = {
    boards: 0,
    moveExact: {},
    footprintPage: 0,
    pasteClearNets: false,
  };
  private dialogs = 0;
  /** KiCad's Local Ratsnest tool. One tool is on at a time: starting one ends the other. */
  readonly localRatsnest: LocalRatsnestTool;
  /** Device pixels per CSS pixel: canvas pixels are device pixels. */
  pixelRatio = 1;
  /** The board's pointer handling, while there is one. */
  mover: Mover | null = null;
  /** The net highlighted: its copper is brightened and the rest dimmed. The store owns it,
   * and draws it on every change; the pick list's brightening of the entry pointed at is
   * drawn on top and taken off again, leaving it as it was. */
  readonly highlight = writable<{ net: string } | null>(null);
  /** The board's nets, for the browser's Nets tab, with their missing connections counted. */
  readonly nets = writable<NetInfo[]>([]);
  /** How many connections the board is missing, hidden nets' too; null until the open
   * board's counts are read. */
  readonly unconnected: Readable<number | null>;
  private readonly unconnectedCount = writable<number | null>(null);
  /** Where each net is in `nets`, by name. */
  private netIndex = new Map<string, number>();
  /** The nets whose ratsnest lines are hidden, for the open board only. */
  readonly hiddenNets = writable<ReadonlySet<string>>(new Set());
  /** The net whose missing connections the Nets tab lists, or none. */
  readonly openNet = writable<string | null>(null);
  /** The item browser's tab. */
  readonly browserTab = writable<'footprints' | 'nets'>('footprints');
  /** The Nets tab lists only the nets with missing connections. */
  readonly onlyUnconnected = writable(false);
  /** Bumped when the status bar asks for the missing connections, so the browser clears its
   * search and shows them. */
  readonly browseRequest = writable(0);
  /** The pointer over the board, in canvas pixels; null when it is elsewhere. */
  hoverAt: { x: number; y: number } | null = null;
  /** The items a click left to choose from, while the pick list is open. */
  readonly pickChoices = writable<HitSummary[] | null>(null);
  /** Each pick list entry's second line: its layer, and a track's length. */
  readonly pickNotes = writable<string[]>([]);
  /** Where the pick list opens: the canvas pixel of the click. */
  readonly pickAt = writable<{ x: number; y: number } | null>(null);
  /** Whether the pick list can show more choices: the items the narrowing set aside. */
  readonly pickHasMore = writable(false);
  /** The anchor the one selected footprint is drawn at, in mm: its preview position while dragged. */
  readonly selectedAt = writable<{ x: number; y: number } | null>(null);
  /** The pointer over the board, in mm in `frame`. */
  readonly cursor = writable<{ x: number; y: number } | null>(null);
  /** The pointer's offset from the local origin, with the distance, in mm: KiCad's status bar
   * `dx dy dist`. Null until a local origin is set. Y follows the frame's Y up. */
  readonly localCursor = writable<{ dx: number; dy: number; dist: number } | null>(null);
  /** Bumped whenever the picture changes, so overlays redraw. */
  readonly redraw = writable(0);

  /** The board's replica and renderer. */
  readonly viewer: ViewerLike;
  private readonly link: Link;
  private noticeTimer: ReturnType<typeof setTimeout> | null = null;
  /** True from asking for a board until its snapshot arrives. */
  private awaiting = true;
  /** True after a stale viewer asked for a snapshot, until one arrives. */
  private resubscribing = false;
  /** The newest revision a command result has announced, for the board shown now. */
  private announced = 0;
  /** The revisions this client's conditional commands made, each with the revision it
   * expected, for the board shown now. */
  private own = new Map<number, number>();
  /** The revision the drag pressed last was pressed at, until its drop walks `own` from it:
   * one pointer makes one drag at a time, so a new press ends the one before. */
  private pressed: number | null = null;
  /** The revisions drops are walking `own` from now, each with how many walks. */
  private walking = new Map<number, number>();
  /** Bumped when a snapshot or a board switch resets `announced`; results sent before it are stale. */
  private generation = 0;
  /** Bumped each time the selection is chosen, but not when a change set prunes it. */
  private selections = 0;
  /** The board last asked for, as it was asked for. */
  private requested: string | null = null;
  /** The board shown before the one asked for, whose frames can still come: the server has
   * no unsubscribe, so a client stays subscribed to every board it has opened. */
  private previous: string | null = null;
  /** The end of the queue of conditional commands. */
  private tail: Promise<unknown> = Promise.resolve();
  /** The items the narrowing set aside, for Show More Choices. */
  private pickMore: HitSummary[] = [];
  /** The board point the pointer was last over, in page mm. */
  private pointerPage: Point | null = null;
  /** Space set the local origin and is still down: what it replaced, to put back if it pans. */
  private spaceUndo: { previous: Point | null } | null = null;
  /** Shift is held. */
  private shift = false;
  /** What the modifiers of the click that opened the pick list do with the choice. */
  private pickMode: SelectMode = 'replace';
  /** What the choice does instead of being selected. */
  private pickThen: ((id: string) => void) | null = null;

  private readonly storage: StorageLike | null;

  /** `storage` keeps the view options: the browser's `localStorage`, or null for none. */
  constructor(options: { viewer: ViewerLike; link: Link; storage: StorageLike | null }) {
    this.viewer = options.viewer;
    this.link = options.link;
    this.storage = options.storage;
    this.viewOptions = writable(loadViewOptions(options.storage));
    this.originLabel = {
      subscribe: (run) => {
        let current: Origin | null = null;
        return this.origin.subscribe((o) => {
          current = o;
          run(originLabel(current));
        });
      },
    };
    this.unconnected = { subscribe: this.unconnectedCount.subscribe };
    this.frameChoices = derived(this.localOrigin, (o): FrameChoice[] =>
      o ? ['page', 'aux', 'grid', 'local'] : ['page', 'aux', 'grid'],
    );
    this.measure = new MeasureTool(this.viewer, this.frame, () => this.pixelRatio);
    this.localRatsnest = new LocalRatsnestTool(this.viewer, () => this.invalidate());
    // One tool at a time, as KiCad activates one: a tool starting ends the other.
    this.measure.active.subscribe((on) => {
      if (on) this.localRatsnest.end();
    });
    this.localRatsnest.active.subscribe((on) => {
      if (on) this.measure.leave();
    });
    // Positions follow the frame chosen.
    this.frame.subscribe(() => {
      this.describeSelection();
      this.readCursor();
    });
    // Whatever sets the highlight, it is drawn: the first call, with the store's initial
    // value, draws nothing.
    let first = true;
    this.highlight.subscribe(() => {
      if (first) first = false;
      else this.drawHighlight(null);
    });
    let firstHidden = true;
    this.hiddenNets.subscribe((names) => {
      if (firstHidden) {
        firstHidden = false;
        return;
      }
      this.viewer.set_hidden_nets(JSON.stringify([...names]));
      this.invalidate();
    });
  }

  /** Redraws, and tells overlays to follow the camera. */
  invalidate(): void {
    this.redraw.update((n) => n + 1);
  }

  // Frames from the server.

  handleFrame(frame: ServerFrame): void {
    switch (frame.type) {
      case 'snapshot':
        this.loadSnapshot(frame);
        break;
      case 'change_set':
        this.applyChangeSet(frame);
        break;
      case 'board_reloaded':
        if (this.isOtherBoard(frame.board)) break;
        this.revision.set(frame.revision);
        this.conflict.set(false);
        this.say('Reloaded from disk.');
        break;
      case 'conflict':
        if (this.isOtherBoard(frame.board)) break;
        this.conflict.set(true);
        break;
      case 'error':
        // An error with no command id answers a subscribe or a reload, so no board is coming.
        if (frame.id === null) {
          this.resubscribing = false;
          this.say(frame.error.message, true);
        }
        break;
      default:
        // `result` and `error` frames answer commands; the connection settles those.
        break;
    }
  }

  /** True for a frame about a board other than the open one, and for any frame but a
   * snapshot while the open board's snapshot is still to come. */
  private isOtherBoard(name: string): boolean {
    if (this.awaiting) return true;
    const current = get(this.board);
    return current !== null && current !== name;
  }

  private loadSnapshot(frame: Extract<ServerFrame, { type: 'snapshot' }>): void {
    if (this.awaiting) {
      // The snapshot names the board the way the server does, which can differ from what was
      // asked for (`./a.kicad_pcb` or an absolute path). While another board's frames can
      // still come, only one that matches the request is adopted.
      if (this.previous !== null && !sameBoard(this.requested, frame.board)) return;
    } else if (this.isOtherBoard(frame.board)) {
      return;
    }
    this.awaiting = false;
    this.resubscribing = false;
    this.viewer.load_snapshot(
      frame.text,
      frame.revision,
      JSON.stringify(frame.text_variables ?? {}),
      JSON.stringify(frame.net_settings ?? {}),
      frame.nets ? JSON.stringify(frame.nets) : '',
      frame.project_classes ?? undefined,
    );
    const stale = frame.stale_fills ?? [];
    this.viewer.set_stale_fills(JSON.stringify(stale));
    this.staleFills.set(stale);
    this.board.set(frame.board);
    // Before the revision is set: a command waiting for its revision (`shows`) is told of the
    // new revision at once, and must see then that the snapshot replaced what it waits for.
    this.generation++;
    this.revision.set(frame.revision);
    this.endWaits();
    // Revisions count from this snapshot: a board switched to, or a server restarted, starts
    // again lower, and an older announcement would make every command expect a revision the
    // board never reaches.
    this.announced = frame.revision;
    this.own.clear();
    this.pressed = null;
    this.conflict.set(false);
    // A reload can drop nets: those hidden, open or highlighted go with them.
    this.loadNets();
    this.refresh();
    this.pushView();
  }

  private applyChangeSet(frame: Extract<ServerFrame, { type: 'change_set' }>): void {
    if (this.isOtherBoard(frame.board)) return;
    // The viewer ignores what isn't newer; the store has to agree, or the status bar would
    // name an origin for a change the picture doesn't show.
    if (frame.revision <= get(this.revision)) return;
    let failed = false;
    try {
      this.viewer.apply_change_set(JSON.stringify(frame));
    } catch {
      // The viewer may hold a half-applied board: nothing below is taken from this change
      // set, and a fresh snapshot replaces the board.
      failed = true;
    }
    if (failed || this.viewer.is_stale()) {
      // One request per episode: every change set until the snapshot arrives finds it stale.
      if (!this.resubscribing) {
        this.resubscribing = true;
        this.resubscribe();
      }
      return;
    }
    this.revision.set(frame.revision);
    this.origin.set(frame.origin);
    this.staleFills.set(frame.stale_fills ?? []);
    // A change to Board Setup can change every net's classes, and a net renamed or gone may
    // have no missing connection to tell of it, so the list is read again; otherwise the
    // counts of missing connections follow the board.
    const renamed = frame.nets_renamed ?? [];
    this.followNets(renamed);
    const listChanged = renamed.length + (frame.nets?.length ?? 0) + (frame.nets_removed?.length ?? 0);
    if (frame.setup || listChanged > 0) this.loadNets();
    else this.updateCounts();
    this.refresh();
  }

  /** Reads the layer and footprint lists from the viewer again. */
  refresh(): void {
    this.layers.set(this.viewer.layers());
    const footprints = this.viewer.footprints();
    this.footprints.set(footprints);
    // The selection follows the board: described again where it is now, less the items the
    // board no longer has.
    const selected = get(this.selection);
    if (selected.length > 0) this.setSelection(selected);
    this.invalidate();
  }

  /** Describes the selected items again: the one item's detail, and the panel's rows. */
  private describeSelection(): void {
    const frame = frameJson(get(this.frame));
    const items: PanelItem[] = [];
    for (const id of get(this.selection)) {
      try {
        items.push({
          detail: this.viewer.describe(id, frame),
          props: this.viewer.describe_properties(id, frame),
        });
      } catch {
        // Gone from the board: the next change set drops it.
      }
    }
    this.detail.set(items.length === 1 ? items[0].detail : null);
    this.panel.set(panelRows(items));
  }

  /** Draws the selection through the renderer's emphasis. */
  private showSelection(ids: string[]): void {
    try {
      this.viewer.set_selection(JSON.stringify(ids));
    } catch {
      // An item the replica no longer has: nothing to draw.
    }
  }

  // Choosing a board.

  openBoard(name: string): void {
    const shown = get(this.board);
    if (!this.awaiting && shown !== null) this.previous = shown;
    this.awaiting = true;
    this.requested = name;
    this.announced = 0;
    this.own.clear();
    this.pressed = null;
    this.generation++;
    this.revision.set(0);
    this.endWaits();
    this.board.set(name);
    // KiCad destroys its dialogs with the board.
    this.dialogMemory.boards++;
    this.closeDialog();
    this.closeChoices();
    this.mover?.endPlacing();
    this.measure.leave();
    this.localRatsnest.leave();
    // The local origin is a point on the board left; its frame goes with it.
    this.localOrigin.set(null);
    if (choiceOf(get(this.frame)) === 'local') this.setFrameChoice('page');
    this.pointerPage = null;
    this.cursor.set(null);
    this.highlight.set(null);
    this.nets.set([]);
    this.netIndex.clear();
    this.unconnectedCount.set(null);
    this.staleFills.set([]);
    this.hiddenNets.set(new Set());
    this.openNet.set(null);
    this.onlyUnconnected.set(false);
    this.selection.set([]);
    this.selectionSummary.set(null);
    this.selectionBox.set(null);
    this.detail.set(null);
    this.panel.set([]);
    this.selectedAt.set(null);
    this.showSelection([]);
    this.link.subscribe(name);
  }

  /** Subscribes to the current board again, as after a reconnect. */
  resubscribe(): void {
    const board = get(this.board);
    // Not sent (the connection is down): the next open subscribes again, so no episode is
    // left waiting for a snapshot that won't come.
    if (!board || !this.link.subscribe(board)) this.resubscribing = false;
  }

  // Selection and the view.

  /** Changes the selection by `ids`, as the mode says; items the board lacks are left out. */
  select(ids: string[], mode: SelectMode = 'replace'): void {
    this.selections++;
    this.setSelection(applySelection(get(this.selection), ids, mode));
  }

  /** Selects the zones whose fills are out of date. */
  selectStaleFills(): void {
    this.select(get(this.staleFills));
  }

  /** Makes the selection the items of `ids` the board has, and draws them as selected. */
  private setSelection(ids: string[]): void {
    let got: Connection = { items: [], length_mm: 0 };
    if (ids.length > 0) {
      try {
        got = this.viewer.connection_summary(JSON.stringify(ids));
      } catch (e) {
        console.error('The selection could not be read:', e);
      }
    }
    const { items, length_mm } = got;
    this.selection.set(items);
    this.selectionSummary.set(items.length > 1 ? { count: items.length, length: length_mm } : null);
    this.describeSelection();
    const fp = items.length === 1 ? this.viewer.footprints().find((f) => f.id === items[0]) : undefined;
    this.selectedAt.set(fp ? { x: fp.x, y: fp.y } : null);
    this.showSelection(items);
    this.invalidate();
  }

  /** KiCad's Select Connection (`U`): widens the selection along the copper, to the next
   * junctions, then to the pads, then over everything connected. With nothing connected
   * selected, it starts from the copper under the pointer, as KiCad does, and clears the
   * selection when there is none. The pick list, while open, takes no part. */
  expandConnection(): void {
    if (get(this.pickChoices) !== null) return;
    const selected = get(this.selection);
    if (selected.length > 0) {
      let got: Connection;
      try {
        got = this.viewer.expand_connection(JSON.stringify(selected));
      } catch (e) {
        // The selection holds only items the board has, as each change set prunes it, so this
        // is a fault: say so, and leave the selection as it is.
        console.error('Select Connection failed:', e);
        return;
      }
      if (got.items.length > 0) {
        this.selections++;
        this.setSelection(got.items);
        return;
      }
    }
    const at = this.hoverAt;
    let picked: Connection = { items: [], length_mm: 0 };
    if (at) {
      try {
        picked = this.viewer.select_connection(at.x, at.y);
      } catch (e) {
        console.error('Select Connection failed:', e);
        return;
      }
    }
    if (picked.items.length > 0 || selected.length > 0) this.select(picked.items);
  }

  // The pointer, frames and the local origin.

  /** The pointer moved over the board to a canvas pixel, or left it (null). The cursor keeps
   * the last point the pointer was over, as KiCad's status bar does, so the frame picker can
   * be used with it in view. */
  pointerAt(p: { x: number; y: number } | null): void {
    this.hoverAt = p;
    if (!p) return;
    try {
      const at = this.viewer.cursor(p.x, p.y, '');
      this.pointerPage = { x: at.x, y: at.y };
    } catch {
      this.pointerPage = null;
    }
    this.readCursor();
    this.measure.move(p.x, p.y);
  }

  /** Reads the cursor in the frame: after the pointer moves or the frame changes. */
  private readCursor(): void {
    const p = this.pointerPage;
    const o = get(this.localOrigin);
    if (p && o) {
      const flip = get(this.frame).y_up ? -1 : 1;
      const dx = toNm(p.x - o.x);
      const dy = toNm((p.y - o.y) * flip);
      this.localCursor.set({ dx, dy, dist: Math.hypot(dx, dy) });
    } else {
      this.localCursor.set(null);
    }
    try {
      this.cursor.set(p ? this.viewer.to_frame(p.x, p.y, frameJson(get(this.frame))) : null);
    } catch {
      this.cursor.set(null);
    }
  }

  /** Chooses the frame's origin from the picker, keeping Y up as it is. */
  setFrameChoice(choice: FrameChoice): void {
    const f = get(this.frame);
    this.frame.set(frameFor(choice, f.y_up ?? false, get(this.localOrigin)));
  }

  /** Turns Y up on or off, keeping the origin. */
  setYUp(yUp: boolean): void {
    this.frame.update((f) => ({ ...f, origin: f.origin ?? 'page', y_up: yUp }));
  }

  /** Puts the local origin at a page point; a local frame moves with it. */
  setLocalOrigin(at: Point): void {
    const p = { x: toNm(at.x), y: toNm(at.y) };
    this.localOrigin.set(p);
    this.readCursor();
    const f = get(this.frame);
    if (choiceOf(f) === 'local') this.frame.set(frameFor('local', f.y_up ?? false, p));
  }

  /** Shift went down or up: the measure tool constrains and stops snapping, and Space sets
   * the origin unsnapped. */
  setShift(shift: boolean): void {
    this.shift = shift;
    this.measure.setShift(shift);
  }

  /** Space went down: the local origin goes at the snapped point under the pointer now, as
   * KiCad's Reset Local Coordinates puts it at the cursor position. If the press turns out to
   * pan, `spacePanned` puts the origin back. */
  spacePressed(): void {
    // A press is a new press: a release that never came (window blur) leaves nothing behind.
    this.spaceUndo = null;
    const p = this.hoverAt;
    if (!p) return;
    // KiCad binds only plain Space to the reset; Shift matters only through the measure
    // tool's forced cursor, so the origin goes unsnapped only while measuring.
    const unsnapped = this.shift && get(this.measure.active);
    const at = this.measure.snappedAt(p.x, p.y, unsnapped);
    if (!at) return;
    this.spaceUndo = { previous: get(this.localOrigin) };
    this.setLocalOrigin(at);
    this.invalidate();
  }

  /** Space and a drag panned: this press is the pan's, not the local origin's. */
  spacePanned(): void {
    const undo = this.spaceUndo;
    this.spaceUndo = null;
    if (!undo) return;
    if (undo.previous) {
      this.setLocalOrigin(undo.previous);
    } else {
      this.localOrigin.set(null);
      this.readCursor();
      if (choiceOf(get(this.frame)) === 'local') this.setFrameChoice('page');
    }
    this.invalidate();
  }

  /** The window lost focus: key releases will not arrive, so no key is held. */
  windowBlurred(): void {
    this.spaceUndo = null;
    this.setShift(false);
  }

  /** Space came up: the origin set at its press stays. */
  spaceReleased(): void {
    this.spaceUndo = null;
  }

  // The pick list.

  /** Opens the pick list at a canvas pixel: KiCad's menu when a click leaves several items. */
  offerChoices(
    candidates: Candidates,
    at: { x: number; y: number },
    mode: SelectMode = 'replace',
    then: ((id: string) => void) | null = null,
  ): void {
    this.pickMode = mode;
    this.pickThen = then;
    this.setChoices(candidates.items);
    this.pickMore = candidates.more;
    this.pickHasMore.set(candidates.more.length > 0);
    this.pickAt.set(at);
  }

  /** Highlights a net, or nothing. */
  setHighlight(highlight: { net: string } | null): void {
    this.highlight.set(highlight);
  }

  /** KiCad's Highlight Net key: the net of the copper under the pointer, or failing that of
   * the selected item. Pressed on the net already highlighted it turns the highlight off,
   * and on no net it clears the highlight, as KiCad does. */
  highlightKey(): void {
    const net = this.hoveredNet() ?? this.selectedNet();
    const now = get(this.highlight)?.net;
    this.setHighlight(net === null || net === now ? null : { net });
  }

  /** Clears the net highlight: KiCad's Esc does when nothing is selected. */
  clearHighlight(): void {
    if (get(this.highlight) !== null) this.setHighlight(null);
  }

  /** The net of the first copper item under the pointer, zones last; null for none. */
  private hoveredNet(): string | null {
    const at = this.hoverAt;
    if (!at) return null;
    let hits: HitSummary[];
    try {
      hits = this.viewer.hits(at.x, at.y);
    } catch {
      return null;
    }
    const netOf = (kinds: string[]) => {
      for (const hit of hits) {
        if (!kinds.includes(hit.kind)) continue;
        const net = this.netOfItem(hit.id);
        if (net) return net;
      }
      return null;
    };
    return netOf(HIGHLIGHT_KINDS) ?? netOf(['zone']);
  }

  /** The net of the item selected first. */
  private selectedNet(): string | null {
    const [id] = get(this.selection);
    return id === undefined ? null : this.netOfItem(id);
  }

  private netOfItem(id: string): string | null {
    try {
      return this.viewer.describe(id, '').net || null;
    } catch {
      return null;
    }
  }

  /** A renamed net stays highlighted, hidden and open, as KiCad's keeps its number. */
  private followNets(renamed: [string, string][]): void {
    for (const [from, to] of renamed) {
      if (get(this.highlight)?.net === from) this.highlight.set({ net: to });
      const hidden = get(this.hiddenNets);
      if (hidden.has(from)) {
        this.hiddenNets.set(new Set([...hidden].map((name) => (name === from ? to : name))));
      }
      if (get(this.openNet) === from) this.openNet.set(to);
    }
  }

  /** Reads the board's nets again, and forgets the hidden, open and highlighted nets the
   * board no longer has. */
  private loadNets(): void {
    let nets: NetInfo[];
    try {
      nets = this.viewer.nets(null).nets;
    } catch {
      nets = [];
    }
    this.nets.set(nets);
    this.netIndex = new Map(nets.map((n, i) => [n.name, i]));
    let total: number;
    try {
      // Also forgets the changes the viewer kept: every net was just read.
      total = this.viewer.unconnected_changes().total;
    } catch {
      total = nets.reduce((n, net) => n + net.unconnected, 0);
    }
    this.unconnectedCount.set(total);
    const names = new Set(nets.map((n) => n.name));
    const hidden = get(this.hiddenNets);
    if ([...hidden].some((name) => !names.has(name))) {
      this.hiddenNets.set(new Set([...hidden].filter((name) => names.has(name))));
    }
    const open = get(this.openNet);
    if (open !== null && !names.has(open)) this.openNet.set(null);
    const lit = get(this.highlight);
    if (lit && !names.has(lit.net)) this.highlight.set(null);
  }

  /** After a change set, updates the count and the entries of the nets whose missing
   * connections changed, leaving the rest as they are: listing every net costs a large board
   * frames. A net the list lacks means the set brought nets, and the list is read again. */
  private updateCounts(): void {
    let changes: { total: number; nets: Record<string, number> };
    try {
      changes = this.viewer.unconnected_changes();
    } catch {
      return;
    }
    this.unconnectedCount.set(changes.total);
    const names = Object.keys(changes.nets);
    if (names.length === 0) return;
    if (names.some((name) => !this.netIndex.has(name))) {
      this.loadNets();
      return;
    }
    const next = get(this.nets).slice();
    for (const name of names) {
      const i = this.netIndex.get(name)!;
      // A new entry even when the count is the same: the connections moved, and an open list
      // of them reads them again.
      next[i] = { ...next[i], unconnected: changes.nets[name] };
    }
    this.nets.set(next);
  }

  // Missing connections.

  /** Shows or hides a net's ratsnest lines. A hidden net's connections still count. */
  toggleNetHidden(name: string): void {
    const next = new Set(get(this.hiddenNets));
    if (!next.delete(name)) next.add(name);
    this.hiddenNets.set(next);
  }

  /** Opens the Nets tab on the nets that have missing connections. */
  browseUnconnected(): void {
    this.browserTab.set('nets');
    this.onlyUnconnected.set(true);
    this.browseRequest.update((n) => n + 1);
  }

  /** A net's missing connections, in page mm; none for a net the board lacks. */
  unconnectedOf(net: string): UnconnectedItem[] {
    try {
      return this.viewer.unconnected(net);
    } catch {
      return [];
    }
  }

  /** Fits the view to both ends of a missing connection and highlights its net. The selection
   * stays as it is. */
  goToUnconnected(item: UnconnectedItem): void {
    const { from, to } = item;
    const [x1, y1, x2, y2] = [from.position_mm.x, from.position_mm.y, to.position_mm.x, to.position_mm.y];
    try {
      this.viewer.show_box(x1, y1, x2, y2);
    } catch {
      // A box the viewer refuses: the view stays, and the net is still highlighted.
    }
    if (get(this.highlight)?.net !== item.net) this.setHighlight({ net: item.net });
    this.invalidate();
  }

  /**
   * Searches the board: items whose reference, value or text contains the query, found by
   * `find_items`, and the nets whose names do, by `list_nets`. Footprints and free text only; a footprint's
   * fields are found through it.
   */
  search(query: string): SearchResults {
    const q = query.trim();
    if (!q) return { nets: [], items: [], truncated: false };
    let nets: NetInfo[] = [];
    try {
      nets = this.viewer.nets_matching(q).nets;
    } catch {
      // No net list: the items are still searched.
    }
    let found: FoundItems;
    try {
      found = this.viewer.find(
        JSON.stringify({ text: q, kinds: ['footprint', 'text', 'text_box'], limit: SEARCH_LIMIT }),
        '',
      );
    } catch {
      return { nets, items: [], truncated: false };
    }
    const footprints = get(this.footprints);
    const items = found.items.map((item): SearchItem => {
      const fp = item.kind === 'footprint' ? footprints.find((f) => f.id === item.id) : undefined;
      if (fp) {
        return { id: item.id, kind: item.kind, title: `Footprint ${fp.reference}`, note: fp.value };
      }
      let title = item.kind;
      try {
        title = itemTitle(this.viewer.describe(item.id, ''), footprints);
      } catch {
        // An item gone since the search: listed by its kind.
      }
      return { id: item.id, kind: item.kind, title, note: item.net ?? '' };
    });
    return { nets, items, truncated: found.truncated };
  }

  /** Brightens the entry the user points at, as KiCad's menu does, over the highlight; null
   * for none. */
  previewChoice(id: string | null): void {
    this.drawHighlight(id);
  }

  /** Draws the highlight, with `extra` brightened too. */
  private drawHighlight(extra: string | null): void {
    const h = get(this.highlight);
    const shown: Highlight = {};
    if (extra !== null) shown.ids = [extra];
    if (h) shown.net = h.net;
    try {
      this.viewer.set_highlight(extra !== null || h ? JSON.stringify(shown) : 'null');
    } catch {
      if (extra !== null) {
        // An item went away while the list was open: draw the highlight alone.
        this.drawHighlight(null);
        return;
      }
      // The viewer refused the highlight and still draws the one before it: take it off,
      // so what is drawn is what the store holds.
      try {
        this.viewer.set_highlight('null');
      } catch {
        // Nothing more to do.
      }
      if (h) this.highlight.set(null);
    }
    this.invalidate();
  }

  /** Lists the items the narrowing set aside too. */
  showMoreChoices(): void {
    const shown = get(this.pickChoices);
    if (!shown) return;
    this.setChoices([...shown, ...this.pickMore]);
    this.pickMore = [];
    this.pickHasMore.set(false);
  }

  private setChoices(items: HitSummary[]): void {
    const shown = items.slice(0, PICK_LIMIT);
    this.pickNotes.set(
      shown.map((item) => {
        try {
          return choiceNote(this.viewer.describe(item.id, ''));
        } catch {
          return '';
        }
      }),
    );
    this.pickChoices.set(shown);
  }

  /** Selects an entry of the pick list, or gives it to what asked, and closes the list. */
  choose(id: string): void {
    const then = this.pickThen;
    this.closeChoices();
    if (then) then(id);
    else this.select([id], this.pickMode);
  }

  /** Closes the pick list, leaving the selection as it was. */
  closeChoices(): void {
    if (get(this.pickChoices) === null) return;
    this.pickChoices.set(null);
    this.pickNotes.set([]);
    this.pickAt.set(null);
    this.pickMore = [];
    this.pickThen = null;
    this.pickHasMore.set(false);
    this.previewChoice(null);
  }

  setPreview(x: number, y: number): void {
    this.selectedAt.set({ x, y });
  }

  fit(): void {
    this.viewer.fit();
    this.invalidate();
  }

  setLayerVisible(name: string, visible: boolean): void {
    this.viewer.set_layer_visible(name, visible);
    this.layers.set(this.viewer.layers());
    this.invalidate();
  }

  /** Changes some view options: kept, and shown. A change of the ratsnest's options alone
   * sends only those, and leaves the layers as they are. */
  setViewOptions(patch: Partial<ViewOptions>): void {
    this.viewOptions.set({ ...get(this.viewOptions), ...patch });
    const keys = Object.keys(patch);
    if (keys.length > 0 && keys.every((k) => k === 'ratsnest' || k === 'ratsnestCurved')) {
      saveViewOptions(get(this.viewOptions), this.storage);
      this.viewer.set_view_options(JSON.stringify(ratsnestJson(patch)));
      this.invalidate();
      return;
    }
    this.pushView();
  }

  /** Moves to the next inactive layer view mode: normal, dimmed, hidden. */
  cycleHighContrast(): void {
    this.setViewOptions({ highContrast: nextHighContrast(get(this.viewOptions).highContrast) });
  }

  /** Shows one of KiCad's layer presets. The viewer says what that did to the back view and
   * the active layer: the back preset turns the board over, and a preset without the active
   * layer makes its own first layer the active one. A preset that leaves the viewer with no
   * active layer keeps the saved one, which may be a layer this board lacks. */
  applyPreset(id: PresetId): void {
    this.viewer.apply_preset(id);
    const now = this.viewer.view_options();
    const saved = get(this.viewOptions);
    this.viewOptions.set({
      ...saved,
      fromBack: now.from_back,
      activeLayer: now.active_layer ?? saved.activeLayer,
    });
    this.pushView(false);
  }

  /** Gives the viewer the options. An active layer the board lacks is kept in the options,
   * for a board that has it, and left out for the viewer. */
  private pushView(applyLayers = true): void {
    const options = get(this.viewOptions);
    const names = this.viewer.layers().map((l) => l.name);
    const active =
      options.activeLayer !== null && names.includes(options.activeLayer) ? options.activeLayer : null;
    saveViewOptions(options, this.storage);
    this.viewer.set_view_options(
      JSON.stringify({
        high_contrast: options.highContrast,
        zone_display: options.zoneDisplay,
        from_back: options.fromBack,
        active_layer: active,
        ...ratsnestJson(options),
      }),
    );
    if (applyLayers) {
      for (const key of Object.keys(NET_LAYERS) as (keyof typeof NET_LAYERS)[]) {
        this.viewer.set_layer_visible(NET_LAYERS[key], options[key]);
      }
    }
    this.layers.set(this.viewer.layers());
    this.invalidate();
  }

  // Dialogs.

  openDialog(name: string, props: object = {}): void {
    this.cancelPick();
    this.closeChoices();
    const key = ++this.dialogs;
    this.dialog.set({ name, props: { ...props }, error: '', busy: false, key });
  }

  closeDialog(): void {
    this.cancelPick();
    this.dialog.set(null);
  }

  /** Shows why the dialog's values can't be sent. */
  dialogError(error: string): void {
    this.dialog.update((d) => d && { ...d, error });
  }

  /** The dialog's OK: sends its command, and closes the dialog unless it fails. `ids` are
   * the items the command names, for the message to call by their titles. It expects the
   * revision the user has seen, or for a dialog that holds what it read, the one its `edit`
   * started from (moved past this client's own edits since). `explain` may word a refusal
   * itself, and `stale` says what to show once the page has caught up with a newer board.
   * With `done`, the result goes to it and the dialog stays open; a dialog
   * closed meanwhile doesn't get it. */
  async submitDialog(
    fields: Fields,
    ids: string[],
    edit?: EditStart,
    stale?: () => string | Promise<string>,
    explain?: (error: unknown) => string | null,
    done?: (result: Record<string, unknown>) => void,
  ): Promise<boolean> {
    const open = get(this.dialog);
    if (!open || open.busy) return false;
    this.dialog.set({ ...open, error: '', busy: true });
    const still = () => get(this.dialog)?.key === open.key;
    try {
      const result = await (edit
        ? this.serial(() => this.transmit(fields, this.walkOwn(edit.revision), edit.generation))
        : this.send(fields, true));
      // A dialog that shows what was done stays open for it.
      if (done) {
        const answer = (result ?? {}) as Record<string, unknown>;
        if (still()) {
          this.dialog.update((d) => d && { ...d, busy: false });
          done(answer);
        } else {
          // Cancelled meanwhile: what was left alone is still worth saying.
          const notice = skippedNotice(answer);
          if (notice) this.say(notice);
        }
        return true;
      }
    } catch (e) {
      const behind = edit && stale && still() ? await this.outdated(e, edit) : null;
      // Cancelled while the page caught up, there is no dialog to move to the newer board.
      const error =
        behind === 'caught up' && still()
          ? await stale!()
          : (behind ?? explain?.(e) ?? this.refusal(e, ids).text);
      if (still()) this.dialog.update((d) => d && { ...d, error, busy: false });
      // Cancelled meanwhile: the refusal is still worth saying.
      else this.fail(e, ids);
      return false;
    }
    if (still()) this.closeDialog();
    return true;
  }

  /** Hides the dialog until a click on the board gives what it asked for. */
  startPick(pick: Pick): void {
    this.measure.leave();
    this.localRatsnest.end();
    this.picking.set(pick);
  }

  /** Gives up a pick: the dialog comes back as it was. */
  cancelPick(): void {
    if (get(this.picking) === null) return;
    this.closeChoices();
    this.picking.set(null);
  }

  // Commands.

  /** The revision a conditional command sent now should expect. */
  expectedRevision(): number {
    return Math.max(get(this.revision), this.announced);
  }

  /** Waits for the board to reach the newest announced revision, for a short time. */
  private settle(): Promise<void> {
    if (get(this.revision) >= this.announced) return Promise.resolve();
    return new Promise((resolve) => {
      let timer: ReturnType<typeof setTimeout>;
      const stop = this.revision.subscribe((r) => {
        if (r >= this.announced) done();
      });
      function done() {
        clearTimeout(timer);
        // `stop` is not assigned yet when the first call comes from subscribe itself.
        queueMicrotask(() => stop());
        resolve();
      }
      timer = setTimeout(done, SETTLE_MS);
    });
  }

  /** Runs conditional commands one at a time, each after the previous result and its change. */
  private serial<T>(run: () => Promise<T>): Promise<T> {
    const next = this.tail.then(run, run);
    this.tail = next.catch(() => undefined);
    return next;
  }

  /** Sends a command to the open board. A conditional one expects the revision the user
   * has seen, or `expected` when the caller fixed it earlier (a drag fixes it at the press). */
  private send(fields: Fields, conditional: boolean, expected?: number): Promise<unknown> {
    // The generation at issue time: a command that waits in the queue across a board switch
    // is still the old board's.
    const generation = this.generation;
    if (conditional && expected === undefined) {
      return this.serial(async () => {
        await this.settle();
        return this.transmit(fields, this.expectedRevision(), generation);
      });
    }
    return this.transmit(fields, conditional ? expected : undefined);
  }

  private async transmit(
    fields: Fields,
    expected: number | undefined,
    generation = this.generation,
  ): Promise<unknown> {
    // Queued before a board switch or a new snapshot: sending it now would apply the old
    // board's command to the one shown.
    if (generation !== this.generation) {
      // A CommandError, so `fail` shows the message alone.
      return Promise.reject(
        new CommandError({
          code: 'invalid_argument',
          message: 'The board changed before the command was sent.',
        }),
      );
    }
    const envelope: Record<string, unknown> = { board: get(this.board) ?? undefined };
    if (expected !== undefined) envelope.expected_revision = expected;
    const result = await this.link.command({ ...envelope, ...fields } as Envelope);
    const revision = (result as { revision?: unknown } | null)?.revision;
    // A result for a board the store has since left, or replaced by a snapshot, counts
    // revisions the current board doesn't share.
    if (typeof revision === 'number' && generation === this.generation) {
      this.announced = Math.max(this.announced, revision);
      if (expected !== undefined) this.own.set(revision, expected);
      this.pruneOwn();
    }
    return result;
  }

  /** Forgets the revisions no drop or edit can still walk to: a drag pressed later expects at least
   * the newest announced revision, so only a drag pressed or dropping now needs older ones. */
  private pruneOwn(): void {
    let floor = this.announced;
    if (this.pressed !== null) floor = Math.min(floor, this.pressed);
    for (const r of this.walking.keys()) floor = Math.min(floor, r);
    for (const r of this.own.keys()) if (r <= floor) this.own.delete(r);
  }

  /** The revision a drag pressed now expects, held so the revisions this client makes during
   * the drag stay known until its drop (see `revisionAfterOwn`). */
  pressRevision(): number {
    const revision = this.expectedRevision();
    this.pressed = revision;
    return revision;
  }

  /** The revision a drag pressed at `revision` can expect at its drop: moved past each
   * revision this client's own commands made straight from it (R during the drag), once the
   * commands queued now have their results. A change by anyone else in between keeps it, so
   * the drop conflicts as it should. */
  async revisionAfterOwn(revision: number): Promise<number> {
    if (this.pressed === revision) this.pressed = null;
    this.hold(revision);
    try {
      await this.tail;
      return this.walkOwn(revision);
    } finally {
      this.release(revision);
    }
  }

  /** The last revision this client's own commands made straight from `revision`. */
  private walkOwn(revision: number): number {
    let r = revision;
    while (this.own.get(r + 1) === r) r++;
    return r;
  }

  /** Keeps the revisions made from `revision` on known until it is released. */
  private hold(revision: number): void {
    this.walking.set(revision, (this.walking.get(revision) ?? 0) + 1);
  }

  private release(revision: number): void {
    const left = (this.walking.get(revision) ?? 1) - 1;
    if (left > 0) this.walking.set(revision, left);
    else this.walking.delete(revision);
  }

  // The Properties panel.

  /** A field of the panel started to be typed in: what its value will be sent on. Each call
   * is paired with `endEdit`. */
  startEdit(): EditStart {
    const revision = this.expectedRevision();
    this.hold(revision);
    return { revision, frame: get(this.frame), generation: this.generation };
  }

  endEdit(edit: EditStart): void {
    this.release(edit.revision);
  }

  /** For a command refused because the board moved on from `edit`: `'caught up'` once this
   * page shows the newer board, or what to say while it doesn't. Null for any other refusal. */
  private async outdated(error: unknown, edit: EditStart): Promise<string | null> {
    const refused = error instanceof CommandError ? error.error : null;
    const reloaded = edit.generation !== this.generation;
    if (!reloaded && refused?.code !== 'revision_mismatch') return null;
    if (!reloaded) this.announced = Math.max(this.announced, refused?.current_revision ?? 0);
    await this.settle();
    if (get(this.revision) >= this.announced) return 'caught up';
    return 'The board changed while you were editing, and this page has not caught up yet. Press OK again in a moment.';
  }

  /** Sets properties of the items with one `set_properties`, on the revision the user has
   * seen or, for a typed value, the one its `edit` started from (moved past this client's own
   * edits since). A pad's position moves its footprint, as KiCad's panel does. False, with the
   * server's reason shown, when it is refused. */
  async setProperties(
    ids: string[],
    properties: Record<string, unknown>,
    { edit, createNets = false }: { edit?: EditStart; createNets?: boolean } = {},
  ): Promise<boolean> {
    const frame = edit?.frame ?? get(this.frame);
    const generation = edit?.generation ?? this.generation;
    let named = ids;
    try {
      await this.serial(async () => {
        // The positions a pad's move is worked out from are the board's once it has caught up.
        await this.settle();
        const fields: Fields = { command: 'set_properties', ids, properties };
        if (createNets) fields.create_nets = true;
        const commands = this.asPanelMoves(ids, properties, frame) ?? [fields];
        if (commands.length === 0) return;
        named = [...ids, ...commands.flatMap((c) => c.ids as string[])];
        const one = commands.length === 1 ? commands[0] : { command: 'batch' as const, commands };
        const expected = edit ? this.walkOwn(edit.revision) : this.expectedRevision();
        await this.transmit({ ...one, frame }, expected, generation);
      });
      return true;
    } catch (e) {
      this.fail(e, [...new Set(named)]);
      return false;
    }
  }

  /** The commands of a change of position that takes a pad, or null for any other change. */
  private asPanelMoves(
    ids: string[],
    properties: Record<string, unknown>,
    frame: Frame,
  ): Fields[] | null {
    const [name, ...rest] = Object.keys(properties);
    const value = properties[name];
    if (rest.length > 0 || (name !== 'Position X' && name !== 'Position Y')) return null;
    if (typeof value !== 'number') return null;
    const items: Placed[] = [];
    for (const id of ids) {
      let detail: Described;
      try {
        detail = this.viewer.describe(id, frameJson(frame));
      } catch {
        // Gone from the board: the command names it, and the server refuses.
        return null;
      }
      const at = (axis: string) => Number(detail.properties?.find((p) => p.name === axis)?.value);
      items.push({
        id,
        footprint: detail.owner ?? null,
        pad: detail.kind === 'pad',
        x: at('Position X'),
        y: at('Position Y'),
      });
    }
    return items.some((item) => item.pad) ? positionCommands(items, name, value) : null;
  }

  /** What a move of the selection moves: a pad of a footprint stands for its footprint, and
   * each item comes once. */
  moveTargets(): string[] {
    const ids = get(this.selection).map((id) => footprintOf(this.viewer, id) ?? id);
    return [...new Set(ids)];
  }

  /** Moves the selected items, or those given, by `(dx, dy)` mm, as one undo step. */
  moveSelection(
    dx: number,
    dy: number,
    expected?: number,
    ids: string[] = this.moveTargets(),
  ): Promise<unknown> {
    return this.send({ command: 'move_items', ids, dx, dy }, true, expected);
  }

  /** The drop of a move: the turns and flips made during it, in order, then the move, as one
   * undo step. */
  commitMove(
    ids: string[],
    turns: Turn[],
    dx: number,
    dy: number,
    expected: number,
  ): Promise<unknown> {
    if (turns.length === 0) return this.moveSelection(dx, dy, expected, ids);
    const point = ([x, y]: [number, number]) => ({ x, y });
    const commands: Fields[] = turns.map((turn) =>
      'flip' in turn
        ? { command: 'flip_items', ids, about: point(turn.flip.about) }
        : { command: 'rotate_items', ids, angle: turn.rotate.degrees, about: point(turn.rotate.about) },
    );
    if (dx !== 0 || dy !== 0) commands.push({ command: 'move_items', ids, dx, dy });
    return this.send({ command: 'batch', commands }, true, expected);
  }

  /** Runs an action and shows its failure, so a key or button never throws. */
  private async attempt(run: () => Promise<unknown>): Promise<boolean> {
    try {
      await run();
      return true;
    } catch (e) {
      this.fail(e);
      return false;
    }
  }

  undo(): Promise<boolean> {
    return this.attempt(() => this.send({ command: 'undo' }, false));
  }

  redo(): Promise<boolean> {
    return this.attempt(() => this.send({ command: 'redo' }, false));
  }

  /** Sends an edit of the board, on the revision the user has seen, after any edit before it.
   * Null, with the reason shown, when it is refused. */
  async edit(fields: Fields): Promise<Record<string, unknown> | null> {
    try {
      return ((await this.send(fields, true)) ?? {}) as Record<string, unknown>;
    } catch (e) {
      this.fail(e, fields.ids as string[] | undefined);
      return null;
    }
  }

  /** Sends a command that changes nothing, once the edits before it are answered. Null, with
   * the reason shown, when it fails. */
  async read(fields: Fields): Promise<Record<string, unknown> | null> {
    try {
      const answer = await this.serial(() => this.transmit(fields, undefined));
      return (answer ?? {}) as Record<string, unknown>;
    } catch (e) {
      this.fail(e, fields.ids as string[] | undefined);
      return null;
    }
  }

  /** A command that reads, for a caller that shows its own refusals: it rejects with them. */
  async ask(fields: Fields): Promise<Record<string, unknown>> {
    const answer = await this.serial(() => this.transmit(fields, undefined));
    return (answer ?? {}) as Record<string, unknown>;
  }

  /** Waits, for a short time, for the board to show what the edits so far changed. */
  settled(): Promise<void> {
    return this.settle();
  }

  /** As `edit`, then waits for the board to show the edit, for a caller that selects what it
   * made. `shown` is false when selecting would be wrong: the board never showed it, a move
   * started meanwhile and holds the selection, or the selection was chosen meanwhile and is
   * left as it is. Null when the edit is refused. */
  async editThenShow(
    fields: Fields,
  ): Promise<{ result: Record<string, unknown>; shown: boolean } | null> {
    // Read before the edit: the board can be switched while it is on its way.
    const generation = this.generation;
    const selections = this.selections;
    const result = await this.edit(fields);
    if (result === null) return null;
    const shown =
      (await this.shows(result.revision, generation)) &&
      !this.mover?.moving() &&
      selections === this.selections;
    return { result, shown };
  }

  /** What ends each `shows` wait still open when a snapshot or another board replaces it. */
  private readonly waits = new Set<() => void>();

  private endWaits(): void {
    for (const end of [...this.waits]) end();
  }

  /** Waits for the board to show the revision a command of this board made. False if another
   * board or snapshot takes its place first, or, saying so, if the change never arrives. */
  private shows(revision: unknown, generation: number): Promise<boolean> {
    if (typeof revision !== 'number') return Promise.resolve(true);
    return new Promise((resolve) => {
      let done = false;
      let timer: ReturnType<typeof setTimeout> | undefined;
      let stop: (() => void) | undefined;
      const finish = (shown: boolean) => {
        done = true;
        clearTimeout(timer);
        stop?.();
        this.waits.delete(replaced);
        resolve(shown);
      };
      // A snapshot at the revision the page already shows leaves the store unchanged, so
      // `subscribe` says nothing: the snapshot ends the wait itself.
      const replaced = () => finish(false);
      stop = this.revision.subscribe((now) => {
        if (done) return;
        // A snapshot of the same board that has the revision shows it too.
        if (now >= revision) finish(true);
        else if (generation !== this.generation) finish(false);
      });
      // The first call comes from `subscribe` itself, before `stop` is set.
      if (done) return stop();
      this.waits.add(replaced);
      timer = setTimeout(() => {
        this.say('The change hasn’t reached this page, so the selection is as it was.');
        finish(false);
      }, SHOW_LIMIT_MS);
    });
  }

  /** Undoes, if the board is still at `revision`: takes back the edit that made it. */
  undoAt(revision: number): Promise<boolean> {
    return this.attempt(() => this.send({ command: 'undo' }, true, revision));
  }

  /** What an item is called, such as `Footprint U1`; its ID once it is gone. */
  private titleOf(id: string): string {
    try {
      return itemTitle(this.viewer.describe(id, ''), this.viewer.footprints());
    } catch {
      return id;
    }
  }

  /** A refusal with each item the edit named by ID given by its title. */
  private named(error: unknown, ids: string[]): unknown {
    if (!(error instanceof CommandError)) return error;
    let { message } = error.error;
    for (const id of ids) {
      // Whole words only: an ID is never part of one.
      const literal = id.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      const whole = new RegExp(`(?<![\\w-])${literal}(?![\\w-])`, 'g');
      if (message.search(whole) >= 0) {
        const title = this.titleOf(id);
        message = message.replace(whole, () => title);
      }
    }
    return new CommandError({ ...error.error, message });
  }

  async save(force: boolean): Promise<boolean> {
    const ok = await this.attempt(() => this.send({ command: 'save', force }, false));
    if (ok) {
      this.conflict.set(false);
      this.say('Saved.');
    }
    return ok;
  }

  /** Takes the file on disk and drops the unsaved edits. */
  reload(): void {
    const board = get(this.board);
    if (board) this.link.reload(board);
  }

  // Notices.

  say(text: string, sticky = false): void {
    if (this.noticeTimer) clearTimeout(this.noticeTimer);
    this.notice.set({ text, sticky });
    this.noticeTimer = sticky ? null : setTimeout(() => this.notice.set(null), NOTICE_MS);
  }

  dismiss(): void {
    if (this.noticeTimer) clearTimeout(this.noticeTimer);
    this.notice.set(null);
  }

  /** Shows why a command failed. */
  fail(error: unknown, ids: string[] = []): void {
    const { text, sticky } = this.refusal(error, ids);
    this.say(text, sticky);
  }

  /** What to tell the user about a refused command. */
  private refusal(error: unknown, ids: string[]): Notice {
    error = this.named(error, ids);
    if (!(error instanceof CommandError)) return { text: String(error), sticky: false };
    const { code, message, current_revision } = error.error;
    if (code === 'revision_mismatch') {
      const now = current_revision == null ? '' : ` It is at revision ${current_revision} now.`;
      return { text: `The board changed while you were editing.${now} Try again.`, sticky: false };
    }
    return { text: message, sticky: code === 'save_conflict' || code === 'lossy_save' };
  }
}
