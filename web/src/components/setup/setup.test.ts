// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';

import { BoardStore } from '../../lib/stores';
import { FakeLink, FakeViewer, MemoryStorage } from '../../lib/testing';
import { CommandError } from '../../lib/ws';
import { firstOffered, flatPages } from './pages';
import { PANELS } from './registry';
import { BoardSetupSession, changedFields, pageMessage, withCopperCount } from './setup';

const PAGES: Record<string, Record<string, unknown>> = {
  board_editor_layers: {
    copper_layers: 2,
    user_defined_layers: 0,
    layers: [
      { layer: 'F.Mask', name: 'F.Mask', enabled: true },
      { layer: 'F.Cu', name: 'F.Cu', type: 'signal', enabled: true },
      { layer: 'B.Cu', name: 'B.Cu', type: 'signal', enabled: true },
      { layer: 'Edge.Cuts', name: 'Edge.Cuts', enabled: true },
    ],
  },
  physical_stackup: {
    impedance_controlled: false,
    board_thickness: 1.6,
    layers: [{ layer: 'Dielectric 1', type: 'Core', thickness: 1.51, sublayers: [] }],
  },
  board_finish: { has_edge_plating: false, copper_finish: 'None' },
  solder_mask_paste: { solder_mask_expansion: 0, solder_paste_clearance: 0 },
  embedded_files: {
    embed_fonts: false,
    files: [
      { name: 'old.ttf', type: 'font', size: 1, in_footprints: true, leaves_on_embed: true },
      { name: 'used.ttf', type: 'font', size: 1, in_footprints: true },
    ],
  },
};

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;
let session: BoardSetupSession;
/** What the batch is answered with. */
let batch: () => unknown;
/** What `find_items` finds. */
let found: unknown[];
/** Pages whose next read is answered only once the test lets it go, or refused. */
let held: Map<string, Promise<void>>;
let refused: Set<string>;

beforeEach(() => {
  link = new FakeLink();
  batch = () => ({ revision: 3, changed: [] });
  found = [];
  held = new Map();
  refused = new Set();
  link.reply = async (envelope) => {
    if (envelope.command === 'get_board_setup') {
      const page = envelope.page as string;
      const wait = held.get(page);
      held.delete(page);
      await wait;
      if (refused.delete(page)) throw new Error(`${page} could not be read`);
      return { page: envelope.page, fields: structuredClone(PAGES[envelope.page as string]) };
    }
    if (envelope.command === 'find_items') return { items: found };
    return batch();
  };
  viewer = new FakeViewer();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
  store.openDialog('boardSetup');
  session = new BoardSetupSession(store);
});

const batches = () => link.commands.filter((c) => c.command === 'batch');
/** Holds a page's next read until the returned function is called. */
const hold = (page: string) => {
  let release!: () => void;
  held.set(page, new Promise((r) => (release = r)));
  return release;
};
const fields = (page: string) => get(session.state).pages[page]!.fields;

