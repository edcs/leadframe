// Ported from KiCad: common/dialogs/panel_setup_netclasses.cpp (PANEL_SETUP_NETCLASSES: OnUpdateUI's matching nets, OnNetclassGridCellChanging, OnRemoveNetclassClick, OnNetclassAssignmentSort) @ 97647cd
// Deliberate differences: those of NetClasses.svelte.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the Net Classes page does between its two grids.
import type { ViewerLike } from '../../lib/stores';
import { withoutRow, type Row } from './grid';

/** The board's nets an assignment's pattern matches. */
export function matchingNets(viewer: ViewerLike, pattern: string): string[] {
  return pattern ? viewer.nets_matching_pattern(pattern) : [];
}

/** The patterns with those of a renamed class following it. */
export const renamedClass = (patterns: Row[], from: string, to: string): Row[] =>
  patterns.map((p) => (p.net_class === from ? { ...p, net_class: to } : p));

/** The page without one class, its patterns given to the Default class. */
export function withoutClass(fields: Row, index: number): Row {
  const classes = fields.classes as Row[];
  return {
    ...fields,
    classes: withoutRow(classes, index),
    patterns: renamedClass(fields.patterns, classes[index].name, 'Default'),
  };
}

/** Why the rows can't go back as a map by net name, or null when they can. */
export function netProblem(rows: Row[]): string | null {
  const seen = new Set<string>();
  for (const { net } of rows) {
    if (net === '') return 'Every row needs a net name.';
    if (seen.has(net)) return `The net “${net}” has two rows.`;
    seen.add(net);
  }
  return null;
}

/** The page's `net_colors`, one row per net. */
export const colourRows = (colours: Record<string, string>): Row[] =>
  Object.entries(colours).map(([net, color]) => ({ net, color }));

export const colourMap = (rows: Row[]): Record<string, string> =>
  Object.fromEntries(rows.map((r) => [r.net, r.color]));

/** The page's `assignments`, one row per net, its classes in one box. */
export const assignmentRows = (assignments: Record<string, string[]>): Row[] =>
  Object.entries(assignments).map(([net, classes]) => ({ net, classes: classes.join(', ') }));

export const assignmentMap = (rows: Row[]): Record<string, string[]> =>
  Object.fromEntries(
    rows.map((r) => [
      r.net,
      (r.classes as string)
        .split(',')
        .map((c) => c.trim())
        .filter(Boolean),
    ]),
  );
