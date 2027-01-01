// Ported from KiCad: common/widgets/lib_tree.cpp (LIB_TREE: the query's debounce, Regenerate, onQueryCharHook, toggleExpand, selectIfValid), common/lib_tree_model_adapter.cpp (UpdateSearchString and showResults: the libraries expanded on a search, the match selected, the preselected item and a lone library), common/lib_tree_model.cpp (LIB_TREE_NODE::Compare: libraries by name), pcbnew/fp_tree_model_adapter.cpp (FP_TREE_MODEL_ADAPTER::AddLibraries: disabled libraries left out), pcbnew/generate_footprint_info.cpp (GetFootprintDocumentationURL) @ 97647cd
// Deliberate differences: a library that doesn't load is listed, with why, while nothing is searched for, where KiCad leaves it out. A library's footprints are read when it is first opened, and at most `LIMIT` of them, or of a search's matches, are listed, with a note. Enter waits for the answer to what was typed, where KiCad takes the row selected before its debounce ends. The documentation link comes from the description alone, as the footprint's Datasheet field isn't read. There are no "Recently Used" or "Already Placed" groups, no pinned libraries, no sort menu, and no Expand All or Collapse All keys.
// SPDX-License-Identifier: GPL-3.0-or-later
// The footprint chooser's tree: what it lists, what is selected and what the keys do.
import { writable } from 'svelte/store';

import type { FootprintHit, LibraryRow } from './api';
import type { Fields } from './stores';

/** `WX_DEBOUNCED_ACTION::TEXT_INPUT_DEBOUNCE_MS`. */
export const DEBOUNCE_MS = 200;
/** The most footprints `search_footprints` gives. */
export const LIMIT = 1000;

export type Row =
  | {
      kind: 'library';
      key: string;
      name: string;
      description: string;
      expanded: boolean;
      /** Why the library doesn't load. */
      error?: string;
    }
  | { kind: 'item'; key: string; libId: string; name: string; description: string };

export interface ChooserState {
  rows: Row[];
  /** The selected row's key. */
  selected: string | null;
  /** Said under the list, such as that not every match is listed. */
  note: string;
  error: string;
}

/** Sends a command and gives its result; it rejects with why it can't. */
export type Ask = (fields: Fields) => Promise<Record<string, unknown>>;

interface Group {
  name: string;
  description: string;
  error?: string;
  /** Null until the library is opened. */
  items: FootprintHit[] | null;
  truncated: boolean;
}

const libraryKey = (name: string) => `library:${name}`;
const itemKey = (libId: string) => `item:${libId}`;
/** `Library:Name` in two: a footprint's name can hold a colon, a nickname can't. */
export function splitLibId(libId: string): [string, string] {
  const at = libId.indexOf(':');
  return [libId.slice(0, at), libId.slice(at + 1)];
}

/** `StrNumCmp` with case ignored. */
const byName = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

/** `GetFootprintDocumentationURL`: the link a footprint's description holds, or null. */
export function documentationUrl(description: string): string | null {
  let start = description.indexOf('http:');
  if (start < 0) start = description.indexOf('https:');
  if (start < 0) return null;
  let url = '';
  let nesting = 0;
  for (const c of description.slice(start)) {
    const code = c.charCodeAt(0);
    if (code <= 0x20 || code >= 0x7f || c === '"') break;
    if (c === '(') nesting++;
    else if (c === ')' && --nesting < 0) break;
    url += c;
  }
  return url.replace(/[.,:;]$/, '') || null;
}

export class ChooserTree {
  readonly state = writable<ChooserState>({ rows: [], selected: null, note: '', error: '' });
  query = '';
  /** Every library that isn't disabled, by name. */
  private libraries: Group[] = [];
  private readonly open = new Set<string>();
  /** The matches of the query shown, grouped as the command gave them; null with none. */
  private found: Group[] | null = null;
  private readonly shut = new Set<string>();
  private selected: string | null = null;
  private note = '';
  private error = '';
  /** Counts the searches asked for: only the last one's answer is shown. */
  private asked = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private pending: Promise<void> = Promise.resolve();

  constructor(
    private readonly ask: Ask,
    /** The footprint last chosen, which the tree opens on. */
    private readonly preselect: string | null = null,
  ) {}

  /** Lists the libraries, and opens the preselected footprint's. */
  async load(): Promise<void> {
    try {
      const result = await this.ask({ command: 'list_libraries' });
      this.libraries = (result.libraries as LibraryRow[])
        .filter((row) => row.enabled)
        .map((row) => ({
          name: row.name,
          description: row.description,
          error: row.loads ? undefined : (row.error ?? 'The library doesn’t load.'),
          items: null,
          truncated: false,
        }))
        .sort((a, b) => byName.compare(a.name, b.name));
    } catch (e) {
      this.fail(e);
      return;
    }
    // A search typed meanwhile is shown as it is.
    if (this.query === '') await this.browse();
    else this.publish();
  }

  /** The tree with nothing searched for: the preselected footprint, or a lone library, open. */
  private async browse(): Promise<void> {
    this.found = null;
    this.note = '';
    this.selected = null;
    const [library] = this.preselect ? splitLibId(this.preselect) : [''];
    const lone = this.libraries.length === 1 ? this.libraries[0] : undefined;
    const group = this.libraries.find((g) => g.name === library && !g.error) ?? lone;
    this.publish();
    if (!group || group.error) return;
    await this.expand(group.name);
    if (this.query !== '') return;
    const libId =
      group.name === library ? this.preselect! : group.items?.[0] && group.items[0].lib_id;
    if (libId && group.items?.some((hit) => hit.lib_id === libId)) this.select(itemKey(libId));
  }

