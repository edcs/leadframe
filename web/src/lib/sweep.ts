// SPDX-License-Identifier: GPL-3.0-or-later
// A wheel-zoom sweep run in the page, for measuring: it sends wheel notches at a few points and
// reports the gaps between animation frames and how long the viewer's calls took.

export interface SweepOptions {
  /** Wheel notches at each point: the first half zoom in, the second half out. */
  notches: number;
  /** The size of one notch's `deltaY`. */
  deltaY: number;
  /** Time between notches. */
  intervalMs: number;
  /** Where the pointer is for each run of notches, as fractions of the canvas rectangle. */
  points: [number, number][];
}

export interface SweepResult {
  frames: number;
  gapMedianMs: number;
  gapP95Ms: number;
  gapMaxMs: number;
  /** Frame gaps over 33 ms. */
  over33: number;
  zoomAtP95Ms: number;
  zoomAtMaxMs: number;
  /** The slowest `step`, 0 when the viewer has none. */
  stepMaxMs: number;
  /** True only if the sweep saw at least one `step` call; false means `stepMaxMs` and
   * `settleMs` are not measurements, whatever they read. */
  stepMeasured: boolean;
  /** From the last notch until `step` last did any work, 0 when the viewer has none. */
  settleMs: number;
}

/** What the sweep touches, so a test can stand in for the browser. */
export interface SweepEnv {
  viewer: {
    zoom_at(x: number, y: number, factor: number): void;
    /** Later viewers: returns true when it did any work. */
    step?: (...args: unknown[]) => unknown;
  };
  rect(): { left: number; top: number; width: number; height: number };
  movePointer(clientX: number, clientY: number): void;
  wheel(clientX: number, clientY: number, deltaY: number): void;
  now(): number;
  /** Throws unless the page is visible, where animation frames run at full rate. */
  assertVisible?(): void;
  /** Calls back on each animation frame with its timestamp; returns a way to stop. */
  frames(onFrame: (t: number) => void): () => void;
  sleep(ms: number): Promise<void>;
}

/** How long after the last notch the sweep waits for `step` to go quiet. */
const SETTLE_WINDOW_MS = 1000;

export function browserEnv(canvas: HTMLCanvasElement, viewer: SweepEnv['viewer']): SweepEnv {
  return {
    viewer,
    rect: () => canvas.getBoundingClientRect(),
    movePointer: (x, y) =>
      canvas.dispatchEvent(
        new PointerEvent('pointermove', {
          pointerId: 1,
          pointerType: 'mouse',
          isPrimary: true,
          bubbles: true,
          clientX: x,
          clientY: y,
        }),
      ),
    wheel: (x, y, deltaY) =>
      canvas.dispatchEvent(
        new WheelEvent('wheel', { clientX: x, clientY: y, deltaY, bubbles: true, cancelable: true }),
      ),
    now: () => performance.now(),
    assertVisible: () => {
      if (document.visibilityState !== 'visible') {
        throw new Error(`zoomSweep needs a visible page, but it is ${document.visibilityState}`);
      }
    },
    frames: (onFrame) => {
      let raf = 0;
      const tick = (t: number) => {
        onFrame(t);
        raf = requestAnimationFrame(tick);
      };
      raf = requestAnimationFrame(tick);
      return () => cancelAnimationFrame(raf);
    },
    sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  };
}

function quantile(sorted: number[], p: number): number {
  if (!sorted.length) return 0;
  return sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))];
}

const round = (x: number) => Math.round(x * 100) / 100;

let running = false;

export async function zoomSweep(opts: SweepOptions, env: SweepEnv): Promise<SweepResult> {
  if (running) throw new Error('zoomSweep is already running');
  env.assertVisible?.();
  running = true;
  try {
    return await sweep(opts, env);
  } finally {
    running = false;
  }
}

async function sweep(opts: SweepOptions, env: SweepEnv): Promise<SweepResult> {
  const { viewer } = env;
  let stepCalls = 0;
  const zoomTimes: number[] = [];
  let stepMax = 0;
  let lastWork = 0;
  const zoomAt = viewer.zoom_at;
  const step = viewer.step;
  viewer.zoom_at = function (this: unknown, ...a: [number, number, number]) {
    const t = env.now();
    try {
      return zoomAt.apply(viewer, a);
    } finally {
      zoomTimes.push(env.now() - t);
    }
  };
  if (step) {
    viewer.step = function (...a: unknown[]) {
      stepCalls++;
      const t = env.now();
      const r = step.apply(viewer, a);
      const end = env.now();
      stepMax = Math.max(stepMax, end - t);
      if (r) lastWork = end;
      return r;
    };
  }

  const gaps: number[] = [];
  let prev: number | null = null;
  const stop = env.frames((t) => {
    if (prev !== null) gaps.push(t - prev);
    prev = t;
  });
  let lastNotch = env.now();
  try {
    const r = env.rect();
    for (const [fx, fy] of opts.points) {
      const x = r.left + fx * r.width;
      const y = r.top + fy * r.height;
      env.movePointer(x, y);
      const half = Math.floor(opts.notches / 2);
      for (let i = 0; i < opts.notches; i++) {
        env.wheel(x, y, i < half ? -opts.deltaY : opts.deltaY);
        lastNotch = env.now();
        await env.sleep(opts.intervalMs);
      }
    }
    if (step) await env.sleep(SETTLE_WINDOW_MS);
  } finally {
    stop();
    viewer.zoom_at = zoomAt;
    if (step) viewer.step = step;
  }

  const sorted = [...gaps].sort((a, b) => a - b);
  const zooms = [...zoomTimes].sort((a, b) => a - b);
  return {
    frames: gaps.length,
    gapMedianMs: round(quantile(sorted, 0.5)),
    gapP95Ms: round(quantile(sorted, 0.95)),
    gapMaxMs: round(sorted.at(-1) ?? 0),
    over33: gaps.filter((g) => g > 33).length,
    zoomAtP95Ms: round(quantile(zooms, 0.95)),
    zoomAtMaxMs: round(zooms.at(-1) ?? 0),
    stepMaxMs: round(stepMax),
    stepMeasured: stepCalls > 0,
    settleMs: round(step && lastWork > lastNotch ? lastWork - lastNotch : 0),
  };
}
