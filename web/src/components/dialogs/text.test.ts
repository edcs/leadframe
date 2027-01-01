// SPDX-License-Identifier: GPL-3.0-or-later
import { beforeEach, describe, expect, it } from 'vitest';
import { get } from 'svelte/store';

import * as actions from '../../lib/actions';
import { BoardStore, type Described } from '../../lib/stores';
import { FakeLink, FakeViewer, MemoryStorage } from '../../lib/testing';
import {
  dimensionProperties,
  dimensionShows,
  ItemEdit,
  readDimension,
  readText,
  readTextBox,
  textBoxProperties,
  textProperties,
  type DimensionForm,
  type TextForm,
} from '../../lib/textdialogs';
import { CommandError } from '../../lib/ws';

const list = (values: Record<string, string>) =>
  Object.entries(values).map(([name, value]) => ({ name, value }));

const TEXT = {
  'Position X': '12',
  'Position Y': '21',
  Layer: 'F.SilkS',
  Locked: 'false',
  Orientation: '270',
  Text: 'say {dblquote}hi{dblquote}',
  Font: 'KiCad Font',
  'Auto Thickness': 'true',
  Thickness: '0.2',
  Italic: 'false',
  Bold: 'false',
  Mirrored: 'false',
  Visible: 'true',
  Width: '1',
  Height: '1',
  'Horizontal Justification': 'Center',
  'Vertical Justification': 'Center',
  Knockout: 'false',
  'Keep Upright': 'false',
};

/** The footprint `a` at (10, 20), turned 90 degrees, with its fields and a text; a board text,
 * a text box and a dimension. */
class TextViewer extends FakeViewer {
  subtype = 'aligned';
  values: Record<string, Record<string, string>> = {
    a: {
      Reference: 'U1',
      Value: 'PIC',
      'Position X': '10',
      'Position Y': '20',
      Orientation: '90',
      Layer: 'F.Cu',
      'Scale X': '1',
      'Scale Y': '1',
    },
    'f-Reference': TEXT,
    'f-Value': TEXT,
    'f-MPN': TEXT,
    'fp-text': TEXT,
    'board-text': TEXT,
    box: { ...TEXT, Border: 'true', 'Border Style': 'Dashed', 'Border Width': '0.1' },
    dim: {
      Layer: 'Dwgs.User',
      'Value Mode': 'Driven',
      Value: '10',
      Font: 'KiCad Font',
      'Auto Thickness': 'false',
      Thickness: '0.15',
      Width: '1',
      Height: '1',
      'Keep Aligned with Dimension': 'true',
      Orientation: '0',
      'Line Thickness': '0.1',
    },
  };

  describe(id: string, frame: string): Described {
    const values = this.values[id];
    if (!values) return super.describe(id, frame);
    const kind = id.startsWith('f-')
      ? 'field'
      : ({ a: 'footprint', box: 'text_box', dim: 'dimension' } as Record<string, string>)[id] ??
        'text';
    return {
      id,
      kind,
      owner: id.startsWith('f') ? 'a' : undefined,
      sexpr: null,
      properties: list(values),
      fields:
        id === 'a'
          ? ['Reference', 'Value', 'MPN'].map((name) => ({
              id: `f-${name}`,
              name,
              mandatory: name !== 'MPN',
            }))
          : undefined,
    } as Described;
  }

  describe_properties(id: string) {
    return {
      kind: this.describe(id, '').kind,
      subtype: id === 'dim' ? this.subtype : undefined,
      properties: [],
    };
  }
}

let viewer: TextViewer;
let link: FakeLink;
let store: BoardStore;

beforeEach(() => {
  viewer = new TextViewer();
  link = new FakeLink();
  store = new BoardStore({ viewer, link, storage: new MemoryStorage() });
  store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
});

const page = () => ({ origin: 'page' as const, y_up: false });
const text = (id: string) => readText(viewer, id, page());
const changed = (id: string, change: (form: TextForm) => void) => {
  const form = text(id);
  change(form);
  return textProperties(viewer, text(id), form, page());
};
const dimension = (change: (form: DimensionForm) => void) => {
  const form = readDimension(viewer, 'dim', page());
  change(form);
  return dimensionProperties(readDimension(viewer, 'dim', page()), form);
};

