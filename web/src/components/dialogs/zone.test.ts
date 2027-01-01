// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';

import * as actions from '../../lib/actions';
import type { ZoneSettings } from '../../lib/api';
import { BoardStore, type Described, type EditStart } from '../../lib/stores';
import { FakeLink, FakeViewer, MemoryStorage } from '../../lib/testing';
import { readZone, setHatched, submitZone, zoneChanges, type ZoneForm } from '../../lib/zone';

const shared = {
  layers: ['F.Cu'] as string[],
  name: '',
  locked: false,
  outline_display: 'hatched',
  hatch_pitch_mm: 0.5,
} as const;

const filled = {
  corner_smoothing: 'none',
  corner_radius_mm: 0,
  min_width_mm: 0.25,
  fill_mode: 'solid',
  hatch_orientation_deg: 0,
  hatch_width_mm: 0,
  hatch_gap_mm: 0,
  hatch_smoothing_level: 0,
  hatch_smoothing_amount: 0.1,
} as const;

/** A copper zone `c`, a zone on silk `s`, a rule area `r` and a thieving zone `h`. */
class ZoneViewer extends FakeViewer {
  zones: Record<string, ZoneSettings | undefined> = {
    c: {
      ...shared,
      ...filled,
      net: 'GND',
      clearance_mm: 0.5,
      pad_connection: 'thermal_reliefs',
      thermal_gap_mm: 0.5,
      spoke_width_mm: 0.5,
      island_removal: 'always',
      min_island_area_mm2: 10,
      hatch_offsets: [],
    },
    s: { ...shared, ...filled, layers: ['F.SilkS'] },
    r: {
      ...shared,
      keep_out: { tracks: true, vias: true, pads: false, zone_fills: false, footprints: false },
      placement: { enabled: false, source_type: 'sheet_name', source: '' },
    },
    h: undefined,
  };
  layerNames = ['F.Cu', 'B.Cu', 'F.SilkS'];
  others = Object.fromEntries(['c', 's', 'r', 'h'].map((id) => [id, { kind: 'zone' }]));

  describe(id: string, frame: string): Described {
    if (!(id in this.zones)) return super.describe(id, frame);
    return {
      id,
      kind: 'zone',
      approximate: false,
      properties: [{ name: 'Name', value: id === 's' ? 'taken' : '' }],
      zone_settings: this.zones[id],
    } as Described;
  }
  find() {
    return { items: [{ id: 's' }], truncated: false } as ReturnType<FakeViewer['find']>;
  }
}

let viewer: ZoneViewer;
let link: FakeLink;
let store: BoardStore;
let edit: EditStart;

beforeEach(() => {
  viewer = new ZoneViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
  edit = store.startEdit();
});

const read = (id = 'c') => readZone(viewer, id, edit.frame);

const changes = (id: string, change: (form: ZoneForm) => void) => {
  const form = read(id);
  change(form);
  return zoneChanges(viewer, read(id), form);
};

async function open(id: string) {
  store.selection.set([id]);
  await actions.properties(store);
  return get(store.dialog);
}

describe('the zone dialogs', () => {
  it('a_rule_area_opens_the_rule_area_dialog', async () => {
    expect(await open('r')).toMatchObject({ name: 'ruleAreaProperties', props: { id: 'r' } });
  });

  it('each_other_zone_opens_its_dialog', async () => {
    expect(await open('c')).toMatchObject({ name: 'copperZoneProperties' });
    expect(await open('s')).toMatchObject({ name: 'nonCopperZoneProperties' });
  });

  it('a_thieving_zone_says_where_to_edit_it', async () => {
    expect(await open('h')).toBeNull();
    expect(get(store.notice)?.text).toBe(
      'Edit copper-thieving parameters in the Properties panel.',
    );
  });

  it('sends_only_what_changed', () => {
    expect(changes('c', () => {})).toEqual({});
    expect(
      changes('c', (f) => {
        f.clearance = '0.3';
        f.net = '';
        f.name = 'taken';
      }),
    ).toEqual({ clearance_mm: 0.3, net: '', island_removal: 'never', name: 'taken_1' });
    expect(changes('r', (f) => (f.keepOut.pads = true))).toEqual({
      keep_out: { tracks: true, vias: true, pads: true, zone_fills: false, footprints: false },
    });
  });

  it('no_corner_smoothing_leaves_no_radius', () => {
    viewer.zones.c = { ...viewer.zones.c, corner_smoothing: 'fillet', corner_radius_mm: 1 };
    expect(changes('c', (f) => (f.smoothing = 'none'))).toEqual({
      corner_smoothing: 'none',
      corner_radius_mm: 0,
    });
  });

  it('takes_an_area_in_its_own_units', () => {
    expect(
      changes('c', (f) => {
        f.islands = 'below_area_limit';
        f.area = '4 mm2';
      }),
    ).toEqual({ island_removal: 'below_area_limit', min_island_area_mm2: 4 });
  });

  it('ok_on_a_rule_area_is_sent_with_nothing_changed', async () => {
    store.openDialog('ruleAreaProperties', { id: 'r' });
    await submitZone(store, read('r'), read('r'), edit);
    expect(link.commands).toMatchObject([{ command: 'set_zone_settings', id: 'r', settings: {} }]);
  });

  it('a_zone_just_hatched_gets_a_size', () => {
    expect(changes('s', (f) => setHatched(f, true))).toEqual({
      fill_mode: 'hatch',
      hatch_width_mm: 1,
      hatch_gap_mm: 1.5,
    });
  });

  it('ok_sends_one_command', async () => {
    store.openDialog('copperZoneProperties', { id: 'c' });
    const was = read();
    const form = read();
    form.minWidth = '0.4';
    await submitZone(store, was, form, edit);
    expect(link.commands).toMatchObject([
      {
        command: 'set_zone_settings',
        id: 'c',
        settings: { min_width_mm: 0.4 },
        include_locked: true,
      },
    ]);
  });

  it('refuses_a_zone_with_no_layer', async () => {
    const form = read();
    form.layers = [];
    expect(await submitZone(store, read(), form, edit)).toBe(false);
    expect(link.commands).toEqual([]);
  });
});
