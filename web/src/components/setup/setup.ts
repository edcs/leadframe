// Ported from KiCad: pcbnew/dialogs/dialog_board_setup.cpp (DIALOG_BOARD_SETUP: a page is made when it is first shown), common/widgets/paged_dialog.cpp (PAGED_DIALOG: the page it opens on, and a page that fails its check is shown), pcbnew/board_stackup_manager/panel_board_stackup.cpp (onCopperLayersSelCount; TransferDataFromWindow: the layers panel follows the count), pcbnew/dialogs/panel_setup_layers.cpp (PANEL_SETUP_LAYERS::SyncCopperLayers; TransferDataFromWindow: the questions before layers with items go), common/dialogs/panel_embedded_files.cpp (TransferDataFromWindow: the question about footprints) @ 97647cd
// Deliberate differences: OK sends what changed as one `batch` of `set_board_setup`, with only the fields, rows and cells that changed, so it is one undo step and a stored value no one touched isn't checked. The checks run at OK and one page's refusal is shown at a time. It is conditional on the revision the dialog opened at; refused because the board changed elsewhere, the next OK goes on the newer revision if the pages it changes are as they were read. A new copper count's rows are worked out here as the server will work them out from the board's stackup, with the dialog's own thickness spread over the dielectric layers. Layers that hold items are asked about once, and the items' removal can be undone. The question about footprints is worked out from the page as read, and shows in the dialog.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the Board Setup dialog holds: the pages read so far, what changed on them, and OK.
import { get, writable, type Writable } from 'svelte/store';

import type { FoundItem } from '../../lib/api';
import { rebaseDialog } from '../../lib/dialogs';
import type { BoardStore, EditStart, Fields } from '../../lib/stores';
import { CommandError } from '../../lib/ws';
import { held } from './embeddedfiles';
import { PANELS } from './registry';

export type PageFields = Record<string, any>;

export interface PageState {
  /** The page as it was read. */
  read: PageFields;
  /** What the fields are compared with: the page as read, or as the server will have it once
   * the changes before it in the batch are made. */
  original: PageFields;
  fields: PageFields;
  /** Why a box's text can't be sent, by box. */
  problems: Record<string, string>;
}

/** What OK asks before it deletes items with their layers, or files footprints hold. */
export interface Question {
  about: 'layers' | 'footprints';
  text: string;
  items: string[];
  /** The buttons' labels. */
  yes: string;
  no: string;
}

export interface SetupState {
  /** The page shown, by its name in `get_board_setup`. */
  page: string;
  pages: Partial<Record<string, PageState>>;
  question: Question | null;
}

export interface PageCommand {
  command: 'set_board_setup';
  page: string;
  fields: PageFields;
}

/** The pages a page's panel reads. */
export const readsOf = (page: string): string[] => PANELS[page]?.reads ?? [page];

/** The layers a layers page leaves on the board. */
const enabledLayers = (fields: PageFields) =>
  (fields.layers as Row[]).filter((r) => r.enabled).map((r) => r.layer);

type Row = Record<string, unknown> & { layer: string };

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

const isRows = (value: unknown): value is Row[] =>
  Array.isArray(value) && value.length > 0 && typeof value[0]?.layer === 'string';

const isCopper = (layer: string) => layer.endsWith('.Cu');

/** A layer as the server makes it when a new count or a row adds it, so that only what the
 * user chose is sent for it. */
function freshRow(row: Row): Row {
  return isCopper(row.layer)
    ? { layer: row.layer, name: row.layer, type: 'signal', enabled: true }
    : { layer: row.layer };
}

/** The fields OK sends for a page: those that differ, and of a grid matched by layer, the rows
 * and cells that differ. Null when nothing does. */
export function changedFields(original: PageFields, fields: PageFields): PageFields | null {
  const out: PageFields = {};
  for (const [key, value] of Object.entries(fields)) {
    const before = original[key];
    if (same(before, value)) continue;
    if (!isRows(value)) {
      out[key] = value;
      continue;
    }
    const rows: Row[] = [];
    for (const row of value) {
      const was = ((before as Row[] | undefined) ?? []).find((r) => r.layer === row.layer) ?? freshRow(row);
      const cells = Object.entries(row).filter(([cell, v]) => cell !== 'layer' && !same(was[cell], v));
      if (cells.length > 0) rows.push({ layer: row.layer, ...Object.fromEntries(cells) });
    }
    if (rows.length > 0) out[key] = rows;
  }
  return Object.keys(out).length > 0 ? out : null;
}

/** The layers page with `count` copper layers: the copper rows the board will have, those it
 * had kept as they are. */
