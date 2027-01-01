// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';

import { added, conflict, dropped, fits, held, MOST, panelFields } from './embeddedfiles';
import { changedFields } from './setup';

const read = [
  { name: 'a.ttf', type: 'font', size: 1, in_footprints: true },
  { name: 'b.pdf', type: 'datasheet', size: 1, in_footprints: true },
  { name: 'c.txt', type: 'other', size: 1, inherited: true, in_footprints: true },
  { name: 'd.txt', type: 'other', size: 1 },
];
const as = { read, fontsRead: true };
const original = { embed_fonts: true, files: read };
const sent = (...args: Parameters<typeof panelFields>) =>
  changedFields(original, panelFields(...args));

describe('the embedded files panel', () => {
  it('an_unchanged_list_is_not_sent', () => {
    expect(sent(as, read, true)).toBeNull();
    expect(sent(as, read, false)).toEqual({ embed_fonts: false });
  });

  it('a_changed_list_is_sent_as_names_and_new_data', () => {
    const rows = added(read.slice(1), { name: 'e.txt', data_base64: 'ZQ==' });
    expect(sent(as, rows, true)).toEqual({
      files: [
        { name: 'b.pdf' },
        { name: 'c.txt' },
        { name: 'd.txt' },
        { name: 'e.txt', data_base64: 'ZQ==' },
      ],
    });
  });

  it('unticking_the_box_takes_the_read_font_files_out', () => {
    expect(dropped(as, read[0], false)).toBe(true);
    expect(dropped(as, read[0], true)).toBe(false);
    expect(dropped(as, read[1], false)).toBe(false);
    expect(dropped(as, { name: 'new.ttf', data_base64: 'ZQ==' }, false)).toBe(false);
    expect(dropped({ read, fontsRead: false }, read[0], false)).toBe(false);
  });

  it('ticking_the_box_takes_the_read_fonts_that_leave', () => {
    const rows = [{ ...read[0], leaves_on_embed: true }, ...read.slice(1)];
    const unticked = { read: rows, fontsRead: false };
    expect(dropped(unticked, rows[0], true)).toBe(true);
    expect(dropped(unticked, rows[1], true)).toBe(false);
    expect(dropped(unticked, rows[0], false)).toBe(false);
    expect(held(unticked, rows, false)).toBe(false);
    expect(held(unticked, rows, true)).toBe(true);
    // Without the mark every font stays, as one the text uses does.
    expect(held({ read, fontsRead: false }, read, true)).toBe(false);
  });

  it('a_file_footprints_hold_that_leaves_is_asked_about', () => {
    expect(held(as, read, true)).toBe(false);
    // A font the box takes out, and a file removed.
    expect(held(as, read, false)).toBe(true);
    expect(held(as, [read[0], ...read.slice(2)], true)).toBe(true);
    // The footprint's own file and one none holds aren't.
    expect(held(as, read.slice(0, 2), true)).toBe(false);
  });

  it('a_name_already_listed_is_asked_about', () => {
    const rows = added(read, { name: 'e.txt', data_base64: 'ZQ==' });
    expect(conflict(as, rows, 'f.txt', 'Zg==')).toBe('none');
    expect(conflict(as, rows, 'b.pdf', 'Yg==')).toBe('ask');
    expect(conflict(as, rows, 'c.txt', 'Yw==')).toBe('inherited');
    expect(conflict(as, rows, 'e.txt', 'ZQ==')).toBe('same');
    expect(added(rows, { name: 'b.pdf', data_base64: 'Yg==' })).toHaveLength(rows.length);
  });

  it('new_files_fit_one_message', () => {
    expect(fits([], 0)).toBe(false);
    expect(fits([], (MOST / 4) * 3)).toBe(true);
    expect(fits([], (MOST / 4) * 3 + 1)).toBe(false);
    expect(fits([{ name: 'a', data_base64: 'AAAA' }], (MOST / 4) * 3)).toBe(false);
  });
});
