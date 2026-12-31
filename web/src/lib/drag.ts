// Ported from KiCad: pcbnew/tools/pcb_selection_tool.cpp (Main: a drag from empty board, from a zone's fill or with a modifier draws a box; selectPoint and DragSelectionArea; RequestSelection's hover selection for a move with nothing selected; Main: a double click opens the properties), pcbnew/tools/edit_tool_move_fct.cpp (doMoveSelection: what a move takes, the anchor it follows the pointer by, turns and flips while moving, the click that drops it, and the locked items it leaves), pcbnew/tools/edit_tool.cpp (Rotate and Flip during a move), pcbnew/tools/pcb_control.cpp (PCB_CONTROL::Paste and placeBoardItems: what is pasted follows the pointer until a click), pcbnew/tools/board_editor_control.cpp (PlaceFootprint: the click that places, the click that opens the chooser, Esc and Undo, and what another tool ends) @ 97647cd
// Deliberate differences: a drag moves the selection when the press is on one of its items, not anywhere in its bounding box, and a drag on an item outside the selection moves that item, where KiCad draws a box. A drag of tracks and vias moves them, where KiCad's drag starts the router. A footprint's field or drawing named on its own isn't drawn under the pointer and is refused at the drop, where KiCad moves it inside its footprint. There is no grid, so the pointer isn't snapped to one, and it isn't snapped to other items' anchors. There is no Override locks. A library footprint under the pointer is drawn as its file has it, without what Board Setup's footprint defaults would change. What is pasted is drawn from the clipboard's text and reaches the board at the click, with no ratsnest lines before it; Esc leaves nothing to take back. With Ctrl+Shift, the items not selected are left out after the narrowing, where KiCad leaves them out before it.
// SPDX-License-Identifier: GPL-3.0-or-later
// Pointer handling for the board: select any item, by click or by box, move any selection by
// drag or with the move tool (a pad of a footprint moves its footprint, as KiCad promotes it),
// place what is pasted and library footprints, pan and zoom.
import { get } from 'svelte/store';

import { openItemDialog } from './actions';
import { footprintOf, isCrossing, LOCKED, type Candidates, type HitSummary, type SelectMode } from './selection';
import type { BoardStore, Mover, PasteOptions, LibraryChoice, Pick, Turn, ViewerLike } from './stores';

/** Pixels the pointer must travel before a press becomes a drag. */
const DRAG_THRESHOLD = 3;
/** How near an anchor a picked point snaps to it, in CSS pixels. */
const SNAP_PIXELS = 25;

export interface PressEvent {
  x: number;
  y: number;
  button: number;
  space: boolean;
  /** What the modifiers held do to the selection; `replace` when left out. */
  mode?: SelectMode;
}

type Pixel = { x: number; y: number };

type Mode =
  | { kind: 'idle' }
  | { kind: 'pan'; x: number; y: number }
  | {
      kind: 'item';
      /** What a click here selects. */
      candidates: Candidates;
      /** The item the press was on when it was already selected: a drag moves the selection. */
      onSelection: string | null;
      startPx: Pixel;
      dragging: boolean;
      /** The revision the user saw at the press; the move is conditional on it. */
      revision: number;
    }
  /** A press whose drag draws a selection box. */
  | {
      kind: 'box';
      candidates: Candidates;
      mode: SelectMode;
      /** The board point under the press, in mm. */
      start: { x: number; y: number };
      startPx: { x: number; y: number };
      dragging: boolean;
    }
  /** A press with the measure tool on: a drag from it ends the ruler where it is let go. */
  | { kind: 'measure'; startPx: { x: number; y: number }; dragging: boolean }
  /** A press with the local ratsnest tool on: a release without a drag is its click. */
  | { kind: 'localRatsnest'; startPx: { x: number; y: number }; dragging: boolean };

