// Ported from KiCad: pcbnew/widgets/pcb_net_inspector_panel.cpp (PCB_NET_INSPECTOR_PANEL::onRenameSelectedNet: the name edited and its checks), common/string_utils.cpp (EscapeString for CTX_NETNAME, UnescapeString) @ 97647cd
// Deliberate differences: braces that hold no escape's name are left as they are, without looking for escapes inside them.
// SPDX-License-Identifier: GPL-3.0-or-later
// What Rename Net shows of a net's name, and the name its OK asks for.

const ESCAPES: Record<string, string> = {
  dblquote: '"',
  quote: "'",
  lt: '<',
  gt: '>',
  backslash: '\\',
  slash: '/',
  bar: '|',
  comma: ',',
  colon: ':',
  space: ' ',
  dollar: '$',
  tab: '\t',
  return: '\n',
  brace: '{',
};

/** A name as KiCad shows it. */
export function unescapeName(name: string): string {
  // `${...}` and the overbar, superscript and subscript markers keep their braces.
  return name.replace(/(?<![$~^_])\{([a-z]+)\}/g, (all, token) => ESCAPES[token] ?? all);
}

/** The part of a net's name that Rename Net edits: after the last `/`. */
export function shortNetName(full: string): string {
  return unescapeName(full.slice(full.lastIndexOf('/') + 1));
}

/** What `typed` renames the net `full` to, among the board's `names`: the whole new name, null
 * for no change, or why KiCad refuses it. */
export function renamedNet(
  full: string,
  typed: string,
  names: string[],
): { name: string | null } | { error: string } {
  if (typed === shortNetName(full)) return { name: null };
  if (typed === '') return { error: 'Net name cannot be empty.' };
  const short = typed.replace(/[\r\n]/g, '').replaceAll('/', '{slash}');
  const name = full.slice(0, full.lastIndexOf('/') + 1) + short;
  if (names.includes(short) || names.includes(name)) {
    return { error: `Net name '${typed}' is already in use.` };
  }
  return { name };
}
