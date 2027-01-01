import { get } from 'svelte/store';
import { beforeEach, describe, expect, it } from 'vitest';

import type { PropertyInfo, PropertyList } from './api';
import { MIXED, nothingToSend, panelRows, positionCommands, sameAsShown, type PanelItem, type Placed } from './panel';
import { BoardStore, type Described } from './stores';
import { FakeLink, FakeViewer, MemoryStorage } from './testing';
import { CommandError } from './ws';

const info = (name: string, type: string, more: Partial<PropertyInfo> = {}): PropertyInfo => ({
  name,
  group: 'Basic Properties',
  type,
  choices: [],
  read_only: false,
  shown: true,
  ...more,
});

function item(
  kind: string,
  properties: [PropertyInfo, string | undefined][],
  geometry?: Described['geometry'],
): PanelItem {
  return {
    detail: {
      id: kind,
      kind,
      geometry,
      properties: properties.flatMap(([p, value]) => (value === undefined ? [] : [{ name: p.name, value }])),
    } as Described,
    props: { kind, properties: properties.map(([p]) => p) } as PropertyList,
  };
}

const locked = info('Locked', 'bool');
const net = info('Net', 'net');
const width = info('Width', 'length', { unit: 'mm' });
const track = (w: string, n = 'GND') =>
  item('track', [
    [locked, 'false'],
    [net, n],
    [width, w],
    [info('Start X', 'coord', { group: 'Position', unit: 'mm' }), '1'],
  ]);
const via = item('via', [
  [locked, 'false'],
  [net, 'GND'],
  [info('Diameter', 'length', { unit: 'mm' }), '0.6'],
]);

const rows = (items: PanelItem[]) => panelRows(items).flatMap((g) => g.rows);
const row = (items: PanelItem[], name: string) => rows(items).find((r) => r.name === name);

describe('panelRows', () => {
  it('a_track_and_a_via_show_only_their_common_properties', () => {
    const groups = panelRows([track('0.25'), via]);
    expect(groups.map((g) => g.name)).toEqual(['Basic Properties']);
    expect(groups[0].rows.map((r) => r.name)).toEqual(['Locked', 'Net']);
  });

  it('groups_and_orders_them_as_the_tables_list_them', () => {
    expect(panelRows([track('0.25')]).map((g) => [g.name, g.rows.map((r) => r.name)])).toEqual([
      ['Basic Properties', ['Locked', 'Net', 'Width']],
      ['Position', ['Start X']],
    ]);
    expect(panelRows([])).toEqual([]);
  });

  it('two_tracks_of_different_widths_show_width_as_mixed_and_one_net_once', () => {
    const items = [track('0.25'), track('0.4')];
    expect(row(items, 'Width')).toMatchObject({ mixed: true, value: undefined });
    expect(rows(items).filter((r) => r.name === 'Net')).toEqual([
      expect.objectContaining({ mixed: false, value: 'GND' }),
    ]);
  });

  it('a_value_only_some_items_have_set_is_mixed', () => {
    const clearance = info('Clearance Override', 'length', { unit: 'mm' });
    const pad = (v?: string) => item('pad', [[clearance, v]]);
    expect(row([pad(), pad()], 'Clearance Override')).toMatchObject({ mixed: false, value: undefined });
    expect(row([pad('0.2'), pad()], 'Clearance Override')).toMatchObject({ mixed: true });
  });

  it('a_hidden_property_isnt_shown_and_a_read_only_one_cant_be_edited', () => {
    const hidden = info('Teardrops', 'bool', { shown: false });
    const length = info('Length', 'length', { read_only: true });
    const a = item('track', [
      [hidden, 'true'],
      [length, '2'],
      [width, '1'],
    ]);
    expect(row([a], 'Teardrops')).toBeUndefined();
    expect(row([a], 'Length')?.readOnly).toBe(true);
    expect(row([a], 'Width')?.readOnly).toBe(false);
    // Hidden on one of the selection, hidden; read-only on one, read-only.
    const shown = item('track', [
      [{ ...hidden, shown: true }, 'true'],
      [{ ...length, read_only: false }, '2'],
      [{ ...width, read_only: true }, '1'],
    ]);
    expect(row([shown, a], 'Teardrops')).toBeUndefined();
    expect(row([shown, a], 'Length')?.readOnly).toBe(true);
    expect(row([shown, a], 'Width')?.readOnly).toBe(true);
  });

  it('a_layer_property_offers_its_choices_in_kicads_order', () => {
    const layer = info('Layer', 'layer', { choices: ['F.Cu', 'In1.Cu', 'B.Cu'] });
    const on = (name: string) => item('track', [[layer, name]]);
    expect(row([on('B.Cu'), on('F.Cu')], 'Layer')?.choices).toEqual(['F.Cu', 'In1.Cu', 'B.Cu']);
    // Properties of one name whose lists differ aren't one property, as KiCad drops them.
    const other = item('footprint', [[{ ...layer, choices: ['F.Cu', 'B.Cu'] }, 'F.Cu']]);
    expect(row([on('F.Cu'), other], 'Layer')).toBeUndefined();
  });

  it('drops_a_name_that_is_a_user_field_on_one_item_and_a_property_of_another', () => {
    const field = info('Text', 'text', { dynamic: true });
    const own = info('Text', 'text');
    const footprint = item('footprint', [[field, 'a']]);
    const text = item('text', [[own, 'a']]);
    expect(row([footprint], 'Text')?.value).toBe('a');
    expect(row([footprint, footprint], 'Text')?.value).toBe('a');
    expect(row([footprint, text], 'Text')).toBeUndefined();
    expect(row([text, footprint], 'Text')).toBeUndefined();
  });

  it('gives_one_track_its_segment_length_after_the_width', () => {
    const geometry = { type: 'segment', length_mm: 2.5 } as Described['geometry'];
    const one = item('track', [[width, '0.25'], [net, 'GND']], geometry);
    expect(rows([one]).map((r) => r.name)).toEqual(['Width', 'Segment Length', 'Net']);
    expect(row([one], 'Segment Length')).toMatchObject({ readOnly: true, value: '2.5', unit: 'mm' });
    expect(row([one, one], 'Segment Length')).toBeUndefined();
  });
});

