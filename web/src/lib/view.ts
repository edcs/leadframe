// SPDX-License-Identifier: GPL-3.0-or-later
// The view options: how the board is shown, kept per browser.

export type ZoneDisplay = 'filled' | 'outline' | 'hidden';

export interface ViewOptions {
  /** Dim every layer but the active one. */
  highContrast: boolean;
  zoneDisplay: ZoneDisplay;
  /** The board seen from the back. */
  fromBack: boolean;
  /** The active layer's name; null is F.Cu. */
  activeLayer: string | null;
  /** Pad numbers (KiCad's "Show pad numbers"). */
  padNumbers: boolean;
  /** Net names on pads, vias and tracks: KiCad's off / pads / tracks / both choice, where
   * every choice but off shows the vias' names (pcb_painter.cpp, `draw( const PCB_VIA* )`). */
  padNames: boolean;
  viaNames: boolean;
  trackNames: boolean;
}

export const DEFAULT_VIEW: ViewOptions = {
  highContrast: false,
  zoneDisplay: 'filled',
  fromBack: false,
  activeLayer: null,
  padNumbers: true,
  padNames: true,
  viaNames: true,
  trackNames: true,
};

export const ZONE_DISPLAYS: { id: ZoneDisplay; label: string }[] = [
  { id: 'filled', label: 'Filled' },
  { id: 'outline', label: 'Outline' },
  { id: 'hidden', label: 'Hidden' },
];

/** The viewer's names for the net-name layers, which its layer list carries. */
export const NET_LAYERS = {
  padNumbers: 'Pad numbers',
  padNames: 'Pad net names',
  viaNames: 'Via net names',
  trackNames: 'Track net names',
} as const;

/** KiCad's net name display choice (`m_NetNames`), as the switches it comes to. Vias show
 * their names whenever it isn't off. */
export const NET_NAME_MODES = [
  { id: 'off', label: 'Off', pads: false, vias: false, tracks: false },
  { id: 'pads', label: 'Pads', pads: true, vias: true, tracks: false },
  { id: 'tracks', label: 'Tracks', pads: false, vias: true, tracks: true },
  { id: 'both', label: 'Pads and tracks', pads: true, vias: true, tracks: true },
] as const;
export type NetNameMode = (typeof NET_NAME_MODES)[number]['id'];

/** The choice the switches come to. Vias alone, which only the layer list can leave, reads as
 * off. */
export function netNameMode(o: ViewOptions): NetNameMode {
  return o.padNames ? (o.trackNames ? 'both' : 'pads') : o.trackNames ? 'tracks' : 'off';
}

/** The switches a net-name choice sets. */
export function netNameSwitches(
  id: NetNameMode,
): Pick<ViewOptions, 'padNames' | 'viaNames' | 'trackNames'> {
  const m = NET_NAME_MODES.find((x) => x.id === id)!;
  return { padNames: m.pads, viaNames: m.vias, trackNames: m.tracks };
}

/** KiCad's layer presets. Only the back one shows the board from the back. */

export const PRESETS = [
  { id: 'all', label: 'All layers' },
  { id: 'front', label: 'Front layers' },
  { id: 'back', label: 'Back layers' },
  { id: 'copper', label: 'All copper layers' },
  { id: 'inner_copper', label: 'Inner copper layers' },
] as const;
export type PresetId = (typeof PRESETS)[number]['id'];

export const VIEW_KEY = 'leadframe-view-options';

export interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

function browserStorage(): StorageLike | null {
  try {
    return typeof localStorage === 'undefined' ? null : localStorage;
  } catch {
    return null;
  }
}

/** The saved options; anything missing, of the wrong type or unreadable is the default. */
export function loadViewOptions(storage: StorageLike | null = browserStorage()): ViewOptions {
  const out = { ...DEFAULT_VIEW };
  let raw: unknown;
  try {
    raw = JSON.parse(storage?.getItem(VIEW_KEY) ?? 'null');
  } catch {
    return out;
  }
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return out;
  const r = raw as Record<string, unknown>;
  for (const k of ['highContrast', 'fromBack', 'padNumbers', 'padNames', 'viaNames', 'trackNames'] as const) {
    if (typeof r[k] === 'boolean') out[k] = r[k];
  }
  if (ZONE_DISPLAYS.some((z) => z.id === r.zoneDisplay)) out.zoneDisplay = r.zoneDisplay as ZoneDisplay;
  if (typeof r.activeLayer === 'string' && r.activeLayer) out.activeLayer = r.activeLayer;
  return out;
}

export function saveViewOptions(
  options: ViewOptions,
  storage: StorageLike | null = browserStorage(),
): void {
  try {
    storage?.setItem(VIEW_KEY, JSON.stringify(options));
  } catch {
    // A full or blocked store only costs the memory of the options.
  }
}
