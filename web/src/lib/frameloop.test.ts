// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it, vi } from 'vitest';

import { FrameLoop } from './frameloop';
import { FakeViewer } from './testing';

function setup() {
  const viewer = new FakeViewer();
  const loop = new FrameLoop(() => viewer, 4);
  return { viewer, loop, count: (c: string) => viewer.calls.filter((x) => x === c).length };
}

describe('the frame loop', () => {
  it('steps every frame while step returns 1', () => {
    const { viewer, loop, count } = setup();
    viewer.stepResults = [1, 1, 1];
    for (let i = 0; i < 3; i++) loop.tick();
    expect(count('step')).toBe(3);
    expect(viewer.stepBudgets).toEqual([4, 4, 4]);
  });

  it('draws only when dirty', () => {
    const { viewer, loop, count } = setup();
    viewer.stepResults = [1, 1];
    loop.tick();
    loop.tick();
    expect(count('render')).toBe(1);
  });

  it('draws the next frame after a swap', () => {
    const { viewer, loop, count } = setup();
    viewer.stepResults = [2, 0];
    loop.tick();
    expect(count('render')).toBe(1);
    loop.tick();
    expect(count('render')).toBe(2);
    loop.tick();
    expect(count('render')).toBe(2);
  });

  it('stops stepping at idle until the next change', () => {
    const { viewer, loop, count } = setup();
    viewer.stepResults = [0];
    loop.tick();
    loop.tick();
    loop.tick();
    expect(count('step')).toBe(1);
    loop.mark();
    loop.tick();
    expect(count('step')).toBe(2);
    expect(count('render')).toBe(2);
  });

  it('steps through the viewer object, so a wrapper on it sees the calls', () => {
    const { viewer, loop } = setup();
    let seen = 0;
    const real = viewer.step.bind(viewer);
    viewer.step = (b: number) => {
      seen++;
      return real(b);
    };
    loop.tick();
    expect(seen).toBe(1);
  });

  it('keeps stepping and draws when a change lands while work is pending', () => {
    const { viewer, loop, count } = setup();
    viewer.stepResults = [1, 1, 1];
    loop.tick();
    loop.mark();
    loop.tick();
    loop.tick();
    expect(count('step')).toBe(3);
    expect(count('render')).toBe(2);
  });

  it('stops stepping after a throw, logging once', () => {
    const { viewer, loop, count } = setup();
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    viewer.step = () => {
      viewer.calls.push('step');
      throw new Error('boom');
    };
    expect(() => {
      loop.tick();
      loop.tick();
      loop.tick();
    }).not.toThrow();
    expect(count('step')).toBe(1);
    expect(log).toHaveBeenCalledTimes(1);
    log.mockRestore();
  });

  it('does nothing without a viewer', () => {
    const loop = new FrameLoop(() => null, 4);
    expect(() => loop.tick()).not.toThrow();
    expect(loop.dirty).toBe(true);
  });
});
