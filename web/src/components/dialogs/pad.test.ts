// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';

import * as actions from '../../lib/actions';
import type { PadStack } from '../../lib/api';
import {
  editLayers,
  padCommands,
  readPad,
  rebasePad,
  setMode,
  setShape,
  setType,
  submitPad,
  TRAP_AXES,
  type PadForm,
} from '../../lib/pad';
import { BoardStore, type Described, type EditStart } from '../../lib/stores';
import { FakeLink, FakeViewer, MemoryStorage } from '../../lib/testing';
import { CommandError } from '../../lib/ws';

/** A round through-hole pad `p` of footprint `a`. */
class PadViewer extends FakeViewer {
  values: Record<string, string> = {
    'Pad Type': 'Through-hole',
    'Pad Number': '2',
    Net: 'GND',
    'Position X': '10',
    'Position Y': '20',
    Orientation: '0',
    'Hole Shape': 'Round',
    'Hole Size X': '1.2',
    'Copper Layers': 'All copper layers',
    'Fabrication Property': 'None',
    'Simulation Electrical Type': 'None',
    'Zone Connection Style': 'Inherited',
    'Thermal Relief Spoke Angle': '90',
  };
  padstack: PadStack = {
    mode: 'normal',
    layers: ['*.Cu', 'F.Mask', 'B.Mask'],
    copper_layers: [
      {
        layer: 'F.Cu',
        shape: 'circle',
        size_mm: { x: 2.4, y: 2.4 },
        corner_rounding_ratio: 0.25,
        chamfer_ratio: 0.2,
      },
    ],
  };
  layerNames = ['F.Cu', 'B.Cu', 'F.Mask', 'B.Mask'];

  describe(id: string, frame: string): Described {
    if (id !== 'p') return super.describe(id, frame);
    return {
      ...super.describe(id, frame),
      owner: 'a',
      properties: Object.entries(this.values).map(([name, value]) => ({ name, value })),
      padstack: this.padstack,
    };
  }
}

let viewer: PadViewer;
let link: FakeLink;
let store: BoardStore;
let edit: EditStart;

beforeEach(() => {
  viewer = new PadViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
  store.openDialog('padProperties', { id: 'p' });
  edit = store.startEdit();
});

const read = () => readPad(viewer, 'p', edit.frame);
const commandsOf = (change: (form: PadForm) => void) => {
  const form = read();
  change(form);
  const commands = padCommands(read(), form);
  if (!Array.isArray(commands)) throw new Error(commands.error);
  return commands as unknown as Record<string, any>[];
};
const stackOf = (change: (form: PadForm) => void) =>
  commandsOf(change).find((c) => c.command === 'set_pad_padstack')!.padstack as PadStack;

