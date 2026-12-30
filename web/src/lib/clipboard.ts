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

/** Starts a write that takes its text later, while the key or click that asked for it still
 * counts: Safari and Firefox refuse one made after waiting on the server. False where the
 * browser can't, or won't. */
function writeLater(text: Promise<string>): Promise<boolean> {
  try {
    const blob = text.then((t) => new Blob([t], { type: 'text/plain' }));
    // A text that never comes is the caller's to report.
    blob.catch(() => {});
    return navigator.clipboard.write([new ClipboardItem({ 'text/plain': blob })]).then(
      () => true,
      () => false,
    );
  } catch {
    return Promise.resolve(false);
  }
}

/** Puts `text` on the system clipboard, or keeps it in the app when the browser won't. Call it
 * from the key or click itself, with a promise of the text if it isn't known yet. It rejects
 * only if that promise does, and then nothing changes. */
export async function writeClipboard(
  text: string | Promise<string>,
  say: (text: string) => void = () => {},
): Promise<ClipboardPlace> {
  const wanted = Promise.resolve(text);
  const later = writeLater(wanted);
  const value = await wanted;
  buffer = value;
  if (await later) return 'system';
  try {
    // `navigator.clipboard` is missing where the page isn't a secure context.
    await navigator.clipboard.writeText(value);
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