/** What a paste or a placed footprint holds until a click puts it on the board. */
interface Pasting {
  what:
    | { text: string; options: PasteOptions }
    | { library: string; name: string };
  /** Degrees counter-clockwise about the copy's origin, made before the flip. */
  angle: number;
  flip: boolean;
  /** How far the copy's origin is from the pointer, in mm: nothing until a turn or a flip
   * about another point moves it. */
  shift: { x: number; y: number };
  /** The board point under the pointer, in page mm; null until it is over the board. */
  at: { x: number; y: number } | null;
}

/** Where the copy's origin is, in mm: what the ghost is drawn at and what a click sends. */
function spotOf(p: Pasting): { x: number; y: number } | null {
  return p.at && { x: round(p.at.x + p.shift.x), y: round(p.at.y + p.shift.y) };
}

/** A point turned counter-clockwise on screen, with Y down, about the origin. */
function turned(p: { x: number; y: number }, degrees: number): { x: number; y: number } {
  const a = (degrees * Math.PI) / 180;
  return {
    x: p.x * Math.cos(a) + p.y * Math.sin(a),
    y: p.y * Math.cos(a) - p.x * Math.sin(a),
  };
}

/** Rounds to 0.001 mm (a micrometre), which is finer than any grid and drops float noise. */
const round = (v: number) => Math.round(v * 1000) / 1000;

/** Items being moved, by a drag or by the move tool. */
interface Moving {
  ids: string[];
  /** The anchor they were picked up by, in page mm, where the board has them. */
  origin: { x: number; y: number };
  /** The revision the move is conditional on. */
  revision: number;
  /** The turns and flips made so far, in order, about `origin`. */
  turns: Turn[];
  /** How far the anchor is from `origin`, in mm: the pointer is at the anchor. */
  delta: { x: number; y: number };
  /** The item dragged from outside the selection, which the drop selects; a move abandoned
   * leaves the selection as it was, as KiCad's does. */
  select: HitSummary | null;
  /** Picked from under the pointer with nothing selected: it is selected only while it moves,
   * as KiCad's hover selection is. */
  hover: boolean;
  /** Runs when the user gives the move up. */
  abandoned?: () => void;
  /** Where the board has the lone selected footprint, read once: the list of footprints is
   * too big to read on every pointer move. */
  mark?: { id: string; x: number; y: number };
}

export class PointerController implements Mover {
  private mode: Mode = { kind: 'idle' };
  private held: Moving | null = null;
  private pasting: Pasting | null = null;
  /** Whether KiCad's Place Footprint tool is on. It holds a footprint in `pasting`, or nothing,
   * and then a click opens the chooser. */
  private placing = false;
  /** Where the pointer last was, in canvas pixels. */
  private last: Pixel | null = null;
  private readonly unsubscribe: (() => void)[];

  constructor(
    private readonly viewer: ViewerLike,
    private readonly store: BoardStore,
  ) {
    store.mover = this;
    // A change set for the moved items (an agent's edit) ends their preview in the viewer; the
    // move draws it again from the board as it now is.
    this.unsubscribe = [
      store.revision.subscribe(() => this.boardChanged()),
      // Another tool starting ends the placing one. The move tool doesn't: KiCad comes back
      // to Place Footprint after it.
      store.measure.active.subscribe((on) => on && this.endPlacing()),
      store.localRatsnest.active.subscribe((on) => on && this.endPlacing()),
    ];
  }

  /** Stops following the board. */
  dispose(): void {
    this.endPlacing();
    this.store.selectionBox.set(null);
    if (this.store.mover === this) this.store.mover = null;
    for (const stop of this.unsubscribe) stop();
  }

