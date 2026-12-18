// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';

import { watchPixelRatio } from './pixelratio';

/** A window whose `(resolution: …dppx)` queries fire when the ratio moves off theirs. */
class FakeWindow {
  devicePixelRatio = 1;
  queries: { media: string; listeners: Set<() => void> }[] = [];
  matchMedia(media: string) {
    const q = { media, listeners: new Set<() => void>() };
    this.queries.push(q);
    return {
      media,
      addEventListener: (_type: 'change', f: () => void) => q.listeners.add(f),
      removeEventListener: (_type: 'change', f: () => void) => q.listeners.delete(f),
    };
  }
  /** Moves the window to a display with another ratio. */
  moveTo(ratio: number) {
    const was = `(resolution: ${this.devicePixelRatio}dppx)`;
    this.devicePixelRatio = ratio;
    for (const q of this.queries.filter((q) => q.media === was)) for (const f of [...q.listeners]) f();
  }
  listening() {
    return this.queries.reduce((n, q) => n + q.listeners.size, 0);
  }
}

describe('watching the device pixel ratio', () => {
  it('reports each change of display, and stops when told', () => {
    const win = new FakeWindow();
    const seen: number[] = [];
    const stop = watchPixelRatio(win as unknown as Window, (r) => seen.push(r));
    expect(win.queries.at(-1)!.media).toBe('(resolution: 1dppx)');
    win.moveTo(2);
    win.moveTo(1.5);
    expect(seen).toEqual([2, 1.5]);
    expect(win.queries.at(-1)!.media).toBe('(resolution: 1.5dppx)');
    expect(win.listening()).toBe(1);
    stop();
    expect(win.listening()).toBe(0);
    win.moveTo(3);
    expect(seen).toEqual([2, 1.5]);
  });

  it('does nothing without matchMedia', () => {
    const stop = watchPixelRatio({ devicePixelRatio: 2 } as unknown as Window, () => {
      throw new Error('no change can be seen');
    });
    expect(() => stop()).not.toThrow();
  });
});
