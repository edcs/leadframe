// SPDX-License-Identifier: GPL-3.0-or-later
// Coordinate frames: the origins the status bar's picker offers, and the frame JSON the core
// takes. The core does every conversion; this only names the frames.
import type { Frame } from './api';

/** A point in page millimetres. */
export interface Point {
  x: number;
  y: number;
}

/** The picker's origins: the page, the drill/place origin, the grid origin, and the local
 * origin Space sets, as in KiCad. */
export type FrameChoice = 'page' | 'aux' | 'grid' | 'local';

export const FRAME_NAMES: Record<FrameChoice, string> = {
  page: 'Page',
  aux: 'Drill/place origin',
  grid: 'Grid origin',
  local: 'Local origin',
};

/** The page frame: the default, positions as the board file has them. */
export const PAGE_FRAME: Frame = { origin: 'page', y_up: false };

/** The frame for a choice; the local one needs its origin, and without one is the page. */
export function frameFor(choice: FrameChoice, yUp: boolean, local: Point | null): Frame {
  if (choice === 'local') return { origin: local ? [local.x, local.y] : 'page', y_up: yUp };
  return { origin: choice, y_up: yUp };
}

/** Which picker entry a frame is. */
export function choiceOf(frame: Frame): FrameChoice {
  const o = frame.origin ?? 'page';
  return Array.isArray(o) ? 'local' : o;
}

/** The frame as the viewer's calls take it. */
export function frameJson(frame: Frame): string {
  return JSON.stringify({ origin: frame.origin ?? 'page', y_up: frame.y_up ?? false });
}

/** Whether positions in the frame are the page's own, as a footprint's drag preview is. */
export function isPage(frame: Frame): boolean {
  return choiceOf(frame) === 'page' && !frame.y_up;
}

/** Rounded to the nanometre, the board's unit, which drops float noise. */
export function toNm(v: number): number {
  return Math.round(v * 1e6) / 1e6;
}