  down(e: PressEvent): void {
    // A press with the pick list open closes it, as a press outside a menu does; a left
    // press does nothing else, so the click doesn't also select.
    const choosing = get(this.store.pickChoices) !== null;
    if (choosing) this.store.closeChoices();
    if (e.button === 1 || (e.button === 0 && e.space)) {
      // Space held for this pan doesn't also set the local origin when it comes up.
      if (e.space) this.store.spacePanned();
      this.mode = { kind: 'pan', x: e.x, y: e.y };
      return;
    }
    if (e.button !== 0) return;
    this.last = { x: e.x, y: e.y };
    // A dialog's pick takes the click: nothing is selected or dragged.
    const pick = get(this.store.picking);
    if (pick) {
      this.mode = { kind: 'idle' };
      if (!choosing) this.pick(pick, e);
      return;
    }
    // A click puts down what is pasted, and does nothing else.
    if (this.pasting) {
      this.mode = { kind: 'idle' };
      void ('text' in this.pasting.what ? this.dropPaste(e) : this.placeOne(e));
      return;
    }
    // A click drops what the move tool holds, and does nothing else.
    if (this.held) {
      this.mode = { kind: 'idle' };
      this.drop(e);
      return;
    }
    if (get(this.store.measure.active)) {
      // The tool takes the click, as KiCad's does: nothing is selected or dragged.
      this.store.measure.click(e.x, e.y);
      this.mode = { kind: 'measure', startPx: { x: e.x, y: e.y }, dragging: false };
      return;
    }
    if (get(this.store.localRatsnest.active)) {
      // The tool takes the click too, at the release, as KiCad's picker does.
      this.mode = { kind: 'localRatsnest', startPx: { x: e.x, y: e.y }, dragging: false };
      return;
    }
    if (choosing) {
      this.mode = { kind: 'idle' };
      return;
    }
    // KiCad's Place Footprint with nothing held: a click picks the next footprint.
    if (this.placing) {
      this.mode = { kind: 'idle' };
      this.store.openDialog('footprintChooser');
      return;
    }
    const mode = e.mode ?? 'replace';
    const candidates = this.viewer.selection_candidates(e.x, e.y);
    const startPx = { x: e.x, y: e.y };
    // A drag that starts on the selection moves it, without choosing again. With a modifier,
    // every drag draws a box, as KiCad's does.
    const onSelection = mode === 'replace' ? this.selectedUnder(e, candidates) : null;
    const empty = candidates.items.every((c) => c.fill);
    if (mode !== 'replace' || (onSelection === null && empty)) {
      const start = this.toMm(e.x, e.y);
      this.mode = { kind: 'box', candidates, mode, start, startPx, dragging: false };
      return;
    }
    this.mode = {
      kind: 'item',
      candidates,
      onSelection,
      startPx,
      dragging: false,
      revision: this.store.pressRevision(),
    };
  }

  /** KiCad's double click: the properties of the one item its clicks selected. A tool that
   * takes clicks, a move and a modifier keep it from opening. */
  doubleClick(e: { button: number; mode?: SelectMode }): void {
    if (e.button !== 0 || (e.mode ?? 'replace') !== 'replace' || this.moving() || this.placing) return;
    if (get(this.store.picking) || get(this.store.dialog)) return;
    if (get(this.store.measure.active) || get(this.store.localRatsnest.active)) return;
    const [id, ...more] = get(this.store.selection);
    if (id !== undefined && more.length === 0) openItemDialog(this.store, id);
  }

  /** What a click gives a dialog that asked for an item or a point. A point snaps to an
   * anchor near it, as KiCad's picker does. */
  private pick(pick: Pick, at: Pixel): void {
    if (pick.kind === 'point') {
      const snapped = this.viewer.snap(at.x, at.y, SNAP_PIXELS * this.store.pixelRatio);
      const { x, y } = snapped ?? this.toMm(at.x, at.y);
      this.store.picking.set(null);
      pick.done({ x, y });
      return;
    }
    const give = (id: string) => {
      this.store.picking.set(null);
      pick.done(id);
    };
    const { items, more } = this.viewer.selection_candidates(at.x, at.y);
    if (items.length > 1) this.store.offerChoices({ items, more }, at, 'replace', give);
    else if (items.length === 1) give(items[0].id);
  }

