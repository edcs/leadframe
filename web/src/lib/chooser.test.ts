// SPDX-License-Identifier: GPL-3.0-or-later
import { get } from 'svelte/store';
import { describe, expect, it } from 'vitest';

import { ChooserTree, documentationUrl, type Row } from './chooser';
import type { Fields } from './stores';

const hit = (lib_id: string) => ({ lib_id, description: '', keywords: '', pad_count: 2 });
const row = (name: string, loads = true) => ({
  name,
  description: '',
  enabled: true,
  hidden: false,
  loads,
  scope: 'global',
  type: 'KiCad',
  uri: '',
  ...(loads ? {} : { error: `Footprint library '${name}' not found.` }),
});

/** A server whose searches are answered by hand, or from `libraries`. */
function server(libraries: Record<string, string[]>, held = false) {
  const searches: { query: string; answer: (ids: string[]) => void }[] = [];
  const ask = async (fields: Fields): Promise<Record<string, unknown>> => {
    if (fields.command === 'list_libraries') {
      return { libraries: [...Object.keys(libraries).map((n) => row(n)), row('Missing', false)] };
    }
    const found = (ids: string[]) => ({ items: ids.map(hit), total: ids.length, truncated: false });
    if (fields.library) {
      const name = fields.library as string;
      return found(libraries[name].map((f) => `${name}:${f}`));
    }
    if (!held) return found([]);
    return new Promise((resolve) =>
      searches.push({ query: fields.query as string, answer: (ids) => resolve(found(ids)) }),
    );
  };
  return { ask, searches };
}

const shown = (tree: ChooserTree) =>
  get(tree.state).rows.map((r: Row) => (r.kind === 'library' ? r.name : `  ${r.name}`));
const selected = (tree: ChooserTree) => get(tree.state).selected;

describe('the footprint chooser’s tree', () => {
  it('an_older_search_answer_never_replaces_a_newer_one', async () => {
    const { ask, searches } = server({ R: ['R_0603'] }, true);
    const tree = new ChooserTree(ask);
    await tree.load();
    tree.setQuery('R_06');
    void tree.flush();
    tree.setQuery('R_08');
    const done = tree.flush();
    expect(searches.map((s) => s.query)).toEqual(['R_06', 'R_08']);
    searches[1].answer(['R:R_0805']);
    await done;
    searches[0].answer(['R:R_0603']);
    await new Promise((r) => setTimeout(r, 0));
    expect(shown(tree)).toEqual(['R', '  R_0805']);
    // Nor once the search box is cleared.
    tree.setQuery('x');
    void tree.flush();
    tree.setQuery('');
    searches[2].answer(['R:R_0805']);
    await new Promise((r) => setTimeout(r, 0));
    expect(shown(tree)).toEqual(['Missing', 'R']);
  });

  it('results_group_by_library_in_the_commands_order', async () => {
    const { ask, searches } = server({ A: [], B: [] }, true);
    const tree = new ChooserTree(ask);
    await tree.load();
    expect(shown(tree)).toEqual(['A', 'B', 'Missing']);
    tree.setQuery('r');
    const done = tree.flush();
    searches[0].answer(['B:second', 'B:first', 'A:third']);
    await done;
    expect(shown(tree)).toEqual(['B', '  second', '  first', 'A', '  third']);
    // The best match is selected, as KiCad selects it.
    expect(selected(tree)).toBe('item:B:second');
  });

  it('arrow_keys_and_enter_choose_as_kicads_tree_does', async () => {
    const { ask } = server({ Lib10: ['a'], Lib9: ['x', 'y'] });
    const tree = new ChooserTree(ask);
    await tree.load();
    // By name, numbers as numbers, and closed; the one that doesn't load says why.
    expect(shown(tree)).toEqual(['Lib9', 'Lib10', 'Missing']);
    expect(get(tree.state).rows[2]).toMatchObject({ error: "Footprint library 'Missing' not found." });
    expect(await tree.enter()).toBeNull();
    tree.move(1);
    expect(selected(tree)).toBe('library:Lib9');
    tree.move(-1);
    expect(selected(tree)).toBe('library:Lib9');
    // Enter on a library opens it, and again closes it.
    expect(await tree.enter()).toBeNull();
    expect(shown(tree)).toEqual(['Lib9', '  x', '  y', 'Lib10', 'Missing']);
    tree.move(1);
    tree.move(1);
    expect(await tree.enter()).toBe('Lib9:y');
    await tree.toggle('Lib9', false);
    expect(selected(tree)).toBe('library:Lib9');
    expect(shown(tree)).toEqual(['Lib9', 'Lib10', 'Missing']);
  });

  it('opens on the footprint last chosen', async () => {
    const { ask } = server({ A: ['x'], B: ['y', 'z'] });
    const tree = new ChooserTree(ask, 'B:z');
    await tree.load();
    expect(shown(tree)).toEqual(['A', 'B', '  y', '  z', 'Missing']);
    expect(await tree.enter()).toBe('B:z');
  });

  it('finds the link a description holds', () => {
    expect(documentationUrl('Chip (from: https://x.test/a_(b).pdf), 2 pins')).toBe(
      'https://x.test/a_(b).pdf',
    );
    expect(documentationUrl('See http://x.test/d.pdf.')).toBe('http://x.test/d.pdf');
    expect(documentationUrl('No link')).toBeNull();
  });
});
