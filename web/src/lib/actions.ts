// Ported from KiCad: pcbnew/tools/edit_tool.cpp (EDIT_TOOL::Rotate, Flip, Mirror and its notices, Remove and DeleteItems, Duplicate, and Init's context menu), pcbnew/tools/board_editor_control.cpp (BOARD_EDITOR_CONTROL::modifyLockSelected), common/tool/group_tool.cpp (GROUP_TOOL::Ungroup and GROUP_CONTEXT_MENU), pcbnew/tools/pcb_group_tool.cpp (PCB_GROUP_TOOL::Group), pcbnew/tools/align_distribute_tool.cpp (Init), pcbnew/tools/edit_tool.cpp (MoveExact, makePositioningToolsMenu), pcbnew/tools/position_relative_tool.cpp (PositionRelative: what it takes), pcbnew/tools/edit_tool.cpp (EDIT_TOOL::copyToClipboard and cutToClipboard), pcbnew/tools/pcb_control.cpp (PCB_CONTROL::Paste), pcbnew/tools/edit_tool.cpp (Properties) and pcbnew/edit.cpp (PCB_EDIT_FRAME::OnEditItemRequest: the dialog of each kind), pcbnew/menubar_pcb_editor.cpp, pcbnew/tools/global_edit_tool.cpp (GLOBAL_EDIT_TOOL::ExchangeFootprints: the footprints each action takes), pcbnew/tools/board_editor_control.cpp (BOARD_EDITOR_CONTROL::BoardSetup), pcbnew/tools/pcb_actions.cpp and common/tool/actions.cpp (the names and default keys), pcbnew/widgets/pcb_net_inspector_panel.cpp (PCB_NET_INSPECTOR_PANEL::OnNetsListContextMenu, onDeleteSelectedNet: what a deletion asks and takes) @ 97647cd
// Deliberate differences: with nothing selected a key's action does nothing, where KiCad takes what is under the pointer (Move alone does that here); a right click with nothing selected selects the item under it, as KiCad does, and leaves it selected. During a move only Rotate and Flip act. A footprint's field or drawing named on its own is refused for Move, Rotate, Flip, Mirror and Distribute, and a pad for Distribute, where KiCad edits it inside its footprint; a pad is its footprint for the rest. There is no Override locks, so locks are treated as KiCad treats them with it off. Align refuses a group holding a locked item, as the server does, where KiCad moves the group. Duplicate is its own undo step, and dropping the copies is another. A footprint's pad, field or drawing on its own can't be copied, so it can't be cut either. Copy takes its origin from where the pointer last was over the board, and the selection's centre when it never was. Move Exactly, Position Relative To, Paste Special and Properties open only while nothing is moving. Properties opens for a footprint, a footprint's pad and field, a text, a text box, a dimension, a zone, and any number of tracks and vias together: every other kind has no dialog yet. A menu has no submenus, and the menus hold only the entries that work here, so the footprint attributes submenu and the footprint editor's entry are left out. Place Footprints is named Add Footprint…
// SPDX-License-Identifier: GPL-3.0-or-later
// The edit actions the keys and menus run, each a command on the selection or two, and the
// menus' entries.
import { get } from 'svelte/store';

import { readClipboard, writeClipboard } from './clipboard';
import { footprintOf, LOCKED } from './selection';
import type { NetInfo } from './api';
import type { BoardStore, Fields } from './stores';
import { isTrackOrVia } from './trackvia';
import { THIEVING, ZONE_DIALOGS, zoneKind } from './zone';

export type Action = (store: BoardStore) => Promise<boolean>;

/** The selected items, or none while a move holds them. */
function selected(store: BoardStore): string[] {
  return store.mover?.moving() ? [] : get(store.selection);
}

/** As `selected`, with a footprint's pad given as its footprint. */
function targets(store: BoardStore): string[] {
  return store.mover?.moving() ? [] : store.moveTargets();
}

function rotate(clockwise: boolean): Action {
  return async (store) => {
    if (store.mover?.moving()) {
      store.mover.turn(clockwise);
      return true;
    }
    const ids = targets(store);
    if (ids.length === 0) return false;
    // Seen from the back, KiCad turns the other way, so it turns that way on screen.
    const angle = clockwise !== store.viewer.view_options().from_back ? -90 : 90;
    return (await store.edit({ command: 'rotate_items', ids, angle })) !== null;
  };
}

