// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';

import { BoardStore } from '../../lib/stores';
import { FakeLink, FakeViewer, MemoryStorage } from '../../lib/testing';
import {
  CleanupPreview,
  cleanupOptions,
  exchangeFields,
  exchangeForm,
  exchangeReport,
  LEAVE,
  rememberCleanup,
  textEditFields,
  textEditForm,
  trackEditFields,
  trackEditForm,
  unusedPadsFields,
  unusedPadsForm,
} from '../../lib/tools';

/** The footprint `a` came from `lib:R`. */
class LinkedViewer extends FakeViewer {
  describe(id: string, frame: string) {
    const detail = super.describe(id, frame);
    const link = { name: 'Library Link', value: 'lib:R' };
    return { ...detail, properties: [...(detail.properties ?? []), link] };
  }
}

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;

beforeEach(() => {
  viewer = new LinkedViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
});

describe('the cleanup dialog', () => {
  it('cleanup_options_clear_the_list_until_build_changes_runs_the_dry_run', async () => {
    const found = { id: 't', kind: 'track', reason: 'Remove duplicate track' };
    link.reply = async () => ({ changed: [], items: [found] });
    const preview = new CleanupPreview(store);
    const options = cleanupOptions(store);
    const empty = { busy: false, built: false, items: [], error: '' };
    // Nothing is asked until Build Changes.
    expect(get(preview.list)).toEqual(empty);
    expect(link.commands).toEqual([]);

    await preview.run(options);
    expect(link.commands).toEqual([
      {
        board: 'b',
        command: 'cleanup_tracks_and_vias',
        delete_shorts: true,
        delete_redundant_vias: true,
        delete_dangling_vias: true,
        merge_segments: true,
        delete_dangling: true,
        delete_tracks_in_pads: false,
        ignore_zone_fills: false,
        dry_run: true,
      },
    ]);
    expect(get(preview.list)).toEqual({ ...empty, built: true, items: [found] });

    preview.clear();
    expect(get(preview.list)).toEqual(empty);
    expect(link.commands).toHaveLength(1);
  });

  it('a_refused_dry_run_builds_nothing', async () => {
    link.reply = async () => {
      throw new Error('stale fill');
    };
    const preview = new CleanupPreview(store);
    await preview.run(cleanupOptions(store));
    expect(get(preview.list)).toEqual({ busy: false, built: false, items: [], error: 'stale fill' });
  });

  it('keeps_the_boxes_but_the_stored_fills_one_for_the_next_opening', () => {
    const options = cleanupOptions(store);
    rememberCleanup(store, { ...options, merge_segments: false, ignore_zone_fills: true });
    expect(cleanupOptions(store)).toEqual({ ...options, merge_segments: false });
  });

  it('an_answer_that_a_later_one_overtook_is_dropped', async () => {
    const answers: ((v: unknown) => void)[] = [];
    link.reply = () => new Promise((resolve) => answers.push(resolve));
    const preview = new CleanupPreview(store);
    const first = preview.run(cleanupOptions(store));
    const second = preview.run(cleanupOptions(store));
    await expect.poll(() => answers.length).toBe(1);
    answers[0]({ items: [{ id: 't', kind: 'track', reason: 'old' }] });
    await expect.poll(() => answers.length).toBe(2);
    expect(get(preview.list).busy).toBe(true);
    answers[1]({ items: [] });
    await Promise.all([first, second]);
    expect(get(preview.list)).toEqual({ busy: false, built: true, items: [], error: '' });
  });
});

