// Ported from KiCad: none (KiCad reaches the system clipboard through wxWidgets)
// Deliberate differences: a browser may have no clipboard for the page (plain http from another machine) or refuse it. The text is then kept in the app, so copy and paste still work in this tab, but nothing goes to or comes from KiCad.
// SPDX-License-Identifier: GPL-3.0-or-later
// The system clipboard's text, with an in-app buffer behind it.

/** Where a text went, or came from. */
export type ClipboardPlace = 'system' | 'local';

const UNREACHABLE =
  'The system clipboard can’t be reached, so copy and paste stay inside this page.';

let buffer = '';
let said = false;

/** Says, once in the page's life, that the system clipboard is out of reach. */
function fallBack(say: (text: string) => void): 'local' {
  if (!said) say(UNREACHABLE);
  said = true;
  return 'local';
}

/** Forgets the buffer and what was said, for the tests. */
export function resetClipboard(): void {
  buffer = '';
  said = false;
}

/** Puts `text` on the system clipboard, or keeps it in the app when the browser won't. */
export async function writeClipboard(
  text: string,
  say: (text: string) => void = () => {},
): Promise<ClipboardPlace> {
  buffer = text;
  try {
    // `navigator.clipboard` is missing where the page isn't a secure context.
    await navigator.clipboard.writeText(text);
    return 'system';
  } catch {
    return fallBack(say);
  }
}

/** The system clipboard's text, or the app's when the browser won't give it. */
export async function readClipboard(
  say: (text: string) => void = () => {},
): Promise<{ text: string; from: ClipboardPlace }> {
  try {
    return { text: await navigator.clipboard.readText(), from: 'system' };
  } catch {
    return { text: buffer, from: fallBack(say) };
  }
}