describe('the pad properties dialog', () => {
  it('e_on_a_pad_opens_its_dialog', async () => {
    store.closeDialog();
    store.select(['p']);
    expect(await actions.properties(store)).toBe(true);
    expect(get(store.dialog)).toMatchObject({ name: 'padProperties', props: { id: 'p' } });
  });

  it('switching_to_front_inner_back_shows_three_shape_editors', () => {
    const form = read();
    expect(editLayers(form).map((l) => l.label)).toEqual(['F.Cu']);
    setMode(form, 'front_inner_back');
    expect(editLayers(form).map((l) => l.label)).toEqual(['F.Cu', 'Inner Layers', 'B.Cu']);
    expect(form.editLayer).toBe('F.Cu');
    // Each starts as the front's shape, and is edited by itself.
    expect(form.shapes['B.Cu']).toEqual(form.shapes['F.Cu']);
    form.editLayer = 'B.Cu';
    setShape(form, 'rectangle');
    expect(form.shapes['F.Cu'].choice).toBe('circle');

    const commands = padCommands(read(), form);
    expect(commands).toMatchObject([
      {
        command: 'set_pad_padstack',
        padstack: {
          mode: 'front_inner_back',
          copper_layers: [
            { layer: 'F.Cu', shape: 'circle' },
            { layer: 'In1.Cu', shape: 'circle' },
            { layer: 'B.Cu', shape: 'rectangle' },
          ],
        },
      },
    ]);
  });

  it('custom_mode_has_an_editor_for_every_copper_layer', () => {
    const form = read();
    setMode(form, 'custom');
    expect(editLayers(form).map((l) => l.value)).toEqual(['F.Cu', 'B.Cu']);
  });

  it('changing_the_pad_type_to_smd_sets_kicads_smd_layer_set', () => {
    const commands = commandsOf((form) => setType(form, 'smd', read()));
    expect(commands.map((c) => c.command)).toEqual(['set_properties', 'set_pad_padstack']);
    expect(commands[0].properties).toEqual({ 'Pad Type': 'SMD' });
    expect(commands[1].padstack).toMatchObject({
      mode: 'normal',
      layers: ['F.Cu', 'F.Paste', 'F.Mask'],
    });
  });

  it('each_type_has_its_layers_hole_and_connection', () => {
    const was = read();
    const form = read();
    setType(form, 'npth', was);
    expect(form).toMatchObject({ number: '', net: '', holeX: '1.2' });
    expect(stackOf((f) => setType(f, 'npth', was)).layers).toEqual([
      'F.Cu',
      'B.Cu',
      'F.Mask',
      'B.Mask',
    ]);
    setType(form, 'aperture', was);
    expect(form).toMatchObject({ holeX: '0', number: '' });
    expect(stackOf((f) => setType(f, 'aperture', was)).layers).toEqual(['F.Paste']);
    setType(form, 'pth', was);
    expect(form).toMatchObject({ holeX: '1.2', number: '2', net: 'GND' });
    expect(stackOf((f) => setType(f, 'conn', was)).layers).toEqual(['F.Cu', 'F.Mask']);
  });

  it('a_shape_chosen_gets_kicads_defaults', () => {
    const form = read();
    form.shapes['F.Cu'].corner = '0';
    form.shapes['F.Cu'].chamfer = '0';
    setShape(form, 'roundrect');
    // A quarter of a millimetre on a 2.4 mm pad.
    expect(form.shapes['F.Cu'].corner).toBe('10.4167');
    expect(form.spokeAngle).toBe('90');
    setShape(form, 'chamfered');
    expect(form.shapes['F.Cu']).toMatchObject({ chamfer: '20', corners: { top_left: true } });
    expect(padCommands(read(), form)).toMatchObject([
      {
        padstack: {
          copper_layers: [{ shape: 'chamfered_rect', corner_rounding_ratio: 0, chamfer_ratio: 0.2 }],
        },
      },
    ]);
    setShape(form, 'circle');
    expect(form.spokeAngle).toBe('45');
  });

  it('the_boxes_send_the_names_a_board_file_has', () => {
    viewer.padstack.layers = ['*.Cu', 'F.SilkS', 'F.Mask'];
    viewer.layerNames = ['F.Cu', 'B.Cu', 'F.SilkS', 'F.Mask'];
    const form = read();
    expect(form.tech).toEqual(['F.SilkS', 'F.Mask']);
    form.tech.push('Dwgs.User');
    expect(padCommands(read(), form)).toMatchObject([
      { padstack: { layers: ['*.Cu', 'F.SilkS', 'F.Mask', 'Dwgs.User'] } },
    ]);
  });

  it('a_trapezoid_opens_vertical_and_each_axis_sends_its_delta', () => {
    const delta = (axis?: string) =>
      stackOf((form) => {
        setShape(form, 'trapezoid');
        form.shapes['F.Cu'].trapDelta = '0.3';
        const chosen = TRAP_AXES.find((a) => a.label === axis);
        if (chosen) form.shapes['F.Cu'].trapAxis = chosen.value;
      }).copper_layers[0].trapezoid_delta_mm;
    // KiCad's choice for a pad with no delta, or a vertical one.
    expect(read().shapes['F.Cu'].trapAxis).toBe('y');
    expect(delta()).toEqual({ x: 0, y: 0.3 });
    expect(delta('Horizontal')).toEqual({ x: 0.3, y: 0 });
    expect(delta('Vertical')).toEqual({ x: 0, y: 0.3 });
    viewer.padstack.copper_layers[0].trapezoid_delta_mm = { x: 0.2, y: 0 };
    expect(read().shapes['F.Cu']).toMatchObject({ trapAxis: 'x', trapDelta: '0.2' });
  });

  it('a_type_without_padstack_controls_keeps_the_mode', () => {
    const was = read();
    const form = read();
    setMode(form, 'front_inner_back');
    form.editLayer = 'B.Cu';
    setType(form, 'smd', was);
    expect(form).toMatchObject({ mode: 'front_inner_back', editLayer: 'F.Cu' });
  });

  it('a_size_typed_for_a_circle_is_both_its_sizes', () => {
    const stack = stackOf((form) => (form.shapes['F.Cu'].width = '3'));
    expect(stack.copper_layers[0].size_mm).toEqual({ x: 3, y: 3 });
  });

  it('ok_with_no_change_sends_nothing', async () => {
    const form = read();
    form.x = '10.0';
    expect(await submitPad(store, read(), form, edit)).toBe(true);
    expect(link.commands).toEqual([]);
    expect(get(store.dialog)).toBeNull();
  });

  it('a_changed_number_alone_leaves_the_padstack', async () => {
    const form = read();
    form.number = '7';
    await submitPad(store, read(), form, edit);
    expect(link.commands).toEqual([
      {
        board: 'b',
        expected_revision: 2,
        command: 'batch',
        commands: [
          {
            command: 'set_properties',
            ids: ['p'],
            properties: { 'Pad Number': '7' },
            include_locked: true,
          },
        ],
      },
    ]);
  });

  it('a_pad_check_failure_keeps_the_dialog_open_with_kicads_message', async () => {
    const message = 'p: Error: Pad must have a positive size';
    link.reply = () => Promise.reject(new CommandError({ code: 'invalid_argument', message }));
    const form = read();
    form.shapes['F.Cu'].width = '0';
    expect(await submitPad(store, read(), form, edit)).toBe(false);
    expect(get(store.dialog)).toMatchObject({
      name: 'padProperties',
      error: expect.stringContaining('Pad must have a positive size'),
    });
  });

  it('a_refused_number_is_said_and_nothing_sent', async () => {
    const form = read();
    form.shapes['F.Cu'].width = 'wide';
    expect(await submitPad(store, read(), form, edit)).toBe(false);
    expect(get(store.dialog)?.error).toBe("'wide' is not a number.");
    expect(link.commands).toEqual([]);
  });

  it('a_change_elsewhere_to_the_pad_is_refused_again', () => {
    const was = read();
    viewer.values['Pad Number'] = '9';
    viewer.rev = 3;
    expect(rebasePad(store, was, edit).message).toContain('pad');
  });
});
