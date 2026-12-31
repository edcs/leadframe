// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';

import { BoardStore } from '../../lib/stores';
import { FakeLink, FakeViewer, MemoryStorage } from '../../lib/testing';
import { movedRow, nextRow, sortedRows, withoutRow, withRow } from './grid';
import {
  assignmentMap,
  assignmentRows,
  colourMap,
  colourRows,
  matchingNets,
  renamedClass,
  withoutClass,
} from './netclasses';
import { BoardSetupSession } from './setup';

const PAGES: Record<string, Record<string, unknown>> = {
  pre_defined_sizes: {
    tracks: [{ width: 0.25 }],
    vias: [{ diameter: 0.6, hole: 0.3 }],
    differential_pairs: [],
  },
  net_classes: {
    classes: [{ name: 'Default', clearance: 0.2 }],
    patterns: [],
    assignments: {},
    net_colors: {},
  },
};

let viewer: FakeViewer;
let link: FakeLink;
let store: BoardStore;
let session: BoardSetupSession;

beforeEach(() => {
  link = new FakeLink();
  link.reply = async (envelope) =>
    envelope.command === 'get_board_setup'
      ? { page: envelope.page, fields: structuredClone(PAGES[envelope.page as string]) }
      : { revision: 3, changed: [] };
  viewer = new FakeViewer();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
  store.openDialog('boardSetup');
  session = new BoardSetupSession(store);
});

const fields = (page: string) => get(session.state).pages[page]!.fields;
const sent = () => link.commands.filter((c) => c.command === 'batch').map((c) => c.commands);

describe('the grid', () => {
  it('a_grid_row_added_and_removed_sends_the_whole_list', async () => {
    await session.show('pre_defined_sizes');
    const read = fields('pre_defined_sizes');
    session.change('pre_defined_sizes', {
      ...read,
      tracks: withRow(read.tracks, { width: 0.5 }),
      vias: withoutRow(read.vias, 0),
    });
    await session.ok();
    expect(sent()).toEqual([
      [
        {
          command: 'set_board_setup',
          page: 'pre_defined_sizes',
          fields: { tracks: [{ width: 0.25 }, { width: 0.5 }], vias: [] },
        },
      ],
    ]);
  });

  it('a_row_moves_within_the_grid_only', () => {
    expect(movedRow([1, 2, 3], 1, -1)).toEqual([2, 1, 3]);
    expect(movedRow([1, 2, 3], 0, -1)).toEqual([1, 2, 3]);
    expect(movedRow([1, 2, 3], 2, 1)).toEqual([1, 2, 3]);
  });

  it('sorting_drops_the_rows_with_no_first_value', () => {
    const rows = [
      { diameter: 0.8, hole: 0.4 },
      { diameter: null, hole: 0.1 },
      { diameter: 0.6, hole: 0.4 },
      { diameter: 0.6, hole: 0.3 },
    ];
    expect(sortedRows(rows, ['diameter', 'hole'])).toEqual([rows[3], rows[2], rows[0]]);
  });

  it('enter_moves_down_and_shift_enter_up_and_stops_at_the_ends', () => {
    expect(nextRow(0, 1, 3)).toBe(1);
    expect(nextRow(2, 1, 3)).toBeNull();
    expect(nextRow(0, -1, 3)).toBeNull();
  });
});

describe('net classes', () => {
  it('a_net_class_pattern_shows_the_nets_it_matches', () => {
    viewer.netList = ['VCC', 'GND', 'VCC_IN'].map((name) => ({ ...viewer.netList[0], name }));
    expect(matchingNets(viewer, 'VCC*')).toEqual(['VCC', 'VCC_IN']);
    expect(matchingNets(viewer, '')).toEqual([]);
  });

  it('net_colours_and_assignments_are_rows_and_go_back_as_maps', () => {
    const colours = { GND: 'rgb(0, 0, 0)' };
    expect(colourRows(colours)).toEqual([{ net: 'GND', color: 'rgb(0, 0, 0)' }]);
    expect(colourMap(colourRows(colours))).toEqual(colours);
    const assignments = { VCC: ['Power', 'HV'] };
    expect(assignmentRows(assignments)).toEqual([{ net: 'VCC', classes: 'Power, HV' }]);
    expect(assignmentMap([{ net: 'VCC', classes: ' Power,HV, ' }])).toEqual(assignments);
  });

  it('removing_a_class_gives_its_patterns_to_default', async () => {
    await session.show('net_classes');
    const read = fields('net_classes');
    const withClass = {
      ...read,
      classes: [{ name: 'Power' }, ...read.classes],
      patterns: [{ pattern: 'VCC', net_class: 'Power' }],
    };
    expect(withoutClass(withClass, 0)).toEqual({
      ...read,
      patterns: [{ pattern: 'VCC', net_class: 'Default' }],
    });
  });

  it('a_renamed_class_keeps_its_patterns', () => {
    const patterns = [
      { pattern: 'VCC', net_class: 'Power' },
      { pattern: 'GND', net_class: 'Default' },
    ];
    expect(renamedClass(patterns, 'Power', 'Supply')).toEqual([
      { pattern: 'VCC', net_class: 'Supply' },
      patterns[1],
    ]);
  });
});