describe('the exchange dialog', () => {
  it('exchange_update_mode_defaults_match_kicad', () => {
    const form = exchangeForm(store, 'update', ['a'], true);
    expect(form).toMatchObject({ match: 'selected', reference: 'U1', value: 'x', libId: 'lib:R' });
    expect(exchangeFields(form)).toEqual({
      command: 'exchange_footprints',
      mode: 'update',
      match: { ids: ['a'] },
      match_pad_positions: true,
      remove_extra_text: false,
      reset_text_layers: false,
      reset_text_effects: false,
      reset_text_positions: false,
      reset_text_content: false,
      reset_fabrication_attributes: false,
      reset_clearance_overrides: true,
      reset_3d_models: true,
      reset_transform: false,
    });
    // With nothing selected, update takes all and change goes by reference.
    expect(exchangeForm(store, 'update', [], false).match).toBe('all');
    const change = exchangeForm(store, 'change', [], false);
    expect(change.match).toBe('reference');
    expect(exchangeFields({ ...change, reference: 'R*', newLibId: ' lib:C ' })).toMatchObject({
      match: { reference: 'R*' },
      new_lib_id: 'lib:C',
      reset_text_layers: true,
      reset_fabrication_attributes: true,
      reset_transform: true,
    });
  });

  it('reports_each_footprint_in_kicads_words', () => {
    const one = { id: 'a', reference: 'R1', from: 'l:a', to: 'l:a', shifted: false };
    expect(
      exchangeReport('update', [
        { ...one, status: 'not_found' },
        { ...one, status: 'unchanged' },
        { ...one, status: 'updated', pads: { moved: 1, added: 0, removed: 0 } },
      ]).map((l) => l.text),
    ).toEqual([
      'Updated footprint R1 (l:a): *** library footprint not found ***',
      'Updated footprint R1 (l:a): (no changes)',
      'Updated footprint R1 (l:a): pads changed (1 moved, 0 added, 0 removed)',
    ]);
    expect(exchangeReport('change', [{ ...one, to: 'l:b', status: 'updated' }])[0].text).toBe(
      "Changed footprint R1 from 'l:a' to 'l:b': OK",
    );
  });
});

describe('the global edits', () => {
  it('the_global_edit_filter_sends_kicads_filter_fields', () => {
    const tracks = trackEditForm(store);
    const sizes = { tracks: [{ width: 0.3 }], vias: [{ diameter: 0.8, hole: 0.4 }] };
    expect(trackEditFields(tracks, ['t'], sizes)).toEqual({
      command: 'edit_tracks_and_vias',
      filter: {
        tracks: true,
        through_vias: true,
        microvias: true,
        blind_vias: true,
        buried_vias: true,
      },
      set: {},
      include_locked: true,
    });
    Object.assign(tracks, {
      netOn: true,
      net: 'GND',
      classOn: true,
      netClass: 'Default',
      layerOn: true,
      layer: 'B.Cu',
      widthOn: true,
      width: '0.25',
      viaOn: true,
      viaSize: '0.6',
      selectedOnly: true,
      newWidth: '0',
      newVia: '0',
    });
    expect(trackEditFields(tracks, ['t'], sizes)).toMatchObject({
      filter: {
        net: 'GND',
        net_class: 'Default',
        layer: 'B.Cu',
        track_width: 0.25,
        via_diameter: 0.6,
        selected_items: ['t'],
      },
      set: { track_width: 0.3, via_size: 0.8, via_drill: 0.4 },
    });
    expect(trackEditFields({ ...tracks, action: 'net_class' }, [], sizes)).toMatchObject({
      set: 'net_class',
    });
    expect(trackEditFields({ ...tracks, width: 'wide' }, [], sizes)).toEqual({
      error: '“wide” is not a number.',
    });

    const text = textEditForm(store);
    text.scope.references = true;
    Object.assign(text, {
      layerOn: true,
      referenceOn: true,
      reference: 'R*',
      footprintOn: true,
      footprint: 'lib:*',
      textWidth: '1.2',
      thickness: LEAVE,
      bold: 'off',
    });
    expect(textEditFields(text, [])).toEqual({
      command: 'edit_text_and_graphics',
      filter: {
        references: true,
        values: false,
        other_footprint_fields: false,
        footprint_graphics: false,
        footprint_text: false,
        footprint_dimensions: false,
        board_graphics: false,
        board_text: false,
        board_dimensions: false,
        layer: 'F.SilkS',
        reference: 'R*',
        footprint: 'lib:*',
      },
      set: { text_width: 1.2, bold: false },
      include_locked: true,
    });
  });
});

describe('remove unused pads', () => {
  it('sends_each_button_as_its_mode', () => {
    const form = { ...unusedPadsForm(store), vias: true };
    expect(unusedPadsFields(form, ['a'], false)).toEqual({
      command: 'remove_unused_pads',
      vias: true,
      pads: false,
      mode: 'keep_start_end',
      include_locked: true,
    });
    expect(unusedPadsFields({ ...form, keepOutside: false }, [], false).mode).toBe('remove_all');
    expect(unusedPadsFields({ ...form, selectedOnly: true }, ['a'], true)).toMatchObject({
      ids: ['a'],
      mode: 'restore',
    });
  });
});