describe('BoardStore.setProperties', () => {
  let viewer: FakeViewer;
  let link: FakeLink;
  let store: BoardStore;
  const change = (revision: number) =>
    store.handleFrame({ type: 'change_set', board: 'b', revision, origin: { kind: 'agent', client: 'x' }, items: [] } as never);
  const sent = () => link.commands.map(({ board: _b, frame: _f, ...c }) => c);

  beforeEach(() => {
    viewer = new FakeViewer();
    link = new FakeLink();
    store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
    store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
  });

  it('sends_one_conditional_set_properties_in_the_panels_frame', async () => {
    store.setYUp(true);
    await store.setProperties(['a', 'p'], { Width: 0.3 });
    expect(link.commands).toEqual([
      {
        board: 'b',
        command: 'set_properties',
        ids: ['a', 'p'],
        properties: { Width: 0.3 },
        expected_revision: 2,
        frame: { origin: 'page', y_up: true },
      },
    ]);
  });

  it('expects_the_revision_the_edit_started_from', async () => {
    const edit = store.startEdit();
    change(3);
    link.reply = async () => {
      throw new CommandError({ code: 'revision_mismatch', message: 'stale', current_revision: 3 });
    };
    expect(await store.setProperties(['a'], { Width: 1 }, { edit })).toBe(false);
    expect(sent()[0].expected_revision).toBe(2);
    expect(get(store.notice)?.text).toContain('The board changed while you were editing.');
  });

  it('counts_this_clients_own_edits_made_meanwhile', async () => {
    let revision = 2;
    link.reply = async () => ({ revision: ++revision });
    const edit = store.startEdit();
    const first = store.setProperties(['a'], { Locked: true });
    const second = store.setProperties(['a'], { Width: 1 }, { edit });
    await Promise.all([first, second]);
    expect(sent().map((c) => c.expected_revision)).toEqual([2, 3]);
    store.endEdit(edit);
  });

  it('asks_for_new_nets_only_when_told_to', async () => {
    await store.setProperties(['a'], { Net: 'NEW' }, { createNets: true });
    expect(sent()[0]).toMatchObject({ create_nets: true });
  });

  it('describes_every_selected_item_for_the_panel', () => {
    viewer.described = {
      p: [{ name: 'Locked', group: 'Basic Properties', type: 'bool', choices: [], read_only: false }],
      t: [{ name: 'Locked', group: 'Basic Properties', type: 'bool', choices: [], read_only: false }],
    };
    store.select(['p', 't']);
    expect(get(store.panel).flatMap((g) => g.rows.map((r) => r.name))).toEqual(['Locked']);
    store.select([]);
    expect(get(store.panel)).toEqual([]);
  });
});

