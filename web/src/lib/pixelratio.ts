// SPDX-License-Identifier: GPL-3.0-or-later
// The device pixel ratio changes when the window moves to a display with another one, which
// no resize reports when the window keeps its size in CSS pixels.

type PixelWindow = Pick<Window, 'devicePixelRatio' | 'matchMedia'>;

/** Calls `onChange` with the new ratio each time the device pixel ratio changes, until the
 * returned function is called. A `(resolution: …dppx)` query matches only the ratio it names,
 * so each change sets up a query for the ratio that replaced it. */
export function watchPixelRatio(win: PixelWindow, onChange: (ratio: number) => void): () => void {
  if (typeof win.matchMedia !== 'function') return () => {};
  let query: MediaQueryList | null = null;
  const listen = () => {
    query = win.matchMedia(`(resolution: ${win.devicePixelRatio || 1}dppx)`);
    query.addEventListener('change', changed);
  };
  function changed() {
    query?.removeEventListener('change', changed);
    listen();
    onChange(win.devicePixelRatio || 1);
  }
  listen();
  return () => query?.removeEventListener('change', changed);
}
