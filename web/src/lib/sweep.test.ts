// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from 'vitest';

import { zoomSweep, type SweepEnv } from './sweep';
import { FakeViewer } from './testing';

/** A page with a manual clock: each sleep advances it, and frames arrive on a script. */
function setup(frameGaps: number[], zoomCosts: number[] = []) {
  let clock = 0;
  const viewer = new FakeViewer();
  let zooms = 0;
  viewer.zoom_at = function () {
    clock += zoomCosts[zooms++] ?? 0;
  };
  const wheels: [number, number, number][] = [];
  const moves: [number, number][] = [];
  const env: SweepEnv = {
    viewer,
    rect: () => ({ left: 100, top: 50, width: 800, height: 400 }),
    movePointer: (x, y) => moves.push([x, y]),
    wheel: (x, y, d) => {
      wheels.push([x, y, d]);
      viewer.zoom_at(x, y, Math.exp(-d * 0.0015));
    },
    now: () => clock,
    frames: (onFrame) => {
      let t = 0;
      onFrame(t);
      for (const g of frameGaps) onFrame((t += g));
      return () => {};
    },
    sleep: async (ms) => {
      clock += ms;
    },
  };
  return { env, wheels, moves, viewer };
}

const opts = { notches: 4, deltaY: 100, intervalMs: 40, points: [[0.5, 0.5], [0.25, 0.75]] as [number, number][] };

describe('zoomSweep', () => {
  it('sends the notches in then out at each point', async () => {
    const { env, wheels, moves } = setup([16.7]);
    await zoomSweep(opts, env);
    expect(wheels.map((w) => w[2])).toEqual([-100, -100, 100, 100, -100, -100, 100, 100]);
    expect(moves).toEqual([
      [500, 250],
      [300, 350],
    ]);
    expect(wheels[0].slice(0, 2)).toEqual([500, 250]);
    expect(wheels[4].slice(0, 2)).toEqual([300, 350]);
  });

  it('counts frame gaps over 33 ms', async () => {
    // A gap of exactly 33 ms is not over 33.
    const gaps = [...Array(7).fill(16.7), 33, 40, ...Array(7).fill(16.7)];
    const { env } = setup(gaps);
    const r = await zoomSweep(opts, env);
    expect(r.frames).toBe(16);
    expect(r.over33).toBe(1);
    expect(r.gapMaxMs).toBe(40);
    expect(r.gapMedianMs).toBe(16.7);
    expect(r.stepMaxMs).toBe(0);
    expect(r.settleMs).toBe(0);
    expect(r.stepMeasured).toBe(false);
  });

  it('reports the slowest zoom_at and restores the viewer', async () => {
    const { env, viewer } = setup([16.7], [0.2, 0.1, 0.9, 0.3, 0.1, 0.1, 0.1, 0.1]);
    const own = viewer.zoom_at;
    const r = await zoomSweep(opts, env);
    expect(r.zoomAtMaxMs).toBe(0.9);
    expect(r.zoomAtP95Ms).toBe(0.9);
    expect(viewer.zoom_at).toBe(own);
  });

  it('takes p95 from many zoom_at calls, not the maximum', async () => {
    const costs = [...Array(38).fill(0.1), 0.5, 2];
    const { env } = setup([16.7], costs);
    const r = await zoomSweep({ ...opts, notches: 20 }, env);
    expect(r.zoomAtP95Ms).toBe(0.5);
    expect(r.zoomAtMaxMs).toBe(2);
  });

  it('refuses a hidden page and a second sweep at once', async () => {
    const hidden = setup([16.7]);
    hidden.env.assertVisible = () => {
      throw new Error('hidden');
    };
    await expect(zoomSweep(opts, hidden.env)).rejects.toThrow('hidden');
    const { env } = setup([16.7]);
    const first = zoomSweep(opts, env);
    await expect(zoomSweep(opts, env)).rejects.toThrow('already running');
    await first;
    await zoomSweep(opts, setup([16.7]).env);
  });

  it('reads stepMeasured false when step is called around the wrapper', async () => {
    const { env, viewer } = setup([16.7]);
    const v = viewer as unknown as { step: () => boolean };
    v.step = () => true;
    const bound = v.step; // taken before the sweep, as a pre-bound caller does
    const wheel = env.wheel;
    env.wheel = (x, y, d) => {
      wheel(x, y, d);
      bound();
    };
    const r = await zoomSweep(opts, env);
    expect(r.stepMeasured).toBe(false);
  });

  it('times step and how long it keeps working after the last notch', async () => {
    const { env, viewer } = setup([16.7]);
    let clock = 0;
    env.now = () => clock;
    env.sleep = async (ms) => {
      clock += ms;
    };
    let busyUntil = 0;
    (viewer as unknown as { step: () => boolean }).step = () => {
      const work = clock < busyUntil;
      if (work) clock += 2;
      return work;
    };
    // Each notch asks for a step; the last work happens 120 ms after the final notch.
    const wheel = env.wheel;
    env.wheel = (x, y, d) => {
      wheel(x, y, d);
      busyUntil = clock + 120;
      (viewer as unknown as { step: () => boolean }).step();
    };
    const sleep = env.sleep;
    env.sleep = async (ms) => {
      await sleep(ms);
      (viewer as unknown as { step: () => boolean }).step();
    };
    const r = await zoomSweep({ ...opts, points: [[0.5, 0.5]] }, env);
    expect(r.stepMeasured).toBe(true);
    expect(r.stepMaxMs).toBe(2);
    expect(r.settleMs).toBeGreaterThan(0);
    expect(r.settleMs).toBeLessThanOrEqual(120);
  });
});