export const rotateCcw = rotate(false);
export const rotateCw = rotate(true);

export const flip: Action = async (store) => {
  if (store.mover?.moving()) {
    store.mover.flip();
    return true;
  }
  const ids = targets(store);
  if (ids.length === 0) return false;
  return (await store.edit({ command: 'flip_items', ids })) !== null;
};

function mirror(direction: 'horizontal' | 'vertical'): Action {
  return async (store) => {
    const ids = targets(store);
    if (ids.length === 0) return false;
    const result = await store.edit({ command: 'mirror_items', ids, direction });
    if (result === null) return false;
    const skipped = (result.skipped as string[] | undefined) ?? [];
    if (skipped.some((id) => kindOf(store, id) === 'footprint')) {
      store.say('Footprints can’t be mirrored. Use Flip to move them to the other side of the board.');
    } else if (skipped.length > 0) {
      store.say('Items that can’t be mirrored were skipped.');
    }
    return true;
  };
}

export const mirrorH = mirror('horizontal');
export const mirrorV = mirror('vertical');

function kindOf(store: BoardStore, id: string): string | null {
  try {
    return store.viewer.describe(id, '').kind;
  } catch {
    return null;
  }
}

/** The items, each group after what it holds, as KiCad's Delete takes a group's members. */
function withMembers(store: BoardStore, ids: string[]): string[] {
  const out = new Set<string>();
  const add = (id: string) => {
    for (const member of store.viewer.group_members(id)) add(member);
    out.add(id);
  };
  ids.forEach(add);
  return [...out];
}

export const deleteSelection: Action = async (store) => {
  const ids = selected(store);
  if (ids.length === 0) return false;
  // KiCad's Delete only selects the footprint of a selected pad, and the next one deletes it,
  // but it asks about locks first: a locked item refuses the call with the pad still selected.
  const locked = store.viewer.holds_locked(JSON.stringify(ids));
  const owners = ids.map((id) =>
    footprintOf(store.viewer, id) ?? id,
  );
  if (!locked && owners.some((id) => !ids.includes(id))) {
    store.select([...new Set(owners)]);
    return false;
  }
  return (await store.edit({ command: 'delete_items', ids: withMembers(store, ids) })) !== null;
};

/** Copies the items as KiCad's clipboard text, its origin at the anchor of them nearest the
 * pointer, KiCad's `BestDragOrigin`. */
async function copyItems(store: BoardStore, ids: string[]): Promise<boolean> {
  let origin: { x: number; y: number } | undefined;
  const at = store.mover?.pointer();
  if (at) {
    try {
      const [x, y] = Array.from(store.viewer.drag_origin(JSON.stringify(ids), at.x, at.y));
      origin = { x, y };
    } catch {
      // Gone since it was selected: the server says so.
    }
  }
  const text = store.read({ command: 'copy_items', ids, ...origin }).then((result) => {
    // `read` has said why.
    if (result === null) throw new Error('nothing was copied');
    return result.text as string;
  });
  // Not after a wait: the clipboard write starts while the key press still counts.
  let warned = false;
  try {
    await writeClipboard(text, (said) => {
      warned = true;
      store.say(said);
    });
  } catch {
    return false;
  }
  if (!warned) store.say('Selection copied');
  return true;
}

export const copy: Action = async (store) => {
  const ids = selected(store);
  return ids.length > 0 && copyItems(store, ids);
};

/** KiCad's Cut: the copy, then the delete as its own step. A locked item leaves the board and
 * the clipboard as they were. */
export const cut: Action = async (store) => {
  const ids = selected(store);
  if (ids.length === 0) return false;
  if (store.viewer.holds_locked(JSON.stringify(ids))) {
    store.say(LOCKED);
    return false;
  }
  // Read before the copy's wait, which the selection can change during.
  const gone = withMembers(store, ids);
  if (!(await copyItems(store, ids))) return false;
  return (await store.edit({ command: 'delete_items', ids: gone })) !== null;
};

/** The clipboard's text, or null for an empty clipboard. */
async function clipboardText(store: BoardStore): Promise<string | null> {
  const { text } = await readClipboard((said) => store.say(said));
  return text.trim() === '' ? null : text;
}

/** KiCad's Paste (`Ctrl+V`), which keeps every reference. */
export const paste: Action = async (store) => {
  if (store.mover?.moving()) return false;
  const text = await clipboardText(store);
  if (text === null) return false;
  return store.mover?.startPaste(text, { references: 'keep', clearNets: false }) ?? false;
};

