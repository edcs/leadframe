// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';

import * as actions from '../../lib/actions';
import {
  addField,
  addModel,
  deleteField,
  footprintCommands,
  modelsOf,
  readFootprint,
  rebaseFootprint,
  removeModel,
  submitFootprint,
  type FootprintForm,
} from '../../lib/footprint';
import { BoardStore, type Described, type EditStart } from '../../lib/stores';
import { FakeLink, FakeViewer, MemoryStorage } from '../../lib/testing';
import { CommandError } from '../../lib/ws';

const LAYERS = ['F.Cu', 'F.SilkS', 'F.Fab', 'B.Fab'];
const FIELDS = ['Reference', 'Value', 'Datasheet', 'Description', 'MPN'];
const TEXTS: Record<string, string> = { Reference: 'U1', Value: 'x', MPN: 'abc' };

const property = (name: string, value: string) => ({ name, value });

/** A footprint `a` with its fields, each an item of its own, `f-<name>`. */
class FootprintViewer extends FakeViewer {
  values: Record<string, string> = {
    'Position X': '10',
    'Position Y': '20',
    Locked: 'false',
    Layer: 'F.Cu',
    Orientation: '0',
    Height: '0',
    'Library Link': 'Lib:Part',
    'Footprint Type': 'SMD',
    'Not in Schematic': 'false',
    'Exclude From Position Files': 'false',
    'Exclude From Bill of Materials': 'false',
    'Exclude From Simulation': 'false',
    'Do not Populate': 'false',
    'Zone Connection Style': 'Inherited',
  };
  models = [{ filename: 'a.step', show: true, opacity: 1, offset: [0, 0, 0], scale: [1, 1, 1], rotation: [0, 0, 90] }];

  describe(id: string, frame: string): Described {
    if (id === 'a') {
      return {
        ...super.describe(id, frame),
        properties: Object.entries(this.values).map(([name, value]) => property(name, value)),
        models: this.models as Described['models'],
        fields: FIELDS.map((name) => ({ id: `f-${name}`, name, mandatory: name !== 'MPN' })),
      };
    }
    if (!id.startsWith('f-')) return super.describe(id, frame);
    const name = id.slice(2);
    return {
      id,
      kind: 'field',
      sexpr: null,
      properties: [
        property('Layer', 'F.Fab'),
        property('Text', TEXTS[name] ?? ''),
        property('Auto Thickness', 'false'),
        property('Thickness', '0.15'),
        property('Visible', name === 'MPN' ? 'false' : 'true'),
        property('Width', '1'),
        property('Height', '1'),
      ],
    };
  }

  describe_properties(id: string) {
    const layer = { name: 'Layer', group: 'Basic Properties', type: 'layer', choices: LAYERS, read_only: false };
    return { kind: 'field', properties: id === 'a' ? [] : [layer] };
  }
}

let viewer: FootprintViewer;
let link: FakeLink;
let store: BoardStore;
let edit: EditStart;

beforeEach(() => {
  viewer = new FootprintViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
  store.openDialog('footprintProperties', { id: 'a' });
  edit = store.startEdit();
});

const read = () => readFootprint(viewer, 'a', edit.frame);
const field = (form: FootprintForm, name: string) => form.fields.find((f) => f.name === name)!;
/** The commands OK sends for a form changed by `change`. */
const changed = (change: (form: FootprintForm) => void) => {
  const form = read();
  change(form);
  const commands = footprintCommands(read(), form);
  if (!Array.isArray(commands)) throw new Error(commands.error);
  return commands;
};
const refused = (change: (form: FootprintForm) => void) => {
  const form = read();
  change(form);
  const commands = footprintCommands(read(), form);
  return Array.isArray(commands) ? null : commands.error;
};

