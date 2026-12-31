// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';

import { renamedNet, shortNetName } from './nets';

const nets = ['GND', '/power/VCC', '/power/GND', 'A{slash}B'];

describe('renaming a net', () => {
  it('edits_the_last_part_of_the_name_and_keeps_the_path', () => {
    expect(shortNetName('/power/VCC')).toBe('VCC');
    expect(shortNetName('A{slash}B')).toBe('A/B');
    expect(renamedNet('/power/VCC', '3V3', nets)).toEqual({ name: '/power/3V3' });
    expect(renamedNet('GND', 'a/b', nets)).toEqual({ name: 'a{slash}b' });
  });

  it('closes_on_an_unchanged_name_and_refuses_as_kicad_does', () => {
    expect(renamedNet('/power/VCC', 'VCC', nets)).toEqual({ name: null });
    expect(renamedNet('GND', '', nets)).toEqual({ error: 'Net name cannot be empty.' });
    // The short name or the whole one in use.
    expect(renamedNet('/power/VCC', 'GND', nets)).toEqual({
      error: "Net name 'GND' is already in use.",
    });
    expect(renamedNet('GND', 'A/B', nets)).toEqual({ error: "Net name 'A/B' is already in use." });
  });
});