describe('the text dialog', () => {
  it('a_field_opens_the_text_dialog_titled_as_kicad_titles_it', () => {
    expect(actions.openItemDialog(store, 'f-MPN')).toBe(true);
    expect(get(store.dialog)).toMatchObject({ name: 'textProperties', props: { id: 'f-MPN' } });
    expect(text('f-Reference').title).toBe('Footprint Reference Properties');
    expect(text('f-Value').title).toBe('Footprint Value Properties');
    expect(text('f-MPN').title).toBe('Footprint Field Properties');
    expect(text('fp-text').title).toBe('Footprint Text Properties');
    expect(text('board-text').title).toBe('Text Properties');
  });

  it('shows_a_footprint_texts_offset_in_the_footprints_frame', () => {
    const form = text('f-MPN');
    // (2, 1) from a footprint turned 90 degrees.
    expect([form.x, form.y]).toEqual(['-1', '2']);
    expect(form.status).toBe('Footprint U1 (PIC), front side, rotated 90.0 deg');
    // As KiCad shows the angle, in (-180, 180].
    expect(form.orientation).toBe('-90');
    // An automatic thickness is an eighth of the width.
    expect(form.thickness).toBe('0.125');
    expect(form.text).toBe('say "hi"');
  });

  it('sends_nothing_for_an_untouched_form', () => {
    expect(changed('board-text', () => {})).toEqual({});
    expect(changed('f-MPN', () => {})).toEqual({});
  });

  it('sends_a_new_offset_as_a_board_position', () => {
    expect(changed('f-MPN', (form) => (form.x = '0'))).toEqual({
      'Position X': 12,
      'Position Y': 20,
    });
  });

  it('keeps_the_quotes_of_a_board_text_escaped', () => {
    expect(changed('board-text', (form) => (form.text = 'a "b"\nc'))).toEqual({
      Text: 'a {dblquote}b{dblquote}\nc',
    });
    // A single line is sent as typed, and an emptied one keeps what it had.
    expect(changed('f-MPN', (form) => (form.text = '"b"'))).toEqual({ Text: '"b"' });
    expect(changed('board-text', (form) => (form.text = ''))).toEqual({});
  });

  it('refuses_a_pen_too_wide_for_its_text_and_offers_the_widest', () => {
    const form = text('board-text');
    form.autoThickness = false;
    form.thickness = '0.5';
    expect(textProperties(viewer, text('board-text'), form, page())).toEqual({
      error: 'Text thickness is too large for the text size.\nIt will be clamped at 0.25 mm.',
    });
    expect(form.thickness).toBe('0.25');
  });

  it('a_text_box_sends_its_border', () => {
    const was = readTextBox(viewer, 'box', page());
    const form = readTextBox(viewer, 'box', page());
    form.borderStyle = 'Solid';
    form.borderWidth = '0.2';
    expect(textBoxProperties(was, form)).toEqual({ 'Border Style': 'Solid', 'Border Width': 0.2 });
  });

  it('ok_sends_one_set_properties', async () => {
    store.openDialog('textProperties', { id: 'board-text' });
    const edit = new ItemEdit(store, 'board-text', 'text', (f) => readText(viewer, 'board-text', f));
    expect(await edit.submit({ Bold: true })).toBe(true);
    expect(link.commands).toEqual([
      {
        board: 'b',
        command: 'set_properties',
        ids: ['board-text'],
        properties: { Bold: true },
        include_locked: true,
        expected_revision: 2,
      },
    ]);
    expect(get(store.dialog)).toBeNull();
  });

  it('a_text_changed_elsewhere_stays_refused', async () => {
    store.openDialog('textProperties', { id: 'board-text' });
    const edit = new ItemEdit(store, 'board-text', 'text', (f) => readText(viewer, 'board-text', f));
    link.reply = async () => {
      viewer.values['board-text'] = { ...TEXT, Bold: 'true' };
      store.handleFrame({ type: 'snapshot', board: 'b', revision: 2, text: '', text_variables: {} });
      throw new CommandError({ code: 'revision_mismatch', message: 'no', current_revision: 2 });
    };
    expect(await edit.submit({ Italic: true })).toBe(false);
    expect(get(store.dialog)?.error).toBeTruthy();
  });
});

describe('the dimension dialog', () => {
  it('the_dimension_dialog_shows_the_format_fields_its_subtype_has', () => {
    const shown = (subtype: string) => {
      viewer.subtype = subtype;
      const form = readDimension(viewer, 'dim', page());
      return Object.entries(dimensionShows(form.subtype))
        .filter(([, on]) => on)
        .map(([name]) => name);
    };
    const format = ['format', 'text', 'arrowLength', 'extensionOffset'];
    const aligned = [...format, 'overshoot', 'arrowDirection'];
    expect(shown('aligned').sort()).toEqual([...aligned].sort());
    expect(shown('orthogonal').sort()).toEqual([...aligned].sort());
    expect(shown('radial').sort()).toEqual([...format].sort());
    expect(shown('leader').sort()).toEqual(
      ['leader', 'text', 'arrowLength', 'extensionOffset'].sort(),
    );
    expect(shown('center')).toEqual(['center']);
  });

  it('sends_the_value_only_in_a_mode_that_keeps_it', () => {
    expect(dimension(() => {})).toEqual({});
    expect(dimension((form) => (form.value = 'x'))).toEqual({});
    expect(dimension((form) => (form.valueMode = 'Arbitrary'))).toEqual({
      'Value Mode': 'Arbitrary',
      Value: '10',
    });
  });

  it('leaves_the_orientation_alone_while_the_text_is_kept_aligned', () => {
    expect(dimension((form) => (form.orientation = '90'))).toEqual({});
    expect(
      dimension((form) => {
        form.keepAligned = false;
        form.orientation = '90';
      }),
    ).toEqual({ 'Keep Aligned with Dimension': false, Orientation: 90 });
  });
});