export function withCopperCount(fields: PageFields, original: PageFields, count: number): PageFields {
  const rows = fields.layers as Row[];
  const at = rows.findIndex((r) => isCopper(r.layer));
  const names = ['F.Cu', ...Array.from({ length: count - 2 }, (_, i) => `In${i + 1}.Cu`), 'B.Cu'];
  const copper = names.map(
    (layer) =>
      rows.find((r) => r.layer === layer) ??
      (original.layers as Row[]).find((r) => r.layer === layer) ??
      freshRow({ layer }),
  );
  const rest = rows.filter((r) => !isCopper(r.layer));
  return {
    ...fields,
    copper_layers: count,
    layers: [...rest.slice(0, at), ...copper, ...rest.slice(at)],
  };
}

/** The layers that had a place on the board and are to lose it. */
export function removedLayers(page: PageState | undefined): string[] {
  if (!page) return [];
  const rows = page.fields.layers as Row[];
  return (page.original.layers as Row[])
    .filter((was) => was.enabled && !rows.find((r) => r.layer === was.layer)?.enabled)
    .map((was) => was.layer);
}

/** A refusal's message as KiCad's dialog words it, without the batch's and the page's
 * prefixes. */
export function pageMessage(message: string, page: string): string {
  const own = message.replace(/^command \d+ failed \(\w+\): /, '');
  return own.startsWith(`${page}: `) ? own.slice(page.length + 2) : own;
}

export class BoardSetupSession {
  readonly state: Writable<SetupState>;
  private edit: EditStart;
  private reading = new Map<string, Promise<void>>();
  private closed = false;
  /** Every stackup row shown so far, by layer, so that a layer that comes back has what was
   * typed for it, as KiCad's hidden rows keep theirs. */
  private stackupRows = new Map<string, Row>();
  /** OK was answered with a question, and the answer was to go on. */
  private confirmed = false;
  /** Whether the files that go leave the footprints too, once answered. */
  private fromFootprints: boolean | null = null;

  constructor(readonly store: BoardStore) {
    const page = store.dialogMemory.setupPage ?? 'board_editor_layers';
    this.state = writable({ page, pages: {}, question: null });
    this.edit = store.startEdit();
  }

  /** The board's copper layers, front to back, as the layers page leaves them. */
  copperLayers(state: SetupState): string[] {
    const layers = state.pages.board_editor_layers;
    const on = layers
      ? enabledLayers(layers.fields)
      : this.store.viewer.layers().map((l) => l.canonical);
    return on.filter(isCopper);
  }

  /** What each layer is called: the layers page's name for it, or the board's until that page
   * is read. */
  layerNames(state: SetupState): (layer: string) => string {
    const rows = (state.pages.board_editor_layers?.fields.layers ?? []) as Row[];
    const names = new Map(this.store.viewer.layers().map((l) => [l.canonical, l.name]));
    for (const row of rows) if (typeof row.name === 'string') names.set(row.layer, row.name);
    return (layer) => names.get(layer) ?? layer;
  }

  /** The dialog is gone. */
  close(): void {
    if (this.closed) return;
    this.closed = true;
    this.store.dialogMemory.setupPage = get(this.state).page;
    this.store.endEdit(this.edit);
  }

  async show(page: string): Promise<void> {
    this.state.update((s) => ({ ...s, page }));
    this.store.dialogError('');
    await this.load(page);
  }

  /** Reads what a page's panel shows, the first time it is wanted. */
  async load(page: string): Promise<void> {
    await Promise.all(readsOf(page).map((name) => this.read(name)));
  }

  private read(page: string): Promise<void> {
    let pending = this.reading.get(page);
    if (!pending) {
      pending = this.fetch(page).then(
        (fields) => {
          this.state.update((s) => ({
            ...s,
            pages: {
              ...s.pages,
              [page]: { read: fields, original: fields, fields, problems: {} },
            },
          }));
          // The layers may have been changed before the stackup was read. This runs once for
          // each stackup that is read, and a change to the layers made after it follows them
          // itself, so the rows are spread once whatever order the pages are read in.
          const layers = get(this.state).pages.board_editor_layers;
          if (page === 'physical_stackup' && layers) this.followLayers(layers.original, layers.fields);
        },
        (error) => {
          // Asked again the next time the page is shown.
          this.reading.delete(page);
          this.store.dialogError(error instanceof Error ? error.message : String(error));
        },
      );
      this.reading.set(page, pending);
    }
    return pending;
  }

  private async fetch(page: string): Promise<PageFields> {
    const answer = await this.store.ask({ command: 'get_board_setup', page } as Fields);
    return answer.fields as PageFields;
  }

