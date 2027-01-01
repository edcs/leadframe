// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';

import * as actions from '../../lib/actions';
import type { PadStack } from '../../lib/api';
import { MIXED } from '../../lib/panel';
import { BoardStore, type Described, type EditStart } from '../../lib/stores';
import { FakeLink, FakeViewer, MemoryStorage } from '../../lib/testing';
import {
  presetProperties,
  readTrackVia,
  setBackdrill,
  submitTrackVia,
  trackViaCommands,
  type TrackViaForm,
} from '../../lib/trackvia';

/** A track `t` and a via `v`. */
class CopperViewer extends FakeViewer {
  values: Record<string, Record<string, string>> = {
    t: {
      Net: 'VCC',
      Locked: 'false',
      Layer: 'F.Cu',
      Width: '0.25',
      'Start X': '1',
      'Start Y': '2',
      'End X': '3',
      'End Y': '4',
      Soldermask: 'false',
    },
    v: {
      Net: 'GND',
      Locked: 'false',
      'Automatically Update Net': 'true',
      'Position X': '5',
      'Position Y': '6',
      Hole: '0.3',
      'Via Type': 'Through',
      'Layer Top': 'F.Cu',
      'Layer Bottom': 'B.Cu',
      'Front Tenting': 'From board stackup',
      'Back Tenting': 'From board stackup',
      'Front Covering': 'From board stackup',
      'Back Covering': 'From board stackup',
      'Front Plugging': 'From board stackup',
      'Back Plugging': 'From board stackup',
      Capping: 'From board stackup',
      Filling: 'From board stackup',
      'Backdrill Mode': 'No backdrill',
    },
  };
  padstack: PadStack = {
    mode: 'normal',
    layers: [],
    copper_layers: [{ layer: 'F.Cu', shape: 'circle', size_mm: { x: 0.6, y: 0.6 } }],
    unconnected_layers: 'keep_all',
  };
  layerNames = ['F.Cu', 'B.Cu'];
  others = { t: { kind: 'track' }, v: { kind: 'via' } };

  describe(id: string, frame: string): Described {
    if (!(id in this.values)) return super.describe(id, frame);
    return {
      id,
      kind: id === 'v' ? 'via' : 'track',
      approximate: false,
      net: this.values[id].Net,
      properties: Object.entries(this.values[id]).map(([name, value]) => ({ name, value })),
      padstack: id === 'v' ? this.padstack : undefined,
    } as Described;
  }
}

let viewer: CopperViewer;
let link: FakeLink;
let store: BoardStore;
let edit: EditStart;

beforeEach(() => {
  viewer = new CopperViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
  store.openDialog('trackViaProperties', { ids: ['t', 'v'] });
  edit = store.startEdit();
});

const read = (ids = ['t', 'v']) => readTrackVia(viewer, ids, edit.frame);

const changed = (change: (form: TrackViaForm) => void) => {
  const form = read();
  change(form);
  return trackViaCommands(read(), form);
};

describe('the track and via dialog', () => {
  it('a_track_and_a_via_together_show_both_sections_with_mixed_values_blank', () => {
    const form = read();
    expect(form.tracks).toEqual(['t']);
    expect(form.vias).toEqual(['v']);
    expect(form.net).toBe(MIXED);
    expect(form.track.width).toBe('0.25');
    expect(form.via.diameters['F.Cu']).toBe('0.6');
    expect(form.via.preset).toBe('From rules');
    expect(trackViaCommands(form, read())).toEqual([]);
  });

  it('sends_each_section_to_its_own_items', () => {
    const commands = changed((f) => {
      f.track.width = '0.5';
      f.via.drill = '0.4';
      f.via.diameters['F.Cu'] = '0.8';
      f.locked = 'on';
    });
    expect(commands).toEqual([
      { command: 'set_properties', ids: ['t'], properties: { Width: 0.5 }, include_locked: true },
      { command: 'set_properties', ids: ['v'], properties: { Hole: 0.4 }, include_locked: true },
      {
        command: 'set_padstack',
        id: 'v',
        padstack: {
          mode: 'normal',
          layers: [],
          copper_layers: [{ layer: 'F.Cu', shape: 'circle', size_mm: { x: 0.8, y: 0.8 } }],
          unconnected_layers: 'keep_all',
        },
        include_locked: true,
      },
      {
        command: 'set_properties',
        ids: ['t', 'v'],
        properties: { Locked: true },
        include_locked: true,
      },
    ]);
  });

  it('sets_the_diameter_first_when_the_new_hole_needs_it', () => {
    const commands = changed((f) => {
      f.via.drill = '0.7';
      f.via.diameters['F.Cu'] = '1';
    });
    expect(Array.isArray(commands) && commands.map((c) => c.command)).toEqual([
      'set_padstack',
      'set_properties',
    ]);
  });

  it('a_preset_and_a_backdrill_set_their_properties', () => {
    const commands = changed((f) => {
      f.via.preset = 'Type VII (filled & capped)';
      setBackdrill(f, 'Backdrill bottom');
    });
    expect(Array.isArray(commands) && commands[0].properties).toEqual({
      ...presetProperties('Type VII (filled & capped)'),
      'Backdrill Mode': 'Backdrill bottom',
      'Bottom Backdrill Size': 0.33,
      'Bottom Backdrill Must-Cut': 'B.Cu',
    });
  });

  it('refuses_text_that_is_no_number', () => {
    expect(changed((f) => (f.track.width = 'wide'))).toEqual({ error: "wide isn't a number" });
  });

  it('a_net_change_that_would_short_warns_first', async () => {
    viewer.netChange = {
      shorting: ['GND'],
      pads: [{ id: 'p', reference: 'U1', number: '2' }],
      connected: ['t2'],
    };
    const was = read();
    const form = read();
    form.net = 'VCC';
    const asked: string[] = [];
    await submitTrackVia(store, was, form, edit, async (message) => {
      asked.push(message);
      expect(link.commands).toEqual([]);
      return false;
    });
    expect(asked).toEqual(['Applying these changes will short net VCC with GND.']);
    expect(link.commands).toEqual([]);
    expect(get(store.dialog)).toBeNull();
  });

  it('moves_the_joined_copper_and_pads_to_the_new_net', async () => {
    viewer.netChange = {
      shorting: [],
      pads: [{ id: 'p', reference: 'U1', number: '2' }],
      connected: ['t2'],
    };
    const was = read();
    const form = read();
    form.net = 'VCC';
    const asked: string[] = [];
    await submitTrackVia(store, was, form, edit, async (message) => {
      asked.push(message);
      return true;
    });
    expect(asked).toEqual(['Changing the net will also update U1 pad 2 to VCC.']);
    expect(link.commands[0]).toMatchObject({
      command: 'batch',
      commands: [
        {
          command: 'set_properties',
          ids: ['t', 'v', 't2', 'p'],
          properties: { Net: 'VCC' },
          include_locked: true,
        },
      ],
    });
  });

  it('e_opens_it_for_tracks_and_vias', async () => {
    store.closeDialog();
    store.selection.set(['t', 'v']);
    expect(await actions.properties(store)).toBe(true);
    expect(get(store.dialog)).toMatchObject({ name: 'trackViaProperties', props: { ids: ['t', 'v'] } });
  });
});