  /** The selected item the press is on, if any. */
  private selectedUnder(e: { x: number; y: number }, candidates: Candidates): string | null {
    const selected = new Set(get(this.store.selection));
    if (selected.size === 0) return null;
    // A group is never a hit itself, only the promotion of one: the press is on a selected
    // group when the click here would pick it again.
    const hit =
      this.viewer.hits(e.x, e.y).find((h) => selected.has(h.id)) ??
      candidates.items.find((c) => c.kind === 'group' && selected.has(c.id));
    return hit?.id ?? null;
  }

  private exists(id: string): boolean {
    try {
      this.viewer.describe(id, '');
      return true;
    } catch {
      return false;
    }
  }

  /** Whether items are being moved, by a drag or the move tool, pasted or placed. */
  moving(): boolean {
    return this.held !== null || this.pasting !== null;
  }

  pointer(): Pixel | null {
    return this.store.hoverAt ?? this.last;
  }

  /** KiCad's Move: the selection follows the pointer from the anchor of it nearest the
   * pointer, until a click drops it. With nothing selected it takes what is under the pointer,
   * asking where a click would; with nothing there, or a button held, it does nothing. */
  startMoveTool(abandoned?: () => void): void {
    // KiCad's Place Footprint drops what it holds for the move tool.
    const fromLibrary = this.pasting !== null && 'library' in this.pasting.what;
    if (fromLibrary && (this.mode.kind === 'idle' || this.mode.kind === 'pan')) this.endPaste();
    if (!this.free()) return;
    const at = this.store.hoverAt ?? this.last;
    if (!at) return;
    const ids = this.store.moveTargets();
    const found = ids.length === 0 ? this.viewer.move_candidates(at.x, at.y) : null;
    if (found?.items.length === 0) return;
    this.store.closeChoices();
    this.store.measure.leave();
    this.store.localRatsnest.end();
    const revision = this.store.pressRevision();
    if (!found) {
      if (this.pickUp(ids, at, revision)) {
        this.held!.abandoned = abandoned;
        this.follow(at);
      }
    } else if (found.items.length === 1) this.moveHovered(found.items[0].id, at, revision);
    else this.store.offerChoices(found, at, 'replace', (id) => this.moveHovered(id, at, revision));
  }

  private free(): boolean {
    return !this.moving() && (this.mode.kind === 'idle' || this.mode.kind === 'pan');
  }

  /** KiCad's Paste: the items follow the pointer from the copy's origin. The selection is
   * cleared, as KiCad's paste clears it. */
  startPaste(text: string, options: PasteOptions): boolean {
    return this.hold({ text, options }, () => this.viewer.show_ghost(text));
  }

  /** KiCad's Place Footprint, started: the tool is on with nothing held, and other tools are
   * off. False while something is moving. */
  placeTool(): boolean {
    if (!this.free()) return false;
    this.store.measure.leave();
    this.store.localRatsnest.end();
    this.store.select([]);
    this.placing = true;
    return true;
  }

  /** The footprint the chooser gave follows the pointer by its anchor. */
  startPlacing({ library, name, sexpr }: LibraryChoice): boolean {
    const held = this.hold({ library, name }, () => this.viewer.show_footprint_ghost(sexpr));
    if (held) this.placing = true;
    return held;
  }

  endPlacing(): void {
    this.placing = false;
    this.endPaste();
  }

  private hold(what: Pasting['what'], show: () => unknown): boolean {
    if (!this.free()) return false;
    try {
      show();
    } catch (e) {
      this.store.say(String(e));
      return false;
    }
    this.store.closeChoices();
    this.store.measure.leave();
    this.store.localRatsnest.end();
    this.store.select([]);
    this.pasting = { what, angle: 0, flip: false, shift: { x: 0, y: 0 }, at: null };
    const at = this.pointer();
    if (at) this.place(at);
    this.store.invalidate();
    return true;
  }

  /** Drops what is being pasted or placed, if anything is. The placing tool stays on. */
  private endPaste(): void {
    if (!this.pasting) return;
    this.pasting = null;
    this.viewer.end_ghost();
    this.store.invalidate();
  }