describe('Board Setup', () => {
  it('the_question_about_removed_layers_names_them_as_the_board_does', async () => {
    viewer.layers = () => [{ name: 'Mask top', canonical: 'F.Mask', color: '#ff0000', visible: true }];
    await session.show('board_editor_layers');
    found = [{ id: 't', kind: 'text', layers: ['F.Mask'] }];
    const layers = fields('board_editor_layers');
    session.change('board_editor_layers', {
      ...layers,
      layers: layers.layers.map((r: any) => (r.layer === 'F.Mask' ? { ...r, enabled: false } : r)),
    });
    await session.ok();
    expect(get(session.state).question?.items).toEqual(['text on Mask top']);
  });

  it('ok_sends_one_batch_of_only_the_changed_pages', async () => {
    await session.show('board_editor_layers');
    await session.show('physical_stackup');
    await session.show('solder_mask_paste');
    session.change('solder_mask_paste', { ...fields('solder_mask_paste'), solder_mask_expansion: 0.05 });
    const stackup = fields('physical_stackup');
    session.change('physical_stackup', {
      ...stackup,
      layers: [{ ...stackup.layers[0], thickness: 1.2 }],
    });
    await session.ok();
    expect(batches()).toEqual([
      {
        board: 'b',
        expected_revision: 2,
        command: 'batch',
        commands: [
          {
            command: 'set_board_setup',
            page: 'physical_stackup',
            fields: { layers: [{ layer: 'Dielectric 1', thickness: 1.2 }] },
          },
          {
            command: 'set_board_setup',
            page: 'solder_mask_paste',
            fields: { solder_mask_expansion: 0.05 },
          },
        ],
      },
    ]);
    expect(get(store.dialog)).toBeNull();
  });

  it('ok_with_nothing_changed_sends_nothing', async () => {
    await session.show('physical_stackup');
    await session.ok();
    expect(batches()).toEqual([]);
    expect(get(store.dialog)).toBeNull();
  });

  it('a_failed_check_opens_its_page_with_the_message', async () => {
    await session.show('solder_mask_paste');
    session.change('solder_mask_paste', { ...fields('solder_mask_paste'), solder_mask_expansion: 30 });
    await session.show('board_editor_layers');
    batch = () => {
      throw new CommandError({
        code: 'batch_failed',
        failed_index: 0,
        message:
          'command 0 failed (invalid_argument): solder_mask_paste: solder_mask_expansion: Value must be between -25 mm and 25 mm.',
      });
    };
    await session.ok();
    expect(get(session.state).page).toBe('solder_mask_paste');
    expect(get(store.dialog)?.error).toBe(
      'solder_mask_expansion: Value must be between -25 mm and 25 mm.',
    );
  });

  it('a_box_whose_text_is_refused_stops_ok', async () => {
    await session.show('solder_mask_paste');
    session.problem('solder_mask_paste', 'solder_mask_expansion', '“x” is not a number.');
    await session.ok();
    expect(batches()).toEqual([]);
    expect(get(store.dialog)?.error).toBe('“x” is not a number.');
  });

  it('a_board_changed_elsewhere_is_applied_on_again_only_if_the_page_is_as_read', async () => {
    await session.show('solder_mask_paste');
    session.change('solder_mask_paste', { ...fields('solder_mask_paste'), solder_mask_expansion: 0.1 });
    batch = () => {
      store.handleFrame({ type: 'snapshot', board: 'b', revision: 3, text: '', text_variables: {} });
      throw new CommandError({ code: 'revision_mismatch', current_revision: 3, message: 'no' });
    };
    await session.ok();
    expect(get(store.dialog)?.error).toContain('press OK again');
  });

  it('removing_a_layer_with_items_asks_first', async () => {
    await session.show('board_editor_layers');
    found = [{ id: 't', kind: 'text', layers: ['F.Mask'] }];
    const layers = fields('board_editor_layers');
    session.change('board_editor_layers', {
      ...layers,
      layers: layers.layers.map((r: any) =>
        r.layer === 'F.Mask' ? { ...r, enabled: false } : r,
      ),
    });
    await session.ok();
    expect(get(session.state).question?.items).toEqual(['text on F.Mask']);
    expect(batches()).toEqual([]);
    await session.answer(true);
    expect(batches()).toHaveLength(1);
  });

  it('ticking_embed_fonts_asks_about_a_font_footprints_hold', async () => {
    for (const [answer, ticked] of [
      [true, true],
      [false, true],
    ]) {
      await session.show('embedded_files');
      session.change('embedded_files', { ...fields('embedded_files'), embed_fonts: ticked });
      await session.ok();
      expect(get(session.state).question).toMatchObject({
        text: 'Deleted embedded files are also referenced in some footprints.\nDelete from footprints as well?',
        yes: 'Yes',
        no: 'No',
      });
      expect(batches()).toEqual([]);
      await session.answer(answer);
      expect(batches()).toMatchObject([
        {
          commands: [
            { page: 'embedded_files', fields: { embed_fonts: true, delete_from_footprints: answer } },
          ],
        },
      ]);
      link.commands.length = 0;
      store.openDialog('boardSetup');
      session = new BoardSetupSession(store);
    }
  });

  it('a_change_that_takes_no_file_footprints_hold_is_not_asked_about', async () => {
    await session.show('embedded_files');
    const page = fields('embedded_files');
    session.change('embedded_files', {
      ...page,
      files: [...page.files, { name: 'new.txt', data_base64: 'ZQ==' }],
    });
    await session.ok();
    expect(get(session.state).question).toBeNull();
    expect(batches()).toHaveLength(1);
    expect(JSON.stringify(batches())).not.toContain('delete_from_footprints');
  });

  it('a_new_copper_count_sends_the_count_and_only_the_rows_the_user_changed', () => {
    const original = PAGES.board_editor_layers;
    const four = withCopperCount(original, original, 4);
    expect((four.layers as any[]).map((r) => r.layer)).toEqual([
      'F.Mask',
      'F.Cu',
      'In1.Cu',
      'In2.Cu',
      'B.Cu',
      'Edge.Cuts',
    ]);
    expect(changedFields(original, four)).toEqual({ copper_layers: 4 });
    expect(changedFields(original, withCopperCount(four, original, 2))).toBeNull();
  });

  it('the_message_loses_the_batch_and_page_prefixes', () => {
    expect(
      pageMessage(
        'command 1 failed (invalid_argument): board_editor_layers: In1.Cu: Layer names cannot be blank.',
        'board_editor_layers',
      ),
    ).toBe('In1.Cu: Layer names cannot be blank.');
  });

  it('a_new_copper_count_rebuilds_the_stackup_and_sets_the_layers_first', async () => {
    const copper = (layer: string, thickness = 0.035) => ({ layer, type: 'Copper', thickness });
    const core = (n: number, thickness: number, type = 'Core') => ({
      layer: `Dielectric ${n}`,
      type,
      thickness,
      sublayers: [],
    });
    // Four copper layers, the core's thickness following F.Cu's.
    viewer.stackupFor = (_old, next, rows) => {
      const top = rows.find((r) => r.layer === 'F.Cu')?.thickness ?? 0.035;
      return {
        impedance_controlled: false,
        board_thickness: 1.6,
        layers: next.includes('In1.Cu')
          ? [copper('F.Cu'), core(1, 0.1, 'PrePreg'), copper('In1.Cu'), core(2, 1.3 - top), copper('B.Cu')]
          : [copper('F.Cu'), core(1, 1.51), copper('B.Cu')],
      };
    };
    await session.show('physical_stackup');
    const read = fields('physical_stackup');
    session.change('physical_stackup', {
      ...read,
      layers: [{ ...read.layers[0], material: 'FR408HR' }],
    });
    session.setCopperCount(4);
    const rows = () => fields('physical_stackup').layers as any[];
    expect(rows().map((r) => r.layer)).toEqual([
      'F.Cu',
      'Dielectric 1',
      'In1.Cu',
      'Dielectric 2',
      'B.Cu',
    ]);
    // What was typed for a row that stays is kept, and its thickness spread again.
    expect(rows()[1]).toMatchObject({ material: 'FR408HR', type: 'PrePreg', thickness: 0.1 });
    session.change('physical_stackup', {
      ...fields('physical_stackup'),
      layers: rows().map((r) => (r.layer === 'In1.Cu' ? { ...r, thickness: 0.018 } : r)),
    });
    await session.ok();
    expect(batches()[0].commands).toEqual([
      { command: 'set_board_setup', page: 'board_editor_layers', fields: { copper_layers: 4 } },
      {
        command: 'set_board_setup',
        page: 'physical_stackup',
        fields: {
          layers: [
            { layer: 'Dielectric 1', material: 'FR408HR' },
            { layer: 'In1.Cu', thickness: 0.018 },
          ],
        },
      },
    ]);
  });

  it.each(['before', 'after'])(
    'a_technical_layer_turned_on_%s_the_stackup_is_read_gets_its_row',
    async (when) => {
      const paste = { layer: 'F.Paste', type: 'Top Solder Paste' };
      await session.show(when === 'before' ? 'board_editor_layers' : 'physical_stackup');
      const read = fields('board_editor_layers');
      // What the replica makes of the layers: the paste layer's row above the rest.
      viewer.stackupFor = (_old, next) => ({
        layers: [
          ...(next.includes('F.Paste') ? [paste] : []),
          { layer: 'Dielectric 1', type: 'Core', thickness: 1.4, sublayers: [] },
        ],
      });
      session.change('board_editor_layers', {
        ...read,
        layers: [...read.layers, { layer: 'F.Paste', enabled: true }],
      });
      await session.show('physical_stackup');
      const rows = fields('physical_stackup').layers as any[];
      expect(rows.map((r) => r.layer)).toEqual(['F.Paste', 'Dielectric 1']);
      // The other rows stay as they were read.
      expect(rows[1].thickness).toBe(1.51);
      await session.ok();
      expect((batches()[0].commands as any[]).map((c) => c.page)).toEqual(['board_editor_layers']);
    },
  );

  it('two_overlapping_loads_spread_the_stackup_once', async () => {
    // Each spread halves the thickness of the rows it is given.
    viewer.stackupFor = (_old, _next, rows) => {
      const given = rows.find((r) => r.layer === 'Dielectric 1')?.thickness ?? 1.51;
      return {
        layers: [{ layer: 'Dielectric 1', type: 'PrePreg', thickness: given / 2, sublayers: [] }],
      };
    };
    await session.show('board_editor_layers');
    const read = fields('board_editor_layers');
    session.change('board_editor_layers', withCopperCount(read, read, 4));
    await Promise.all([session.show('physical_stackup'), session.show('physical_stackup')]);
    expect((fields('physical_stackup').layers as any[])[0].thickness).toBe(0.755);
  });

  describe('the stackup is spread once', () => {
    // Each spread halves the thickness of the rows it is given.
    const thickness = () => (fields('physical_stackup').layers as any[])[0].thickness;
    const toFour = () => {
      const read = fields('board_editor_layers');
      session.change('board_editor_layers', withCopperCount(read, read, 4));
    };
    beforeEach(async () => {
      viewer.stackupFor = (_old, _next, rows) => {
        const given = rows.find((r) => r.layer === 'Dielectric 1')?.thickness ?? 1.51;
        return {
          layers: [{ layer: 'Dielectric 1', type: 'PrePreg', thickness: given / 2, sublayers: [] }],
        };
      };
      await session.show('board_editor_layers');
    });

    it('when_a_stackup_load_overlaps_a_board_finish_load', async () => {
      toFour();
      await Promise.all([session.show('physical_stackup'), session.show('board_finish')]);
      expect(thickness()).toBe(0.755);
    });

    it('when_a_board_finish_load_starts_before_the_stackup_load', async () => {
      toFour();
      await Promise.all([session.show('board_finish'), session.show('physical_stackup')]);
      expect(thickness()).toBe(0.755);
    });

    it('when_the_stackup_is_read_again_after_a_refusal', async () => {
      toFour();
      refused.add('physical_stackup');
      await session.show('physical_stackup');
      expect(get(session.state).pages.physical_stackup).toBeUndefined();
      await Promise.all([session.show('physical_stackup'), session.show('board_finish')]);
      expect(thickness()).toBe(0.755);
      await session.show('physical_stackup');
      expect(thickness()).toBe(0.755);
    });

    it('when_the_count_changes_after_the_stackup_was_read', async () => {
      const finish = hold('board_finish');
      const stackup = session.show('physical_stackup');
      const other = session.show('board_finish');
      await stackup;
      expect(thickness()).toBe(1.51);
      toFour();
      expect(thickness()).toBe(0.755);
      finish();
      await other;
      expect(thickness()).toBe(0.755);
    });
  });

  it('a_grid_the_page_did_not_have_is_sent_whole', () => {
    expect(changedFields({}, { layers: [{ layer: 'F.Cu', name: 'top' }] })).toEqual({
      layers: [{ layer: 'F.Cu', name: 'top' }],
    });
  });

  it('the_pages_left_out_show_what_they_wait_for', () => {
    const pages = flatPages().filter(({ node }) => node.page !== undefined);
    const noted = Object.fromEntries(
      pages.filter(({ node }) => node.note).map(({ node }) => [node.page, node.note]),
    );
    expect(noted).toMatchObject({
      constraints: 'waits for design rule checks',
      zones: 'waits for zones and teardrops',
      tuning_profiles: 'waits for routing',
    });
    const offered = pages.filter(({ node }) => !node.note).map(({ node }) => node.page);
    expect(offered).toEqual(Object.keys(PANELS));
  });

  it('a_family_opens_the_first_page_under_it', () => {
    const family = flatPages().find(({ node }) => node.title === 'Mask and Paste')!.node;
    expect(firstOffered(family)).toBe('solder_mask_paste');
  });
});
