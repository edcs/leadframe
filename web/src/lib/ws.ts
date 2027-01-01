// SPDX-License-Identifier: GPL-3.0-or-later
// The browser's end of the live connection (`/ws`): JSON text frames, as interface/v0.md
// describes them.
import type { ApiError, ChangeSet, Envelope, ReadWarning } from './api';

export type ConnectionState = 'connecting' | 'open' | 'closed';

export interface SnapshotFrame {
  type: 'snapshot';
  board: string;
  revision: number;
  text: string;
  text_variables?: Record<string, string> | null;
  /** The project's net classes and assignments, as the `.kicad_pro` `net_settings` object. */
  net_settings?: Record<string, unknown> | null;
  /** Whether the board reads its nets' classes from `net_settings`, rather than from its own
   * file's. An older server sends none. */
  project_classes?: boolean | null;
  /** The board's net names in the server's order, which its connectivity numbers them by. An
   * older server sends none. */
  nets?: string[] | null;
  /** The zones whose fills are out of date, as a change set lists them. An older server sends
   * none. */
  stale_fills?: string[] | null;
}
export interface ResultFrame {
  type: 'result';
  id: number;
  result: unknown;
}
export interface ErrorFrame {
  type: 'error';
  id: number | null;
  error: ApiError;
}
export interface ChangeSetFrame extends ChangeSet {
  type: 'change_set';
  board: string;
}
export interface BoardReloadedFrame {
  type: 'board_reloaded';
  board: string;
  revision: number;
  lossless_save: boolean;
  /** Why saving would lose data; only present when `lossless_save` is false. */
  lossy_reason?: string | null;
  warnings: ReadWarning[];
}
export interface ConflictFrame {
  type: 'conflict';
  board: string;
  /** The board or project file that changed, as a path in the workspace. */
  file?: string;
}
export type ServerFrame =
  | SnapshotFrame
  | ResultFrame
  | ErrorFrame
  | ChangeSetFrame
  | BoardReloadedFrame
  | ConflictFrame;

/** The part of `WebSocket` the client uses, so tests can stand in for it. */
export interface SocketLike {
  send(data: string): void;
  close(): void;
  onopen: ((event: unknown) => void) | null;
  onmessage: ((event: { data: unknown }) => void) | null;
  onclose: ((event: unknown) => void) | null;
  onerror: ((event: unknown) => void) | null;
}

/** An error reply, as a thrown value. */
export class CommandError extends Error {
  constructor(readonly error: ApiError) {
    super(error.message);
  }
  get code(): string {
    return this.error.code;
  }
}

export interface ConnectionOptions {
  url: string;
  open?: (url: string) => SocketLike;
  /** Milliseconds before the first reconnect attempt; it doubles up to `maxDelay`. */
  retryDelay?: number;
  maxDelay?: number;
}

export class LiveConnection {
  state: ConnectionState = 'connecting';
  onFrame: (frame: ServerFrame) => void = () => {};
  onState: (state: ConnectionState) => void = () => {};
  /** Called each time the socket opens, so the owner can subscribe again. */
  onOpen: () => void = () => {};

  private socket: SocketLike | null = null;
  private nextId = 1;
  private pending = new Map<number, { resolve: (v: unknown) => void; reject: (e: unknown) => void }>();
  private attempt = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private stopped = false;

  constructor(private readonly options: ConnectionOptions) {}

  connect(): void {
    this.stopped = false;
    this.setState('connecting');
    const open = this.options.open ?? ((url: string) => new WebSocket(url) as unknown as SocketLike);
    const socket = open(this.options.url);
    this.socket = socket;
    socket.onopen = () => {
      this.attempt = 0;
      this.setState('open');
      this.onOpen();
    };
    socket.onmessage = (event) => {
      if (typeof event.data === 'string') this.receive(event.data);
    };
    socket.onclose = () => {
      if (this.socket !== socket) return;
      this.socket = null;
      this.setState('closed');
      const lost = new CommandError({ code: 'io', message: 'The connection to the server closed.' });
      for (const { reject } of this.pending.values()) reject(lost);
      this.pending.clear();
      if (!this.stopped) this.scheduleRetry();
    };
    socket.onerror = () => {};
  }

  close(): void {
    this.stopped = true;
    if (this.timer) clearTimeout(this.timer);
    this.socket?.close();
  }

  private scheduleRetry(): void {
    const base = this.options.retryDelay ?? 500;
    const delay = Math.min(base * 2 ** this.attempt, this.options.maxDelay ?? 8000);
    this.attempt += 1;
    this.timer = setTimeout(() => this.connect(), delay);
  }

  private setState(state: ConnectionState): void {
    this.state = state;
    this.onState(state);
  }

  private receive(text: string): void {
    let frame: ServerFrame;
    try {
      frame = JSON.parse(text) as ServerFrame;
    } catch {
      return;
    }
    if (frame.type === 'result' || frame.type === 'error') {
      const entry = frame.id === null ? undefined : this.pending.get(frame.id);
      if (entry && frame.id !== null) {
        this.pending.delete(frame.id);
        if (frame.type === 'result') entry.resolve(frame.result);
        else entry.reject(new CommandError(frame.error));
        return;
      }
    }
    this.onFrame(frame);
  }

  private write(frame: object): boolean {
    if (!this.socket || this.state !== 'open') return false;
    this.socket.send(JSON.stringify(frame));
    return true;
  }

  subscribe(board: string): boolean {
    return this.write({ type: 'subscribe', board });
  }

  reload(board: string): boolean {
    return this.write({ type: 'reload', board });
  }

  /** Sends one command; resolves with its result, or rejects with a `CommandError`. */
  command(envelope: Envelope): Promise<unknown> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      if (!this.write({ type: 'command', id, envelope })) {
        this.pending.delete(id);
        reject(new CommandError({ code: 'io', message: 'Not connected to the server.' }));
      }
    });
  }
}