  /** Draws what is pasted with the pointer at a pixel. */
  private place(at: Pixel): void {
    if (!this.pasting) return;
    this.pasting.at = this.toMm(at.x, at.y);
    this.drawPaste();
  }

  private drawPaste(): boolean {
    const p = this.pasting;
    const spot = p && spotOf(p);
    if (!p || !spot) return true;
    try {
      this.viewer.move_ghost(spot.x, spot.y, p.angle, p.flip);
    } catch {
      return false;
    }
    this.store.invalidate();
    return true;
  }

  /** Places the footprint where the pointer is, and holds nothing, as KiCad's click does. */
  private async placeOne(at: Pixel): Promise<void> {
    this.place(at);
    const p = this.pasting;
    const spot = p && spotOf(p);
    if (!p || !spot || !('library' in p.what)) return;
    this.endPaste();
    await this.store.edit({
      command: 'place_footprint',
      ...p.what,
      ...spot,
      ...(p.angle !== 0 ? { angle: p.angle } : {}),
      ...(p.flip ? { side: 'back' } : {}),
    });
  }

  /** Sends the paste where the pointer is, and selects what it adds, as KiCad leaves it. */
  private async dropPaste(at: Pixel): Promise<void> {
    this.place(at);
    const p = this.pasting;
    const spot = p && spotOf(p);
    if (!p || !spot || !('text' in p.what)) return;
    const { text, options } = p.what;
    this.endPaste();
    const generation = this.store.boardGeneration();
    const result = await this.store.edit({
      command: 'paste',
      text,
      ...spot,
      references: options.references,
      ...(options.clearNets ? { clear_nets: true } : {}),
      ...(p.angle !== 0 ? { angle: p.angle } : {}),
      ...(p.flip ? { flip: true } : {}),
    });
    if (result === null) return;
    if (!(await this.store.shows(result.revision, generation))) return;
    if (!this.moving()) this.store.select((result.added as string[] | undefined) ?? []);
  }

  /** Picks up what was under the pointer, at `at`, with nothing selected. */
  private moveHovered(id: string, at: Pixel, revision: number): void {
    const target = footprintOf(this.viewer, id) ?? id;
    if (!this.free() || !this.pickUp([target], at, revision)) return;
    this.held!.hover = true;
    this.store.select([target]);
    this.follow(this.store.hoverAt ?? at);
  }

  /** Picks the items up by their anchor nearest a pixel. False, saying why, when a lock keeps
   * them where they are, as KiCad's move leaves a locked selection alone. */
  private pickUp(ids: string[], at: Pixel, revision: number, select: HitSummary | null = null): boolean {
    const json = JSON.stringify(ids);
    let origin: ArrayLike<number>;
    try {
      if (this.viewer.holds_locked(json)) {
        // KiCad has selected what was pressed before its move refuses it.
        if (select) this.selectDragged(select);
        this.store.say(LOCKED);
        return false;
      }
      origin = this.viewer.drag_origin(json, at.x, at.y);
    } catch {
      // An item went away since the press.
      return false;
    }
    this.held = {
      ids,
      origin: { x: origin[0], y: origin[1] },
      revision,
      turns: [],
      delta: { x: 0, y: 0 },
      select,
      hover: false,
    };
    return true;
  }

  private selectDragged(item: HitSummary): void {
    if (!get(this.store.selection).includes(item.id)) {
      this.store.select([item.id]);
    }
  }

  /** A drag passes the threshold: it moves the selection when the press is on it, else the one
   * item a click there selects, and nothing where a click would ask. */
  private startDrag(m: Extract<Mode, { kind: 'item' }>): void {
    if (m.onSelection !== null) {
      this.pickUp(this.store.moveTargets(), m.startPx, m.revision);
    } else if (m.candidates.items.length === 1) {
      const [single] = m.candidates.items;
      const id = footprintOf(this.viewer, single.id) ?? single.id;
      this.pickUp([id], m.startPx, m.revision, single);
    }
  }