  private updatePage(page: string, change: (p: PageState) => PageState): void {
    this.state.update((s) => {
      const was = s.pages[page];
      return was ? { ...s, pages: { ...s.pages, [page]: change(was) } } : s;
    });
  }

  change(page: string, fields: PageFields): void {
    this.confirmed = false;
    this.fromFootprints = null;
    const before = get(this.state).pages[page];
    this.updatePage(page, (p) => ({ ...p, fields }));
    if (page === 'board_editor_layers' && before) this.followLayers(before.fields, fields);
  }

  /** The stackup after a change to the layers. A layer turned on gets its row. A new copper count spreads the board's
   * thickness over the dielectric layers again, from what the rows hold, at once
   * (`onCopperLayersSelCount`). The rows are compared with what the server will make of the
   * board's own stackup, so OK sends what differs from that. */
  private followLayers(before: PageFields, after: PageFields): void {
    const { board_editor_layers: layers, physical_stackup: stackup } = get(this.state).pages;
    if (!layers || !stackup) return;
    const old = enabledLayers(before);
    const next = enabledLayers(after);
    const respread = before.copper_layers !== after.copper_layers;
    const asRead = after.copper_layers === layers.original.copper_layers;
    if (same(old, next)) return;
    for (const row of stackup.fields.layers as Row[]) this.stackupRows.set(row.layer, row);
    const rebuilt = this.store.viewer.stackup_for_layers(
      JSON.stringify(enabledLayers(layers.original)),
      JSON.stringify(next),
      '[]',
    );
    // With the board's count the server leaves the stored stackup alone, so a row the page
    // was read with stays as read, and only a layer turned on brings a new one.
    const read = new Map((stackup.read.layers as Row[]).map((r) => [r.layer, r]));
    const baseline = asRead
      ? {
          ...stackup.read,
          layers: (rebuilt.layers as Row[]).map((r) => read.get(r.layer) ?? r),
        }
      : rebuilt;
    const spread = respread
      ? this.store.viewer.stackup_for_layers(
          JSON.stringify(old),
          JSON.stringify(next),
          JSON.stringify([...this.stackupRows.values()]),
        )
      : baseline;
    const rows = (spread.layers as Row[]).map((row) => {
      const mine = this.stackupRows.get(row.layer);
      if (!mine) return row;
      // The spread gives each unlocked dielectric its type and thickness, and leaves a locked
      // one as it was (`setDefaultLayerWidths`).
      return respread && row.layer.startsWith('Dielectric') && !mine.locked
        ? { ...mine, type: row.type, thickness: row.thickness }
        : mine;
    });
    const original = { ...baseline, impedance_controlled: stackup.read.impedance_controlled };
    const { impedance_controlled } = stackup.fields;
    this.updatePage('physical_stackup', (p) => ({
      ...p,
      original,
      fields: { ...original, impedance_controlled, layers: rows },
    }));
  }

  /** A box of a page holds text it can't send, or `null` once it can. */
  problem(page: string, box: string, message: string | null): void {
    this.updatePage(page, (p) => {
      const problems = { ...p.problems };
      if (message === null) delete problems[box];
      else problems[box] = message;
      return { ...p, problems };
    });
  }

  setCopperCount(count: number): void {
    const layers = get(this.state).pages.board_editor_layers;
    if (layers) this.change('board_editor_layers', withCopperCount(layers.fields, layers.original, count));
  }

  commands(): PageCommand[] {
    const { pages } = get(this.state);
    const layers = pages.board_editor_layers;
    const on = layers ? new Set(enabledLayers(layers.fields)) : null;
    // The registry's order is KiCad's, the order its dialog stores the pages in.
    return Object.keys(PANELS).flatMap((page) => {
      const state = pages[page];
      if (!state) return [];
      let { fields } = state;
      // The layers are set first: a row of one that goes is no longer on the page.
      if (page === 'physical_stackup' && on) {
        const rows = (fields.layers as Row[]).filter(
          (r) => r.layer.startsWith('Dielectric') || on.has(r.layer),
        );
        fields = { ...fields, layers: rows };
      }
      const changed = changedFields(state.original, fields);
      return changed ? [{ command: 'set_board_setup' as const, page, fields: changed }] : [];
    });
  }

  /** The answer to the question OK asked. */
  async answer(go: boolean): Promise<void> {
    const about = get(this.state).question?.about;
    this.state.update((s) => ({ ...s, question: null }));
    if (about === 'footprints') this.fromFootprints = go;
    else if (go) this.confirmed = true;
    else return;
    await this.ok();
  }

