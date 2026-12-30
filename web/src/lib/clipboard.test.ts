// SPDX-License-Identifier: GPL-3.0-or-later
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { readClipboard, resetClipboard, writeClipboard } from './clipboard';

beforeEach(resetClipboard);
afterEach(() => vi.unstubAllGlobals());

describe('the clipboard', () => {
  it('without_navigator_clipboard_copy_and_paste_use_the_local_buffer', async () => {
    vi.stubGlobal('navigator', {});
    const said: string[] = [];
    const say = (text: string) => said.push(text);
    expect(await writeClipboard('(kicad_pcb)', say)).toBe('local');
    expect(await readClipboard(say)).toEqual({ text: '(kicad_pcb)', from: 'local' });
    expect(said).toHaveLength(1);
  });

  it('a_refused_permission_falls_back_and_says_so_once', async () => {
    const refuse = () => Promise.reject(new DOMException('no', 'NotAllowedError'));
    vi.stubGlobal('navigator', { clipboard: { writeText: refuse, readText: refuse } });
    const said: string[] = [];
    const say = (text: string) => said.push(text);
    expect(await writeClipboard('a', say)).toBe('local');
    expect(await readClipboard(say)).toEqual({ text: 'a', from: 'local' });
    expect(await writeClipboard('b', say)).toBe('local');
    expect(await readClipboard(say)).toEqual({ text: 'b', from: 'local' });
    expect(said).toEqual([expect.stringContaining('clipboard')]);
  });

  it('uses the system clipboard when the browser gives it', async () => {
    let system = '';
    vi.stubGlobal('navigator', {
      clipboard: {
        writeText: async (text: string) => void (system = text),
        readText: async () => system,
      },
    });
    expect(await writeClipboard('mine')).toBe('system');
    system = 'from KiCad';
    expect(await readClipboard()).toEqual({ text: 'from KiCad', from: 'system' });
  });
});