/** KiCad's Paste Special, which asks once the clipboard holds some text. Text that can't be
 * pasted is refused after OK, as the ghost is read. */
export const pasteSpecial: Action = async (store) => {
  if (store.mover?.moving()) return false;
  const text = await clipboardText(store);
  if (text === null || store.mover?.moving()) return false;
  store.openDialog('pasteSpecial', { text });
  return true;
};

/** KiCad's Duplicate: the copies are selected and follow the pointer, and abandoning that
 * takes them back. */
export const duplicate: Action = async (store) => {
  const ids = selected(store);
  if (ids.length === 0) return false;
  const done = await store.editThenShow({ command: 'duplicate_items', ids });
  if (done === null) return false;
  const { result, shown } = done;
  // Not shown: the change never reached the page, another board or snapshot replaced it, a
  // move began, or the user picked a selection meanwhile. The copies are then left unselected
  // and nothing moves, on purpose, even though KiCad selects them and starts moving at once:
  // its duplicate is synchronous, so none of that can come between.
  if (!shown) return true;
  const added = result.added as string[];
  store.select(added);
  // Copies the replica doesn't have aren't selected, and there is nothing to move.
  const selection = get(store.selection);
  if (added.every((id) => selection.includes(id))) {
    store.mover?.startMoveTool(() => void store.undoAt(result.revision as number));
  }
  return true;
};

/** In the board editor KiCad numbers no pads, so this is Duplicate. */
export const duplicateIncrement: Action = duplicate;

export const toggleLock: Action = async (store) => {
  // KiCad locks no pad on its own.
  const ids = selected(store).filter((id) => kindOf(store, id) !== 'pad');
  if (ids.length === 0) return false;
  const isLocked = (id: string) =>
    store.viewer.describe(id, '').properties?.some((p) => p.name === 'Locked' && p.value === 'true') ??
    false;
  // As `modifyLockSelected`: one locked item makes it unlock them all.
  const locked = ids.some(isLocked);
  const properties = { Locked: !locked };
  // Unlocking a footprint unlocks everything it holds too: one replica call finds what of
  // that is locked, so unlocking the whole board describes no child.
  const footprints = ids.filter((id) => kindOf(store, id) === 'footprint');
  const children =
    locked && footprints.length > 0
      ? store.viewer.locked_children(JSON.stringify(footprints)).filter((id) => !ids.includes(id))
      : [];
  const all = [...ids, ...new Set(children)];
  return (await store.edit({ command: 'set_properties', ids: all, properties })) !== null;
};

export const group: Action = async (store) => {
  const ids = targets(store);
  if (ids.length < 2) return false;
  const done = await store.editThenShow({ command: 'group_items', ids });
  if (done === null) return false;
  if (done.shown) store.select([done.result.group as string]);
  return true;
};

export const ungroup: Action = async (store) => {
  const ids = selected(store).filter((id) => kindOf(store, id) === 'group');
  if (ids.length === 0) return false;
  const members = ids.flatMap((id) => store.viewer.group_members(id));
  // KiCad's Ungroup checks no locks.
  const command = { command: 'ungroup', ids, include_locked: true } as const;
  const done = await store.editThenShow(command);
  if (done === null) return false;
  if (done.shown) store.select(members);
  return true;
};

export type Alignment = 'left' | 'center_x' | 'right' | 'top' | 'center_y' | 'bottom';

export function align(to: Alignment): Action {
  return async (store) => {
    const ids = selected(store);
    if (ids.length < 2) return false;
    return (await store.edit({ command: 'align_items', ids, to })) !== null;
  };
}

export type Distribution =
  | 'horizontal_centers'
  | 'horizontal_gaps'
  | 'vertical_centers'
  | 'vertical_gaps';

export function distribute(by: Distribution): Action {
  return async (store) => {
    // Unpromoted: KiCad moves a pad inside its footprint, which the server refuses.
    const ids = selected(store);
    if (ids.length < 3) return false;
    return (await store.edit({ command: 'distribute_items', ids, by })) !== null;
  };
}

export const swap: Action = async (store) => {
  // KiCad's Swap drops tracks before it asks about locks.
  const ids = selected(store).filter((id) => kindOf(store, id) !== 'track');
  if (ids.length < 2) return false;
  return (await store.edit({ command: 'swap_positions', ids })) !== null;
};

