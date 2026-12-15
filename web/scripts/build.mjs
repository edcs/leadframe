// SPDX-License-Identifier: GPL-3.0-or-later
// Builds the web app into `web/dist`, building the wasm bindings first if they are missing.

import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const web = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const run = (cmd, args) => execFileSync(cmd, args, { stdio: 'inherit', cwd: web });

if (!existsSync(join(web, 'src', 'lib', 'wasm', 'lf_wasm_bg.wasm'))) {
  run(process.execPath, [join(web, 'scripts', 'build-wasm.mjs')]);
}
run(join(web, 'node_modules', '.bin', 'vite'), ['build']);