  /** Moves what is held so that the anchor it was picked up by is under the pointer. */
  private follow(at: Pixel): void {
    const held = this.held;
    if (!held) return;
    const p = this.toMm(at.x, at.y);
    held.delta = { x: round(p.x - held.origin.x), y: round(p.y - held.origin.y) };
    if (!this.draw()) this.lost();
  }

  /** Draws what is held where it is now, over the board as it is. The viewer expands a group
   * as the commands do, so the preview is what the drop commits. False when it can't. */
  private draw(): boolean {
    const held = this.held;
    if (!held) return true;
    const { delta, turns } = held;
    const ids = JSON.stringify(held.ids);
    try {
      if (turns.length === 0) this.viewer.preview_items(ids, delta.x, delta.y);
      else {
        this.viewer.preview_turned(ids, JSON.stringify(turns), delta.x, delta.y);
      }
    } catch {
      // The viewer can't draw a footprint's child apart from it. The move goes on undrawn,
      // and the server answers the drop.
      return this.holdsChild(held.ids);
    }
    this.showPosition(held);
    this.store.invalidate();
    return true;
  }

  /** Whether all the items are on the board and one is a footprint's child held without its
   * footprint. A child held with it goes with it, so that move is drawn like any other. */
  private holdsChild(ids: string[]): boolean {
    try {
      return ids
        .map((id) => this.viewer.describe(id, '').owner)
        .some((owner) => !!owner && !ids.includes(owner));
    } catch {
      return false;
    }
  }

  /** Marks a lone selected footprint where the preview has it. */
  private showPosition(held: Moving): void {
    const selected = get(this.store.selection);
    if (selected.length !== 1 || !held.ids.includes(selected[0])) return;
    if (held.mark?.id !== selected[0]) {
      const found = this.viewer.footprints().find((f) => f.id === selected[0]);
      if (!found) return;
      held.mark = { id: found.id, x: found.x, y: found.y };
    }
    const fp = held.mark;
    let { x, y } = fp;
    for (const turn of held.turns) {
      if ('flip' in turn) x = 2 * turn.flip.about[0] - x;
      else {
        // Counter-clockwise on screen, with Y down.
        const [cx, cy] = turn.rotate.about;
        const a = (turn.rotate.degrees * Math.PI) / 180;
        [x, y] = [
          cx + (x - cx) * Math.cos(a) + (y - cy) * Math.sin(a),
          cy + (y - cy) * Math.cos(a) - (x - cx) * Math.sin(a),
        ];
      }
    }
    this.store.setPreview(round(x + held.delta.x), round(y + held.delta.y));
  }

  /** What is held can't be drawn: an item was deleted under the move (by an agent, or a
   * snapshot replaced the board), or the board refuses the move (off its range). */
  private lost(): void {
    const held = this.held;
    if (!held) return;
    const there = held.ids.every((id) => this.exists(id));
    this.abandon();
    this.store.say(there ? 'The items can’t move there.' : 'An item being moved is gone.');
  }

  private abandon(): void {
    if (this.held?.hover) this.store.select([]);
    this.held = null;
    this.mode = { kind: 'idle' };
    this.rollBack();
  }

  /** KiCad's Rotate during a move: 90 degrees about the anchor, or about the pointer for a
   * paste, the other way seen from the back, so it turns that way on screen. */
  turn(clockwise: boolean): void {
    const back = this.viewer.view_options().from_back;
    const degrees = clockwise !== back ? -90 : 90;
    const p = this.pasting;
    if (p) {
      // The turn comes after the flip made already, so it goes the other way before it.
      p.angle = (p.angle + (p.flip ? -degrees : degrees) + 360) % 360;
      p.shift = turned(p.shift, degrees);
      this.drawPaste();
      return;
    }
    const held = this.held;
    if (!held) return;
    this.transform({ rotate: { degrees, about: [held.origin.x, held.origin.y] } });
  }

