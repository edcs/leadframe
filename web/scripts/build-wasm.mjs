// SPDX-License-Identifier: GPL-3.0-or-later
// Builds `lf-wasm` for the browser and writes the bindings to `web/src/lib/wasm/`.
//
// `wasm-bindgen-cli` has to match the `wasm-bindgen` crate in Cargo.lock, so it is installed
// under `target/tools` at that version (never globally) when it is missing or differs.

import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const tools = join(root, 'target', 'tools');
const out = join(root, 'web', 'src', 'lib', 'wasm');
const profile = 'wasm-release';

function run(cmd, args, options = {}) {
  execFileSync(cmd, args, { stdio: 'inherit', cwd: root, ...options });
}

function lockedVersion(crate) {
  const lock = readFileSync(join(root, 'Cargo.lock'), 'utf8');
  const m = new RegExp(`name = "${crate}"\\nversion = "([^"]+)"`).exec(lock);
  if (!m) throw new Error(`${crate} is not in Cargo.lock`);
  return m[1];
}

function installedVersion(bin) {
  if (!existsSync(bin)) return null;
  const text = execFileSync(bin, ['--version'], { encoding: 'utf8' });
  return /(\d+\.\d+\.\d+)/.exec(text)?.[1] ?? null;
}

const version = lockedVersion('wasm-bindgen');
const bindgen = join(tools, 'bin', 'wasm-bindgen');
if (installedVersion(bindgen) !== version) {
  console.log(`installing wasm-bindgen-cli ${version} under target/tools`);
  run('cargo', ['install', '--root', tools, '--version', version, '--locked', 'wasm-bindgen-cli']);
}

run('cargo', [
  'build',
  '--target',
  'wasm32-unknown-unknown',
  '-p',
  'lf-wasm',
  '--profile',
  profile,
]);

const wasm = join(root, 'target', 'wasm32-unknown-unknown', profile, 'lf_wasm.wasm');
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
run(bindgen, ['--target', 'web', '--out-dir', out, '--out-name', 'lf_wasm', wasm]);

const bg = join(out, 'lf_wasm_bg.wasm');
const unoptimized = statSync(bg).size;
// `binaryen` from npm, so no system install is needed. The feature flags are the ones the
// Rust toolchain's wasm32-unknown-unknown output uses.
const wasmOpt = join(root, 'web', 'node_modules', 'binaryen', 'bin', 'wasm-opt');
run(process.execPath, [
  wasmOpt,
  '-Oz',
  '--enable-bulk-memory',
  '--enable-nontrapping-float-to-int',
  '--enable-sign-ext',
  '--enable-mutable-globals',
  '--enable-simd',
  '-o',
  bg,
  bg,
]);
const raw = statSync(bg).size;
console.log(`wasm-opt -Oz: ${unoptimized} -> ${raw} bytes`);
const gzipped = gzipSync(readFileSync(bg), { level: 9 }).length;
console.log(`lf_wasm_bg.wasm: ${raw} bytes, ${gzipped} bytes gzipped`);