/** Opens a dialog on the items, unless one is locked: KiCad's tools then do nothing, and
 * say why. */
function dialogOn(store: BoardStore, name: string, ids: string[]): boolean {
  if (ids.length === 0) return false;
  if (store.viewer.holds_locked(JSON.stringify(ids))) {
    store.say(LOCKED);
    return false;
  }
  store.openDialog(name, { ids });
  return true;
}

export const moveExactly: Action = async (store) => dialogOn(store, 'moveExact', targets(store));

/** With its pads as they are: the server moves a pad's footprint, and anchors on the pad. */
export const positionRelative: Action = async (store) =>
  dialogOn(store, 'positionRelative', selected(store));

/** The furthest a board coordinate reaches, in mm: they are 32-bit nanometres. */
const COORDINATE_LIMIT_MM = 2 ** 31 / 1e6;

export const selectAll: Action = async (store) => {
  // The box takes what a click could.
  const far = COORDINATE_LIMIT_MM;
  store.select(store.viewer.items_in_box(-far, -far, far, far, false));
  return true;
};

export const unselectAll: Action = async (store) => {
  store.select([]);
  return true;
};

/** The dialog that edits each kind of item. */
const ITEM_DIALOGS: Partial<Record<string, string>> = {
  footprint: 'footprintProperties',
  pad: 'padProperties',
  field: 'textProperties',
  text: 'textProperties',
  text_box: 'textBoxProperties',
  dimension: 'dimensionProperties',
};

const itemDialog = (store: BoardStore, id: string) => ITEM_DIALOGS[kindOf(store, id) ?? ''];

/** Opens the properties dialog of an item. False for one with no dialog. */
export function openItemDialog(store: BoardStore, id: string): boolean {
  if (isTrackOrVia(store.viewer, [id])) {
    store.openDialog('trackViaProperties', { ids: [id] });
    return true;
  }
  if (kindOf(store, id) === 'zone') {
    const settings = store.viewer.describe(id, '').zone_settings;
    if (settings) store.openDialog(ZONE_DIALOGS[zoneKind(settings)], { id });
    else store.say(THIEVING);
    return true;
  }
  const name = itemDialog(store, id);
  if (!name) return false;
  store.openDialog(name, { id });
  return true;
}

/** Whether Properties has a dialog for the selection. */
const hasProperties = (store: BoardStore, ids: string[]) =>
  isTrackOrVia(store.viewer, ids) ||
  (ids.length === 1 && (kindOf(store, ids[0]) === 'zone' || itemDialog(store, ids[0]) !== undefined));

/** KiCad's Properties (`E`), on the one selected item: a footprint's pad and field stay
 * themselves. */
export const properties: Action = async (store) => {
  const ids = selected(store);
  if (ids.length > 1 && isTrackOrVia(store.viewer, ids)) {
    store.openDialog('trackViaProperties', { ids });
    return true;
  }
  return ids.length === 1 && openItemDialog(store, ids[0]);
};

/** KiCad's Place Footprints (`A`): the chooser, then the footprint under the pointer. Nothing
 * while something is moving, which KiCad's tool refuses too. */
export const placeFootprint: Action = async (store) => {
  if (store.mover && !store.mover.placeTool()) return false;
  store.openDialog('footprintChooser');
  return true;
};

/** Opens a board-wide tool's dialog, but not while something is moving. */
function tool(store: BoardStore, name: string, props: object = {}): boolean {
  if (get(store.board) === null || store.mover?.moving()) return false;
  store.openDialog(name, props);
  return true;
}

/** KiCad's Update and Change Footprints, on the selected footprints. */
function exchange(store: BoardStore, mode: 'update' | 'change'): boolean {
  const ids = get(store.selection).filter((id) => kindOf(store, id) === 'footprint');
  return tool(store, 'exchangeFootprints', { mode, ids, selected: ids.length > 0 });
}

export const updateFootprints: Action = async (store) => exchange(store, 'update');
export const changeFootprints: Action = async (store) => exchange(store, 'change');
export const editTracksAndVias: Action = async (store) => tool(store, 'globalEditTracksVias');
export const editTextAndGraphics: Action = async (store) => tool(store, 'globalEditTextGraphics');
export const cleanupTracksAndVias: Action = async (store) => tool(store, 'cleanupTracksVias');
export const removeUnusedPads: Action = async (store) => tool(store, 'removeUnusedPads');