  /** KiCad's Flip during a move: a lone item about the anchor, several about the middle of
   * their box (`flip_pivot`). */
  flip(): void {
    const p = this.pasting;
    if (p) {
      // Several items flip about their middle, which moves them off the pointer.
      const pivot = this.viewer.ghost_flip_pivot();
      const about = pivot.length === 2 && p.at ? pivot[0] - p.at.x : 0;
      p.shift = { x: 2 * about - p.shift.x, y: p.shift.y };
      p.flip = !p.flip;
      this.drawPaste();
      return;
    }
    const held = this.held;
    if (!held) return;
    let pivot: ArrayLike<number>;
    try {
      const { ids, turns, origin } = held;
      pivot = this.viewer.flip_pivot(JSON.stringify(ids), JSON.stringify(turns), origin.x, origin.y);
    } catch {
      this.lost();
      return;
    }
    this.transform({ flip: { about: [pivot[0], pivot[1]] } });
  }

  private transform(turn: Turn): void {
    const held = this.held;
    if (!held) return;
    held.turns.push(turn);
    if (this.draw()) return;
    held.turns.pop();
    if (!this.draw()) this.lost();
    else this.store.say('These items can’t be turned or flipped there.');
  }

  /** The board point under a pixel, with the camera as it is now (it can zoom mid-drag). */
  private toMm(px: number, py: number): { x: number; y: number } {
    const o = this.viewer.to_screen(0, 0);
    // Seen from the back, x runs the other way.
    const sx = this.viewer.to_screen(1, 0)[0] - o[0] || 1;
    const sy = this.viewer.to_screen(0, 1)[1] - o[1] || 1;
    return { x: (px - o[0]) / sx, y: (py - o[1]) / sy };
  }

  move(e: Pixel): void {
    this.last = { x: e.x, y: e.y };
    const m = this.mode;
    if (m.kind === 'pan') {
      this.viewer.pan(e.x - m.x, e.y - m.y);
      m.x = e.x;
      m.y = e.y;
      this.follow(e);
      this.place(e);
      this.store.invalidate();
    } else if (m.kind === 'item') {
      if (!m.dragging) {
        if (Math.hypot(e.x - m.startPx.x, e.y - m.startPx.y) < DRAG_THRESHOLD) return;
        m.dragging = true;
        this.startDrag(m);
      }
      this.follow(e);
    } else if (m.kind === 'box') {
      if (!m.dragging) {
        if (Math.hypot(e.x - m.startPx.x, e.y - m.startPx.y) < DRAG_THRESHOLD) return;
        m.dragging = true;
        // Without a modifier the box starts from nothing, as KiCad's does.
        if (m.mode === 'replace') this.store.select([]);
      }
      this.store.selectionBox.set({ from: m.start, to: this.toMm(e.x, e.y), crossing: isCrossing(m.startPx, e) });
    } else if (m.kind === 'measure' || m.kind === 'localRatsnest') {
      if (Math.hypot(e.x - m.startPx.x, e.y - m.startPx.y) >= DRAG_THRESHOLD) m.dragging = true;
    } else {
      // The move tool's items, and what is pasted, follow the pointer with no button held.
      this.follow(e);
      this.place(e);
    }
  }

  /** The board changed under a move: the preview is drawn again where the pointer has it. */
  private boardChanged(): void {
    if (this.held) delete this.held.mark;
    if (this.held && !this.draw()) this.lost();
  }