  async ok(): Promise<void> {
    const { pages, question } = get(this.state);
    if (question) return;
    const refused = Object.entries(pages).find(([, p]) => Object.keys(p!.problems).length > 0);
    if (refused) {
      const [page, state] = refused;
      this.state.update((s) => ({ ...s, page }));
      this.store.dialogError(Object.values(state!.problems)[0]);
      return;
    }
    let commands = this.commands();
    if (commands.length === 0) {
      this.store.closeDialog();
      return;
    }
    if (!this.confirmed && (await this.ask())) return;
    // Cancelled while the question was being worked out.
    if (this.closed) return;
    if (this.takesFootprintFiles()) {
      const answer = this.fromFootprints;
      if (answer === null) {
        this.askAboutFootprints();
        return;
      }
      commands = commands.map((c) =>
        c.page === 'embedded_files'
          ? { ...c, fields: { ...c.fields, delete_from_footprints: answer } }
          : c,
      );
    }
    // The next OK, after a refusal, asks again.
    this.fromFootprints = null;
    await this.store.submitDialog(
      { command: 'batch', commands } as Fields,
      [],
      this.edit,
      () => this.rebase(commands),
      (error) => this.refusal(error, commands),
    );
  }

  /** Whether OK deletes a board file that a footprint holds too. */
  private takesFootprintFiles(): boolean {
    const page = get(this.state).pages.embedded_files;
    if (!page) return false;
    const { original, fields } = page;
    const as = { read: original.files, fontsRead: original.embed_fonts };
    return held(as, fields.files, fields.embed_fonts);
  }

  private askAboutFootprints(): void {
    const question: Question = {
      about: 'footprints',
      text: 'Deleted embedded files are also referenced in some footprints.\nDelete from footprints as well?',
      items: [],
      yes: 'Yes',
      no: 'No',
    };
    this.state.update((s) => ({ ...s, question }));
  }

  /** Puts the question about items on layers that go, when there are any. */
  private async ask(): Promise<boolean> {
    const layers = removedLayers(get(this.state).pages.board_editor_layers);
    if (layers.length === 0) return false;
    let items: FoundItem[];
    try {
      const found = await this.store.ask({ command: 'find_items', layers, limit: 10000 } as Fields);
      items = (found.items ?? []) as FoundItem[];
    } catch (error) {
      this.store.dialogError(error instanceof Error ? error.message : String(error));
      return true;
    }
    // A footprint's own items stay with it; the board's go.
    const lost = items.filter((i) => !i.owner && i.kind !== 'footprint');
    const kept = items.filter((i) => i.owner && i.kind !== 'pad');
    if (lost.length === 0 && kept.length === 0) return false;
    const text =
      lost.length > 0
        ? 'Items have been found on removed layers. This operation will delete all items from removed layers.'
        : 'Footprints have some items on removed layers. These items will be no longer accessible.';
    // KiCad names the layers as the board does (`BOARD::GetLayerName`), before this change.
    const boardNames = new Map(this.store.viewer.layers().map((l) => [l.canonical, l.name]));
    const name = (layer: string) => boardNames.get(layer) ?? layer;
    const named = (lost.length > 0 ? lost : kept).map(
      (i) => `${i.kind} on ${i.layers.map(name).join(', ')}`,
    );
    const question: Question = {
      about: 'layers',
      text: `${text} Do you wish to continue?`,
      items: named,
      yes: 'Continue',
      no: 'Go Back',
    };
    this.state.update((s) => ({ ...s, question }));
    return true;
  }

  private refusal(error: unknown, commands: PageCommand[]): string | null {
    if (!(error instanceof CommandError) || error.error.code !== 'batch_failed') return null;
    const failed = commands[error.error.failed_index ?? -1];
    if (!failed) return null;
    this.state.update((s) => ({ ...s, page: failed.page }));
    return pageMessage(error.error.message, failed.page);
  }

  /** For an OK refused because the board moved on: goes on the newer revision if the pages
   * the OK changes are as they were read. */
  private async rebase(commands: PageCommand[]): Promise<string> {
    let unchanged = true;
    try {
      for (const { page } of commands) {
        const now = await this.fetch(page);
        unchanged &&= same(now, get(this.state).pages[page]?.read);
      }
    } catch {
      unchanged = false;
    }
    // Cancelled meanwhile: there is nothing to move to the newer board.
    if (this.closed) return '';
    const next = rebaseDialog(this.store, this.edit, unchanged, 'board setup');
    this.edit = next.edit;
    this.confirmed = false;
    return next.message;
  }
}