describe('the footprint properties dialog', () => {
  it('lists_the_mandatory_fields_first_with_their_values', () => {
    const form = read();
    expect(form.fields.map((f) => f.name)).toEqual(FIELDS);
    expect(field(form, 'Value')).toMatchObject({ text: 'x', visible: true, width: '1', thickness: '0.15', layer: 'F.Fab' });
    // KiCad shows no height as an empty field.
    expect(form.height).toBe('');
    // KiCad's 3D Models page turns the other way from the board file.
    expect(form.models[0].rotation).toEqual(['0', '0', '-90']);
  });

  it('ok_with_no_change_sends_nothing', async () => {
    const form = read();
    // The same number written another way is no change.
    form.x = '10.0';
    expect(await submitFootprint(store, read(), form, edit)).toBe(true);
    expect(link.commands).toEqual([]);
    expect(get(store.dialog)).toBeNull();
  });

  it('a_renamed_value_and_a_new_field_go_in_one_batch', async () => {
    const form = read();
    field(form, 'Value').text = '10k';
    addField(form);
    const added = form.fields.at(-1)!;
    expect(added).toMatchObject({ name: 'Field5', visible: false, layer: 'F.Fab' });
    added.name = 'Supplier';
    added.text = 'Acme';
    await submitFootprint(store, read(), form, edit);
    expect(link.commands).toEqual([
      {
        board: 'b',
        expected_revision: 2,
        command: 'batch',
        commands: [
          { command: 'set_properties', ids: ['f-Value'], properties: { Text: '10k' }, include_locked: true },
          {
            command: 'add_items',
            items: [{ kind: 'field', parent: 'a', properties: { Name: 'Supplier', Text: 'Acme' } }],
          },
        ],
      },
    ]);
  });

  it('the_mandatory_fields_cant_be_deleted', () => {
    const form = read();
    for (let row = 0; row < 4; row++) {
      expect(deleteField(form, row)).toBe('The first 4 fields are mandatory.');
    }
    expect(form.fields.map((f) => f.name)).toEqual(FIELDS);
    expect(deleteField(form, 4)).toBe('');
    expect(footprintCommands(read(), form)).toEqual([
      { command: 'delete_items', ids: ['f-MPN'], include_locked: true, remove_fields: true },
    ]);
  });

  it('a_field_is_removed_before_one_of_its_name_is_added', () => {
    const commands = changed((form) => {
      deleteField(form, 4);
      addField(form);
      form.fields.at(-1)!.name = 'MPN';
    });
    expect(commands.map((c) => c.command)).toEqual(['delete_items', 'add_items']);
  });

  it('a_new_field_taken_out_again_sends_nothing', () => {
    expect(
      changed((form) => {
        addField(form);
        deleteField(form, form.fields.length - 1);
      }),
    ).toEqual([]);
  });

  it('the_footprint_goes_first_and_the_side_after_the_fields', () => {
    const commands = changed((form) => {
      form.locked = true;
      form.orientation = '90';
      form.side = 'B.Cu';
      form.clearance = '0.3';
      form.paste = '-0.1mm - 5%';
      form.zone = 'Solid';
      form.dnp = true;
      field(form, 'MPN').visible = true;
    });
    expect(commands).toEqual([
      {
        command: 'set_properties',
        ids: ['a'],
        properties: {
          Locked: true,
          Orientation: 90,
          'Do not Populate': true,
          'Clearance Override': 0.3,
          'Solderpaste Margin Override': -0.1,
          'Solderpaste Margin Ratio Override': -0.05,
          'Zone Connection Style': 'Solid',
        },
        include_locked: true,
      },
      { command: 'set_properties', ids: ['f-MPN'], properties: { Visible: true }, include_locked: true },
      // KiCad flips the footprint once its fields are as typed.
      { command: 'set_properties', ids: ['a'], properties: { Layer: 'B.Cu' }, include_locked: true },
    ]);
  });

  it('a_cleared_override_is_null_and_a_cleared_height_is_zero', () => {
    viewer.values['Clearance Override'] = '0.2';
    viewer.values['Solderpaste Margin Ratio Override'] = '-0.05';
    viewer.values.Height = '1.5';
    expect(read().paste).toBe('-5%');
    const [command] = changed((form) => {
      form.clearance = '';
      form.paste = '';
      form.height = '';
    });
    expect(command.properties).toEqual({
      Height: 0,
      'Clearance Override': null,
      'Solderpaste Margin Ratio Override': null,
    });
  });

  it('refuses_what_kicads_dialog_refuses', () => {
    expect(refused((f) => (f.x = 'abc'))).toBe('“abc” is not a number.');
    expect(refused((f) => (f.clearance = '-1'))).toBe('Pad clearance must be at least 0 mm.');
    expect(refused((f) => (f.paste = '5%x'))).toBe(
      'Solder paste clearance could not be parsed as a distance and/or percentage offset.',
    );
    expect(refused((f) => (field(f, 'Value').width = '0'))).toBe('Text width must be at least 0.001 mm.');
    expect(refused((f) => (field(f, 'Value').height = '300'))).toBe('Text height must be at most 250 mm.');
  });

  it('a_thickness_too_large_for_the_text_is_clamped_in_the_field', () => {
    const form = read();
    field(form, 'Value').thickness = '0.5';
    expect(footprintCommands(read(), form)).toEqual({
      error: 'Text thickness is too large for the text size.\nIt will be clamped at 0.25 mm.',
    });
    expect(field(form, 'Value').thickness).toBe('0.25');
  });

  it('the_model_list_goes_whole_when_it_changes', () => {
    const commands = changed((form) => {
      form.models[0].opacity = '50';
      addModel(form);
      form.models[1].filename = 'b.step';
      form.models[1].rotation[0] = '270';
      // A row left without a file name is dropped.
      addModel(form);
    });
    expect(commands).toEqual([
      {
        command: 'set_footprint_models',
        id: 'a',
        models: [
          { ...viewer.models[0], opacity: 0.5 },
          { filename: 'b.step', show: true, opacity: 1, offset: [0, 0, 0], scale: [1, 1, 1], rotation: [90, 0, 0] },
        ],
      },
    ]);
    const form = read();
    removeModel(form, 0);
    expect(modelsOf(form)).toEqual([]);
  });

  const movedOn = () =>
    new CommandError({ code: 'revision_mismatch', message: 'moved on', current_revision: 3 });

  /** An OK refused because another client's change, `meanwhile`, came first. */
  const refusedOk = async (meanwhile: () => void) => {
    link.reply = async () => {
      meanwhile();
      store.revision.set(3);
      throw movedOn();
    };
    const was = read();
    const form = read();
    field(form, 'Value').text = 'y';
    let current = edit;
    const ok = () =>
      submitFootprint(store, was, form, current, () => {
        const next = rebaseFootprint(store, was, current);
        current = next.edit;
        return next.message;
      });
    expect(await ok()).toBe(false);
    expect(link.commands[0].expected_revision).toBe(2);
    return ok;
  };

  it('a_change_elsewhere_moves_the_next_ok_to_the_newer_revision', async () => {
    const ok = await refusedOk(() => {});
    expect(get(store.dialog)?.error).toContain('press OK again');
    link.reply = async () => ({ revision: 4 });
    expect(await ok()).toBe(true);
    expect(link.commands[1].expected_revision).toBe(3);
    expect(link.commands[1].commands).toEqual(link.commands[0].commands);
    expect(get(store.dialog)).toBeNull();
  });

  it.each([
    ['changed', () => (viewer.values['Position X'] = '11')],
    ['with_other_models', () => (viewer.models = [])],
    [
      'deleted',
      () => {
        viewer.describe = () => {
          throw new Error('no item a');
        };
      },
    ],
  ])('a_footprint_%s_meanwhile_keeps_ok_refused', async (_, meanwhile) => {
    const ok = await refusedOk(meanwhile);
    const said = 'The footprint changed while you were editing. Cancel and open it again.';
    expect(get(store.dialog)?.error).toBe(said);
    expect(await ok()).toBe(false);
    expect(link.commands[1].expected_revision).toBe(2);
    expect(get(store.dialog)?.error).toBe(said);
  });

  it('a_page_still_behind_the_server_does_not_rebase', async () => {
    vi.useFakeTimers();
    link.reply = async () => {
      throw movedOn();
    };
    const was = read();
    const form = read();
    field(form, 'Value').text = 'y';
    const rebase = vi.fn(() => '');
    const sent = submitFootprint(store, was, form, edit, rebase);
    await vi.runAllTimersAsync();
    expect(await sent).toBe(false);
    expect(rebase).not.toHaveBeenCalled();
    expect(get(store.dialog)?.error).toContain('has not caught up yet');
    vi.useRealTimers();
  });

  it('e_opens_it_for_one_selected_footprint', async () => {
    store.closeDialog();
    for (const ids of [[], ['p'], ['a', 't']]) {
      store.select(ids);
      expect(await actions.properties(store)).toBe(false);
    }
    store.select(['a']);
    expect(await actions.properties(store)).toBe(true);
    expect(get(store.dialog)).toMatchObject({ name: 'footprintProperties', props: { id: 'a' } });
  });
});