  up(e: Pixel): void {
    const m = this.mode;
    this.mode = { kind: 'idle' };
    if (m.kind === 'measure') {
      // KiCad's tool takes a drag as well as two clicks: the release ends the ruler.
      if (m.dragging && get(this.store.measure.ruler)?.fixed === false) this.store.measure.click(e.x, e.y);
    } else if (m.kind === 'localRatsnest') {
      if (!m.dragging) this.store.localRatsnest.click(m.startPx.x, m.startPx.y);
    } else if (m.kind === 'box') {
      if (!m.dragging) {
        this.click(m.candidates, m.startPx, m.mode);
        return;
      }
      this.store.selectionBox.set(null);
      const to = this.toMm(e.x, e.y);
      const crossing = isCrossing(m.startPx, e);
      this.store.select(this.viewer.items_in_box(m.start.x, m.start.y, to.x, to.y, crossing), m.mode);
    } else if (m.kind === 'item') {
      if (this.held) this.drop(e);
      // A drag that moved nothing: a click where it would ask, else the lock has said why.
      else if (!m.dragging || (m.onSelection === null && m.candidates.items.length !== 1)) {
        this.click(m.candidates, m.startPx);
      }
    }
  }

  /** Commits the move where the pointer is. */
  private drop(e: Pixel): void {
    this.follow(e);
    const held = this.held;
    if (!held) return;
    this.held = null;
    if (held.select) this.selectDragged(held.select);
    // Put down where it was picked up: there is nothing to do.
    if (held.turns.length === 0 && held.delta.x === 0 && held.delta.y === 0) this.rollBack();
    else void this.commit(held);
    if (held.hover) this.store.select([]);
  }

  /** A click selects the one item KiCad would, or opens the pick list where it would ask; the
   * modifiers say what that does to the selection. */
  private click(candidates: Candidates, at: { x: number; y: number }, mode: SelectMode = 'replace'): void {
    let { items, more } = candidates;
    if (mode === 'remove') {
      // Only what is selected can go.
      const selected = new Set(get(this.store.selection));
      const chosen = items.filter((c) => selected.has(c.id));
      items = chosen.length > 0 ? chosen : more.filter((c) => selected.has(c.id));
      more = [];
    }
    if (items.length > 1) this.store.offerChoices({ items, more }, at, mode);
    else if (items.length === 1) this.store.select([items[0].id], mode);
    // A click on nothing with a modifier leaves the selection.
    else if (mode === 'replace') this.store.select([]);
  }

  /** Abandons a move or a box, as when the pointer is cancelled. */
  cancel(): void {
    this.endPaste();
    if (this.held) this.abandon();
    this.store.selectionBox.set(null);
    this.mode = { kind: 'idle' };
  }

  /** Esc: abandons a move, as KiCad's move tool does, or a selection box, and gives whether
   * there was one. Without either the key is left to the rest of the app. */
  escape(): boolean {
    const boxing = this.mode.kind === 'box' && this.mode.dragging;
    if (!boxing && !this.moving()) {
      // Esc with nothing held ends Place Footprint. An open dialog or pick list takes it first.
      const open = get(this.store.dialog) !== null || get(this.store.pickChoices) !== null;
      if (!this.placing || open) return false;
      this.placing = false;
      return true;
    }
    const abandoned = this.held?.abandoned;
    this.cancel();
    abandoned?.();
    return true;
  }

  private async commit(held: Moving): Promise<void> {
    const { ids, turns, delta, revision } = held;
    try {
      // A turn sent before the drag made a revision of this client's own: the drop expects it.
      const expected = await this.store.revisionAfterOwn(revision);
      const result = (await this.store.commitMove(ids, turns, delta.x, delta.y, expected)) as
        | { revision?: number; changed?: unknown[] }
        | undefined;
      // A move that changed nothing sends no change set to supersede the preview.
      if (result?.revision === expected || result?.changed?.length === 0) this.rollBack();
    } catch (e) {
      this.rollBack();
      this.store.fail(e, ids);
    }
  }

  private rollBack(): void {
    this.viewer.end_preview();
    this.store.refresh();
  }

  /** The wheel zooms at the cursor. */
  wheel(x: number, y: number, deltaY: number): void {
    // The pick list belongs to the point clicked, which the zoom moves.
    this.store.closeChoices();
    this.viewer.zoom_at(x, y, Math.exp(-deltaY * 0.0015));
    this.store.invalidate();
  }
}
