// SPDX-License-Identifier: GPL-3.0-or-later
// The app's state, and what the server's frames and the user's actions do to it.
import { get, writable, type Readable } from 'svelte/store';

import type { Origin } from './api';
import { CommandError, type ConnectionState, type ServerFrame } from './ws';

export interface LayerInfo {
  name: string;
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

/** The part of the wasm `Viewer` the app uses. */
export interface ViewerLike {
  load_snapshot(text: string, revision: number, textVariablesJson: string): void;
  apply_change_set(json: string): boolean;
  is_stale(): boolean;
  layers(): LayerInfo[];
  footprints(): FootprintInfo[];
  set_layer_visible(name: string, visible: boolean): void;
  pick(px: number, py: number): string | undefined;
  to_screen(x: number, y: number): Float64Array | number[];
  preview_move(id: string, x: number, y: number): void;
  end_preview(): void;
  pan(dx: number, dy: number): void;
  zoom_at(px: number, py: number, factor: number): void;
  fit(): void;
}

/** What the store needs from the connection. */
export interface Link {
  subscribe(board: string): boolean;
  reload(board: string): boolean;
  command(envelope: Record<string, unknown>): Promise<unknown>;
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

/** An angle folded into (-180, 180], the range the server stores. */
export function normaliseAngle(degrees: number): number {
  let a = ((degrees % 360) + 360) % 360;
  if (a > 180) a -= 360;
  return a;
}

const NOTICE_MS = 4000;

export class BoardStore {
  readonly revision = writable(0);
  readonly origin = writable<Origin | null>(null);
  readonly originLabel: Readable<string>;
  readonly board = writable<string | null>(null);
  readonly connection = writable<ConnectionState>('connecting');
  readonly conflict = writable(false);
  readonly notice = writable<Notice | null>(null);
  readonly layers = writable<LayerInfo[]>([]);
  readonly footprints = writable<FootprintInfo[]>([]);
  readonly selection = writable<string | null>(null);
  /** The anchor the selected footprint is drawn at, in mm: its preview position while dragged. */
  readonly selectedAt = writable<{ x: number; y: number } | null>(null);
  /** The pointer over the board, in mm. */
  readonly cursor = writable<{ x: number; y: number } | null>(null);
  /** Bumped whenever the picture changes, so overlays redraw. */
  readonly frame = writable(0);

  private readonly viewer: ViewerLike;
  private readonly link: Link;
  private noticeTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(options: { viewer: ViewerLike; link: Link }) {
    this.viewer = options.viewer;
    this.link = options.link;
    this.originLabel = {
      subscribe: (run) => {
        let current: Origin | null = null;
        return this.origin.subscribe((o) => {
          current = o;
          run(originLabel(current));
        });
      },
    };
  }

  /** Redraws, and tells overlays to follow the camera. */
  invalidate(): void {
    this.frame.update((n) => n + 1);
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
      default:
        // `result` and `error` frames answer commands; the connection settles those.
        break;
    }
  }

  private isOtherBoard(name: string): boolean {
    const current = get(this.board);
    return current !== null && current !== name;
  }

  private loadSnapshot(frame: Extract<ServerFrame, { type: 'snapshot' }>): void {
    if (this.isOtherBoard(frame.board)) return;
    this.viewer.load_snapshot(frame.text, frame.revision, JSON.stringify(frame.text_variables ?? {}));
    this.board.set(frame.board);
    this.revision.set(frame.revision);
    this.conflict.set(false);
    this.refresh();
  }

  private applyChangeSet(frame: Extract<ServerFrame, { type: 'change_set' }>): void {
    if (this.isOtherBoard(frame.board)) return;
    // The viewer ignores what isn't newer; the store has to agree, or the status bar would
    // name an origin for a change the picture doesn't show.
    if (frame.revision <= get(this.revision)) return;
    try {
      this.viewer.apply_change_set(JSON.stringify(frame));
    } catch {
      // The viewer now holds a half-applied board; the check below fetches a fresh one.
    }
    if (this.viewer.is_stale()) {
      const board = get(this.board);
      if (board) this.link.subscribe(board);
      return;
    }
    this.revision.set(frame.revision);
    this.origin.set(frame.origin);
    this.refresh();
  }

  /** Reads the layer and footprint lists from the viewer again. */
  refresh(): void {
    this.layers.set(this.viewer.layers());
    const footprints = this.viewer.footprints();
    this.footprints.set(footprints);
    const id = get(this.selection);
    if (id !== null) {
      const fp = footprints.find((f) => f.id === id);
      if (fp) this.selectedAt.set({ x: fp.x, y: fp.y });
      else this.select(null);
    }
    this.invalidate();
  }

  // Choosing a board.

  openBoard(name: string): void {
    this.board.set(name);
    this.selection.set(null);
    this.selectedAt.set(null);
    this.link.subscribe(name);
  }

  /** Subscribes to the current board again, as after a reconnect. */
  resubscribe(): void {
    const board = get(this.board);
    if (board) this.link.subscribe(board);
  }

  // Selection and the view.

  select(id: string | null): void {
    this.selection.set(id);
    const fp = id === null ? undefined : this.viewer.footprints().find((f) => f.id === id);
    this.selectedAt.set(fp ? { x: fp.x, y: fp.y } : null);
    this.invalidate();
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

  // Commands.

  /** Sends a command to the open board, conditional on the revision the user has seen. */
  private send(fields: Record<string, unknown>, conditional: boolean): Promise<unknown> {
    const envelope: Record<string, unknown> = { board: get(this.board) ?? undefined };
    if (conditional) envelope.expected_revision = get(this.revision);
    return this.link.command({ ...envelope, ...fields });
  }

  move(id: string, x: number, y: number): Promise<unknown> {
    return this.send({ command: 'move_footprint', id, x, y }, true);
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

  /** Turns the selected footprint 90 degrees counter-clockwise, as an absolute angle. */
  async rotateSelected(): Promise<boolean> {
    const id = get(this.selection);
    const fp = id === null ? undefined : this.viewer.footprints().find((f) => f.id === id);
    if (!fp) return false;
    const angle = normaliseAngle(fp.angle + 90);
    return this.attempt(() => this.send({ command: 'rotate_footprint', id: fp.id, angle }, true));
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
  fail(error: unknown): void {
    if (!(error instanceof CommandError)) {
      this.say(String(error));
      return;
    }
    const { code, message, current_revision } = error.error;
    if (code === 'revision_mismatch') {
      const now = current_revision == null ? '' : ` It is at revision ${current_revision} now.`;
      this.say(`The board changed while you were editing.${now} Try again.`);
    } else if (code === 'save_conflict' || code === 'lossy_save') {
      this.say(message, true);
    } else {
      this.say(message);
    }
  }
}