describe('sameAsShown', () => {
  it('compares a typed value with the boards, not with what was last typed', () => {
    expect(sameAsShown('0.5', '0.5 mm', 'length')).toBe(true);
    expect(sameAsShown('0.5', '0.7 mm', 'length')).toBe(false);
    expect(sameAsShown('90', '90°', 'angle')).toBe(true);
    expect(sameAsShown('0', '', 'length')).toBe(false);
    expect(sameAsShown('', '', 'length')).toBe(true);
    expect(sameAsShown('0.5', MIXED, 'length')).toBe(false);
    expect(sameAsShown('GND', 'GND', 'net')).toBe(true);
    expect(sameAsShown('1', '1.0', 'text')).toBe(false);
  });
});

describe('nothingToSend', () => {
  // Typing in a mixed field and undoing it puts the placeholder back, with the field dirty.
  it('never_sends_the_mixed_placeholder', () => {
    for (const type of ['text', 'net', 'length', 'int']) {
      for (const pending of [false, true]) {
        expect(nothingToSend(MIXED, MIXED, type, pending)).toBe(true);
      }
    }
  });

  it('takes_no_value_as_the_boards_while_one_is_on_its_way', () => {
    expect(nothingToSend('a', 'a', 'text', false)).toBe(true);
    expect(nothingToSend('a', 'a', 'text', true)).toBe(false);
  });
});

describe('positionCommands', () => {
  const pad = (id: string, footprint: string, x: number): Placed => ({ id, footprint, pad: true, x, y: 0 });
  const other = (id: string, x: number): Placed => ({ id, footprint: null, pad: false, x, y: 0 });
  const move = (id: string, dx: number) => ({ command: 'move_items', ids: [id], dx, dy: 0 });

  it('moves a pads footprint, the delta accumulating over its pads as KiCads loop does', () => {
    // The first pad takes the footprint 9 along; the second is then at 12, and takes it 2 back.
    expect(positionCommands([pad('p1', 'f', 1), pad('p2', 'f', 3)], 'Position X', 10)).toEqual([move('f', 7)]);
    expect(positionCommands([pad('p1', 'f', 1), pad('q', 'g', 4)], 'Position X', 10)).toEqual([
      move('f', 9),
      move('g', 6),
    ]);
    expect(positionCommands([pad('p1', 'f', 10)], 'Position X', 10)).toEqual([]);
  });

  it('sets the other items, a selected footprint before its pad', () => {
    expect(
      positionCommands([other('v', 2), other('f', 5), pad('p1', 'f', 6), other('w', 3)], 'Position X', 10),
    ).toEqual([
      { command: 'set_properties', ids: ['v', 'f'], properties: { 'Position X': 10 } },
      // The footprint at 10 has carried its pad to 11.
      move('f', -1),
      { command: 'set_properties', ids: ['w'], properties: { 'Position X': 10 } },
    ]);
  });

  it('moves along Y alone for Position Y', () => {
    expect(positionCommands([pad('p1', 'f', 1)], 'Position Y', 2.5)).toEqual([
      { command: 'move_items', ids: ['f'], dx: 0, dy: 2.5 },
    ]);
  });
});

describe('a stale zone fill', () => {
  const zone = (fill_stale: boolean): PanelItem => {
    const it = item('zone', [[locked, 'false']]);
    return { ...it, detail: { ...it.detail, fill_stale } };
  };
  const row = (items: PanelItem[]) =>
    panelRows(items)
      .flatMap((g) => g.rows)
      .find((r) => r.name === 'Fill Out of Date');

  it('has a read-only row, for one zone or for several that are all stale', () => {
    expect(row([zone(true)])).toMatchObject({ value: 'Yes', readOnly: true });
    expect(row([zone(true), zone(true)])).toMatchObject({ value: 'Yes' });
  });

  it('has none for a fill that is current, or where one of the items is', () => {
    expect(row([zone(false)])).toBeUndefined();
    expect(row([zone(true), zone(false)])).toBeUndefined();
  });
});
