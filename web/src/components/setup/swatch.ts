// Ported from KiCad: pcbnew/board_stackup_manager/panel_board_stackup.cpp (PANEL_SETUP_BOARD_STACKUP::getColorIconItem and its default colours), pcbnew/board_stackup_manager/stackup_predefined_prms.cpp (gbrjobColors) @ 97647cd
// Deliberate differences: the colour is shown solid, without its alpha.
// SPDX-License-Identifier: GPL-3.0-or-later
// The colour of the icon a stackup row starts with.

const NAMED: Record<string, string> = {
  'Not specified': 'rgb(80, 80, 80)',
  Green: 'rgb(60, 150, 80)',
  Red: 'rgb(128, 0, 0)',
  Blue: 'rgb(0, 0, 128)',
  Purple: 'rgb(80, 0, 80)',
  Black: 'rgb(20, 20, 20)',
  White: 'rgb(200, 200, 200)',
  Yellow: 'rgb(128, 128, 0)',
};

export function swatch(row: { layer: string; color?: unknown }): string {
  if (row.layer.endsWith('.Cu')) return 'rgb(220, 180, 30)';
  if (row.layer.startsWith('Dielectric')) return 'rgb(75, 120, 75)';
  if (row.layer.endsWith('.Paste')) return 'rgb(200, 200, 200)';
  const color = String(row.color ?? '');
  return color.startsWith('#') ? color.slice(0, 7) : (NAMED[color] ?? NAMED['Not specified']);
}