/** Preferences > Manage Footprint Libraries. */
export const manageFootprintLibraries: Action = async (store) => tool(store, 'libraryTables');

export function preferencesMenu(store: BoardStore): MenuEntry[] {
  const ready = get(store.board) !== null && !store.mover?.moving();
  const run = () => manageFootprintLibraries(store);
  return [entry('Manage Footprint Libraries…', run, undefined, ready)];
}

/** The net list's context menu: KiCad's Rename Selected Net and Delete Selected Net. */
export function netMenu(store: BoardStore, net: NetInfo): MenuEntry[] {
  const ready = !store.mover?.moving();
  return [
    entry('Rename Net…', () => store.openDialog('renameNet', { net: net.name }), undefined, ready),
    entry('Delete Net', () => deleteNet(store, net), undefined, ready),
  ];
}

/** KiCad's inspector deletes a net whatever is locked, and asks first when pads use it. */
function deleteNet(store: BoardStore, net: NetInfo): void {
  if (net.pads > 0) store.openDialog('deleteNet', { net: net.name });
  else void store.edit(deleteNetFields(net.name));
}

export const deleteNetFields = (net: string): Fields => ({
  command: 'delete_net',
  net,
  include_locked: true,
});

export function toolsMenu(store: BoardStore): MenuEntry[] {
  const ready = get(store.board) !== null && !store.mover?.moving();
  const action = (label: string, run: Action) => entry(label, () => run(store), undefined, ready);
  return [
    action('Update Footprints from Library…', updateFootprints),
    'separator',
    action('Cleanup Tracks & Vias…', cleanupTracksAndVias),
    action('Remove Unused Pads…', removeUnusedPads),
  ];
}

export interface MenuItem {
  label: string;
  /** The key that does the same, as the menu shows it. */
  key?: string;
  enabled: boolean;
  /** Set for an entry that switches something, and whether it is on. */
  checked?: boolean;
  run: () => unknown;
}

export type MenuEntry = MenuItem | 'separator';

function entry(label: string, run: () => unknown, key?: string, enabled = true): MenuItem {
  return { label, key, enabled, run };
}

/** The modifier's name: Cmd on a Mac. */
function modifier(mac: boolean): string {
  return mac ? 'Cmd' : 'Ctrl';
}

export async function boardSetup(store: BoardStore): Promise<boolean> {
  store.openDialog('boardSetup');
  return true;
}

export function fileMenu(store: BoardStore, mac: boolean): MenuEntry[] {
  return [
    entry('Save', () => store.save(false), `${modifier(mac)}+S`),
    'separator',
    entry('Board Setup…', () => boardSetup(store), '', get(store.board) !== null && !store.mover?.moving()),
  ];
}

export function editMenu(store: BoardStore, mac: boolean): MenuEntry[] {
  const mod = modifier(mac);
  const some = get(store.selection).length > 0;
  const ready = get(store.board) !== null && !store.mover?.moving();
  return [
    entry('Undo', () => store.undo(), `${mod}+Z`),
    entry('Redo', () => store.redo(), `${mod}+Shift+Z`),
    'separator',
    entry('Cut', () => cut(store), `${mod}+X`, some),
    entry('Copy', () => copy(store), `${mod}+C`, some),
    entry('Paste', () => paste(store), `${mod}+V`),
    entry('Paste Special…', () => pasteSpecial(store), `${mod}+Shift+V`),
    entry('Delete', () => deleteSelection(store), 'Del', some),
    entry('Duplicate', () => duplicate(store), `${mod}+D`, some),
    'separator',
    entry('Select All', () => selectAll(store), `${mod}+A`),
    entry('Unselect All', () => unselectAll(store), `${mod}+Shift+A`, some),
    'separator',
    entry('Edit Track & Via Properties…', () => editTracksAndVias(store), undefined, ready),
    entry('Edit Text & Graphics Properties…', () => editTextAndGraphics(store), undefined, ready),
    entry('Change Footprints…', () => changeFootprints(store), undefined, ready),
    'separator',
    entry('Properties…', () => properties(store), 'E', hasProperties(store, get(store.selection))),
  ];
}

export function placeMenu(store: BoardStore): MenuEntry[] {
  return [entry('Add Footprint…', () => placeFootprint(store), 'A')];
}

