// Ported from KiCad: common/widgets/wx_grid.cpp (WX_GRID::OnMoveRowUp, OnMoveRowDown), common/grid_tricks.cpp (GRID_TRICKS: the grid's keys), pcbnew/dialogs/panel_setup_tracks_and_vias.cpp (PANEL_SETUP_TRACKS_AND_VIAS: the sort buttons) @ 97647cd
// Deliberate differences: those of Grid.svelte.
// SPDX-License-Identifier: GPL-3.0-or-later
// What Board Setup's grids do to their rows.

export type Row = Record<string, any>;

export const withRow = <T>(rows: T[], row: T, at: 'start' | 'end' = 'end'): T[] =>
  at === 'start' ? [row, ...rows] : [...rows, row];

export const withoutRow = <T>(rows: T[], index: number): T[] => rows.filter((_, i) => i !== index);

/** The rows with one swapped with its neighbour, or as they were at an end. */
export function movedRow<T>(rows: T[], index: number, delta: -1 | 1): T[] {
  const to = index + delta;
  if (to < 0 || to >= rows.length) return rows;
  const out = [...rows];
  [out[index], out[to]] = [out[to], out[index]];
  return out;
}

const empty = (value: unknown) => value === null || value === undefined || value === '';

/** The rows by increasing value of each key in turn, without those whose first is empty. */
export function sortedRows<T extends Row>(rows: T[], keys: string[]): T[] {
  return rows
    .filter((row) => !empty(row[keys[0]]))
    .sort((a, b) => {
      for (const key of keys) {
        const by = (a[key] ?? 0) - (b[key] ?? 0);
        if (by !== 0) return by;
      }
      return 0;
    });
}

/** The row Enter (1) or Shift+Enter (-1) goes to, or null at an end of the grid. */
export function nextRow(row: number, delta: -1 | 1, rows: number): number | null {
  const to = row + delta;
  return to >= 0 && to < rows ? to : null;
}
