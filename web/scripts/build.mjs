// SPDX-License-Identifier: GPL-3.0-or-later
// Builds the web app into `web/dist`, building the wasm bindings first if they are missing or
// older than any Rust source they are built from.

import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const web = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const run = (cmd, args) => execFileSync(cmd, args, { stdio: 'inherit', cwd: web });

const wasm = join(web, 'src', 'lib', 'wasm', 'lf_wasm_bg.wasm');

/** The newest modification time of any file under `dir`, in milliseconds. */
function newest(dir) {
  let latest = 0;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) latest = Math.max(latest, newest(path));
    else if (entry.isFile()) latest = Math.max(latest, statSync(path).mtimeMs);
  }
  return latest;
}

const root = resolve(web, '..');
const sources = Math.max(
  newest(join(root, 'crates')),
  statSync(join(root, 'Cargo.lock')).mtimeMs,
);
if (!existsSync(wasm) || statSync(wasm).mtimeMs < sources) {
  run(process.execPath, [join(web, 'scripts', 'build-wasm.mjs')]);
}
// Types first, so a type error stops the build. CI checks them in their own step, so its
// build steps set LEADFRAME_SKIP_TYPECHECK=1 instead of checking again.
if (process.env.LEADFRAME_SKIP_TYPECHECK !== '1') {
  run(join(web, 'node_modules', '.bin', 'svelte-check'), [
    '--tsconfig',
    './tsconfig.json',
    '--compiler-warnings',
    'state_referenced_locally:ignore',
  ]);
}
run(join(web, 'node_modules', '.bin', 'vite'), ['build']);