export function viewMenu(store: BoardStore, mac: boolean): MenuEntry[] {
  const options = get(store.viewOptions);
  const toggle = (label: string, key: 'fromBack' | 'padNumbers' | 'ratsnestCurved') => ({
    ...entry(label, () => store.setViewOptions({ [key]: !options[key] })),
    checked: options[key],
  });
  return [
    entry('Zoom to Fit', () => store.fit(), mac ? 'Cmd+0' : 'Home'),
    'separator',
    toggle('Flip Board View', 'fromBack'),
    toggle('Show Pad Numbers', 'padNumbers'),
    toggle('Curved Ratsnest Lines', 'ratsnestCurved'),
    entry('Inactive Layer View Mode', () => store.cycleHighContrast(), 'H'),
    {
      ...entry('Local Ratsnest', () => store.localRatsnest.toggle()),
      checked: get(store.localRatsnest.active),
    },
  ];
}

/** The board's context menu: as KiCad's, only what applies to the selection. */
export function contextMenu(store: BoardStore, mac: boolean): MenuEntry[] {
  const mod = modifier(mac);
  const ids = get(store.selection);
  const kinds = ids.map((id) => kindOf(store, id));
  const some = ids.length > 0;
  const two = ids.length > 1;
  const three = ids.length > 2;
  const mirrorable = kinds.some((kind) => kind !== 'pad');
  const footprints = some && kinds.every((kind) => kind === 'footprint');
  const action = (label: string, run: Action, enabled: boolean, key?: string) =>
    entry(label, () => run(store), key, enabled);
  return tidy([
    action('Select All', selectAll, true, `${mod}+A`),
    action('Unselect All', unselectAll, some, `${mod}+Shift+A`),
    'separator',
    entry('Move', () => store.mover?.startMoveTool(), 'M', some),
    action('Change Side / Flip', flip, some, 'F'),
    action('Swap', swap, two, mac ? 'Option+S' : 'Alt+S'),
    'separator',
    action('Group', group, two),
    action('Ungroup', ungroup, kinds.includes('group')),
    action('Toggle Lock', toggleLock, kinds.some((kind) => kind !== 'pad'), 'L'),
    'separator',
    action('Update Footprint…', updateFootprints, footprints && !two),
    action('Update Footprints from Library…', updateFootprints, footprints && two),
    action('Change Footprint…', changeFootprints, footprints && !two),
    action('Change Footprints…', changeFootprints, footprints && two),
    'separator',
    action('Rotate Counterclockwise', rotateCcw, some, 'R'),
    action('Rotate Clockwise', rotateCw, some, 'Shift+R'),
    action('Mirror Horizontally', mirrorH, mirrorable),
    action('Mirror Vertically', mirrorV, mirrorable),
    'separator',
    action('Move Exactly…', moveExactly, some, 'Shift+M'),
    action('Position Relative To…', positionRelative, some, 'Shift+P'),
    'separator',
    action('Align to Left', align('left'), two),
    action('Align to Horizontal Center', align('center_x'), two),
    action('Align to Right', align('right'), two),
    action('Align to Top', align('top'), two),
    action('Align to Vertical Center', align('center_y'), two),
    action('Align to Bottom', align('bottom'), two),
    'separator',
    action('Distribute Horizontally by Centers', distribute('horizontal_centers'), three),
    action('Distribute Horizontally with Even Gaps', distribute('horizontal_gaps'), three),
    action('Distribute Vertically by Centers', distribute('vertical_centers'), three),
    action('Distribute Vertically with Even Gaps', distribute('vertical_gaps'), three),
    'separator',
    action('Cut', cut, some, `${mod}+X`),
    action('Copy', copy, some, `${mod}+C`),
    action('Paste', paste, true, `${mod}+V`),
    action('Paste Special…', pasteSpecial, true, `${mod}+Shift+V`),
    action('Duplicate', duplicate, some, `${mod}+D`),
    action('Delete', deleteSelection, some, 'Del'),
    'separator',
    action('Properties…', properties, hasProperties(store, ids), 'E'),
  ]);
}

/** The entries that apply, with a separator only between two of them. */
function tidy(entries: MenuEntry[]): MenuEntry[] {
  const out: MenuEntry[] = [];
  for (const e of entries) {
    if (e === 'separator') {
      if (out.length > 0 && out.at(-1) !== 'separator') out.push(e);
    } else if (e.enabled) out.push(e);
  }
  if (out.at(-1) === 'separator') out.pop();
  return out;
}