  setQuery(query: string): void {
    this.query = query;
    this.cancel();
    this.asked++;
    this.error = '';
    if (query === '') {
      this.pending = this.browse();
      return;
    }
    this.timer = setTimeout(() => this.search(), DEBOUNCE_MS);
  }

  /** Searches for what was typed without waiting out the debounce, and waits for the answer. */
  flush(): Promise<void> {
    if (this.timer !== null) this.search();
    return this.pending;
  }

  private search(): void {
    this.cancel();
    const asked = ++this.asked;
    const command = { command: 'search_footprints', query: this.query, limit: LIMIT } as const;
    this.pending = this.ask(command).then(
      (result) => {
        if (asked === this.asked) this.show(result);
      },
      (e) => {
        if (asked === this.asked) this.fail(e);
      },
    );
  }

  private show(result: Record<string, unknown>): void {
    const groups = new Map<string, Group>();
    const hits = result.items as FootprintHit[];
    for (const hit of hits) {
      const [name] = splitLibId(hit.lib_id);
      let group = groups.get(name);
      if (!group) {
        const description = this.libraries.find((g) => g.name === name)?.description ?? '';
        groups.set(name, (group = { name, description, items: [], truncated: false }));
      }
      group.items!.push(hit);
    }
    this.found = [...groups.values()];
    this.shut.clear();
    this.note = result.truncated
      ? `The first ${hits.length} of ${result.total as number} matches are listed.`
      : '';
    // The best match comes first.
    this.selected = hits.length > 0 ? itemKey(hits[0].lib_id) : null;
    this.publish();
  }

  private groups(): Group[] {
    return this.found ?? this.libraries;
  }

  private isOpen(name: string): boolean {
    return this.found ? !this.shut.has(name) : this.open.has(name);
  }

  private rows(): Row[] {
    const rows: Row[] = [];
    for (const group of this.groups()) {
      const expanded = !group.error && this.isOpen(group.name);
      rows.push({
        kind: 'library',
        key: libraryKey(group.name),
        name: group.name,
        description: group.description,
        expanded,
        error: group.error,
      });
      if (!expanded) continue;
      for (const hit of group.items ?? []) {
        rows.push({
          kind: 'item',
          key: itemKey(hit.lib_id),
          libId: hit.lib_id,
          name: splitLibId(hit.lib_id)[1],
          description: hit.description,
        });
      }
    }
    return rows;
  }

  private publish(): void {
    const rows = this.rows();
    const cut = this.found ? '' : this.libraries.find((g) => g.truncated && this.open.has(g.name));
    const note = cut ? `Not every footprint of ${cut.name} is listed: search for it.` : this.note;
    this.state.set({ rows, selected: this.selected, note, error: this.error });
  }

  private fail(e: unknown): void {
    this.error = e instanceof Error ? e.message : String(e);
    this.publish();
  }

  private async expand(name: string): Promise<void> {
    if (this.found) {
      this.shut.delete(name);
      this.publish();
      return;
    }
    const group = this.libraries.find((g) => g.name === name);
    if (!group || group.error) return;
    this.open.add(name);
    this.publish();
    if (group.items) return;
    try {
      const command = {
        command: 'search_footprints',
        query: '',
        library: name,
        limit: LIMIT,
      } as const;
      const result = await this.ask(command);
      group.items = result.items as FootprintHit[];
      group.truncated = result.truncated as boolean;
    } catch (e) {
      this.fail(e);
      return;
    }
    this.publish();
  }

  /** Opens or closes a library: `open` says which, and left out it is the other one. */
  async toggle(name: string, open?: boolean): Promise<void> {
    if (open ?? !this.isOpen(name)) return this.expand(name);
    if (this.found) this.shut.add(name);
    else this.open.delete(name);
    // A footprint that is no longer shown is no longer selected: its library is.
    if (this.selected && !this.rows().some((r) => r.key === this.selected)) {
      this.selected = libraryKey(name);
    }
    this.publish();
  }

  select(key: string): void {
    this.selected = key;
    this.publish();
  }

  /** The row `by` rows from the selected one, if there is one there; with none selected, the
   * first. */
  move(by: number): void {
    const rows = this.rows();
    const at = rows.findIndex((r) => r.key === this.selected);
    const row = at < 0 ? rows[0] : rows[at + by];
    if (row) this.select(row.key);
  }

  private row(): Row | undefined {
    return this.rows().find((r) => r.key === this.selected);
  }

  /** The library of the selected row, when the row is a library. */
  selectedLibrary(): string | null {
    const row = this.row();
    return row?.kind === 'library' ? row.name : null;
  }

  /** The selected footprint's `Library:Name`, or null. */
  chosen(): string | null {
    const row = this.row();
    return row?.kind === 'item' ? row.libId : null;
  }

  /** Enter: the selected footprint is chosen, or the selected library opens or closes. */
  async enter(): Promise<string | null> {
    await this.flush();
    const library = this.selectedLibrary();
    if (library !== null) await this.toggle(library);
    return this.chosen();
  }

  private cancel(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }

  dispose(): void {
    this.cancel();
    this.asked++;
  }
}
