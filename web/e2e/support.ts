// SPDX-License-Identifier: GPL-3.0-or-later
// Test support: a `leadframe serve` per test on a free port over a scratch copy of a demo
// project, an MCP client for it, and small page helpers.
import { type ChildProcess, spawn } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { test as base, expect, type Page } from '@playwright/test';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '../..');

export const DEMO = 'pic_programmer';
export const BOARD = 'pic_programmer.kicad_pcb';
/** A footprint that exists on the demo board. */
export const REF = 'U1';

/** Where each running server's PID is recorded, one file per PID, for the global teardown. */
export const PID_DIR = join(repo, 'target/tmp/e2e/pids');

/** Resolves with the address the server printed once it is listening: `Serving … at http://addr/`. */
function waitForServer(child: ChildProcess): Promise<string> {
  return new Promise((ok, fail) => {
    let out = '';
    const timer = setTimeout(() => fail(new Error(`leadframe did not start:\n${out}`)), 30_000);
    child.stdout!.on('data', (chunk) => {
      out += chunk;
      const m = /Serving .* at (http:\/\/[^\s/]+)\//.exec(out);
      if (m) {
        clearTimeout(timer);
        ok(m[1]);
      }
    });
    child.once('exit', (code) => {
      clearTimeout(timer);
      fail(new Error(`leadframe exited with ${code}:\n${out}`));
    });
  });
}

export interface Served {
  url: string;
  project: string;
}

export interface Footprint {
  reference: string;
  position_mm: { x: number; y: number };
  rotation_deg: number;
}

/** An MCP client over Streamable HTTP, as an agent would connect. */
export class Agent {
  constructor(private client: Client) {}

  static async connect(url: string, name: string): Promise<Agent> {
    const client = new Client({ name, version: '1.0.0' });
    await client.connect(new StreamableHTTPClientTransport(new URL(`${url}/mcp`)));
    return new Agent(client);
  }

  /** The structured result of a tool call; a tool error throws. */
  async call(name: string, args: Record<string, unknown> = {}) {
    const r = await this.client.callTool({ name, arguments: args });
    if (r.isError) throw new Error(`${name}: ${JSON.stringify(r.content)}`);
    return r.structuredContent as Record<string, any>;
  }

  async footprint(reference: string): Promise<Footprint> {
    const r = await this.call('list_footprints', { board: BOARD });
    const f = (r.footprints as Footprint[]).find((f) => f.reference === reference);
    if (!f) throw new Error(`no footprint ${reference}`);
    return f;
  }

  close() {
    return this.client.close();
  }
}

/** The UUID of the footprint with this reference, in a board file's text. */
function footprintUuid(text: string, reference: string): string {
  const at = text.indexOf(`(property "Reference" "${reference}"`);
  if (at < 0) throw new Error(`no footprint ${reference} in the board file`);
  const start = text.lastIndexOf('(footprint ', at);
  const m = /\(uuid "([^"]+)"\)/.exec(text.slice(start, at));
  if (!m) throw new Error(`footprint ${reference} has no uuid`);
  return m[1];
}

/** The board file with one more group, of the footprints with these references. */
export function withGroup(text: string, references: string[]): string {
  const members = references.map((r) => `"${footprintUuid(text, r)}"`).join(' ');
  const group = `\t(group ""\n\t\t(uuid "6b0e2f4a-1c3d-4e5f-8a9b-0c1d2e3f4a5b")\n\t\t(members ${members})\n\t)\n`;
  const end = text.lastIndexOf(')');
  return text.slice(0, end) + group + text.slice(end);
}

/** KiCad's stock footprint library and table, from the `kicad-nightly` package the oracle pins. */
export const STOCK_FOOTPRINTS = '/usr/share/kicad-nightly/footprints';
export const STOCK_TEMPLATE = '/usr/share/kicad-nightly/template';

/** Whether KiCad's stock footprint library is on this machine. */
export const hasStockLibraries = () =>
  existsSync(STOCK_FOOTPRINTS) && existsSync(join(STOCK_TEMPLATE, 'fp-lib-table'));

/** The environment of a server that reads KiCad's stock libraries, with a settings folder of
 * its own under `dir` in place of this machine's. */
export function stockLibraryEnv(dir: string): Record<string, string> {
  mkdirSync(join(dir, '11.0'), { recursive: true });
  return {
    KICAD_CONFIG_HOME: dir,
    KICAD11_FOOTPRINT_DIR: STOCK_FOOTPRINTS,
    KICAD11_TEMPLATE_DIR: STOCK_TEMPLATE,
  };
}

interface Options {
  grouped: string[];
  fixture: string | null;
  source: string | null;
  blank: boolean;
  stockLibraries: boolean;
}

export const test = base.extend<{ served: Served; agent: Agent } & Options>({
  /** Footprints the board copy puts in one group, by reference; none by default. */
  grouped: [[], { option: true }],
  /** A project under `e2e/fixtures` to serve, by its directory's name, in place of the demo. */
  fixture: [null, { option: true }],
  /** A board under `vendor/kicad` to serve in place of the demo, with its project file. */
  source: [null, { option: true }],
  /** Serve an empty folder, for a test that makes its own board. */
  blank: [false, { option: true }],
  /** Read KiCad's stock footprint library (see `stockLibraryEnv`), not this machine's tables. */
  stockLibraries: [false, { option: true }],
  // An uncaught error in the page fails the test when it ends. Throwing from the listener
  // would only surface as an unhandled error in the runner.
  page: async ({ page }, use) => {
    const errors: string[] = [];
    page.on('pageerror', (e) => errors.push(e.stack ?? e.message));
    await use(page);
    expect(errors).toEqual([]);
  },
  served: async ({ grouped, fixture, source, blank, stockLibraries }, use, info) => {
    const bin = join(repo, 'target/debug/leadframe');
    const dist = join(repo, 'web/dist');
    if (!existsSync(bin)) throw new Error('run `cargo build -p lf-server` first');
    if (!existsSync(join(dist, 'index.html'))) throw new Error('run `pnpm -C web build` first');
    const project = join(repo, 'target/tmp/e2e', `${info.workerIndex}-${info.testId}`);
    rmSync(project, { recursive: true, force: true });
    mkdirSync(project, { recursive: true });
    if (blank) {
      // Nothing to copy.
    } else if (fixture) {
      const dir = join(here, 'fixtures', fixture);
      cpSync(dir, project, { recursive: true });
    } else if (source) {
      const from = join(repo, 'vendor/kicad', source);
      const name = from.split('/').pop()!.replace(/\.kicad_pcb$/, '');
      for (const ext of ['kicad_pcb', 'kicad_pro']) {
        const file = from.replace(/\.kicad_pcb$/, `.${ext}`);
        if (existsSync(file)) cpSync(file, join(project, `${name}.${ext}`));
      }
    } else {
      const demo = join(repo, 'vendor/kicad/demos', DEMO);
      for (const ext of ['kicad_pcb', 'kicad_pro']) {
        cpSync(join(demo, `${DEMO}.${ext}`), join(project, `${DEMO}.${ext}`));
      }
    }
    if (grouped.length > 0) {
      const board = join(project, BOARD);
      writeFileSync(board, withGroup(readFileSync(board, 'utf8'), grouped));
    }
    // A project with KiCad settings of its own reads those, not this machine's.
    const config = join(project, 'config');
    const env = stockLibraries
      ? { ...process.env, ...stockLibraryEnv(config) }
      : existsSync(config)
        ? { ...process.env, KICAD_CONFIG_HOME: config }
        : process.env;
    // Port 0 lets the server pick, so no port is free one moment and taken the next.
    const child = spawn(bin, ['serve', project, '--bind', '127.0.0.1:0', '--web-dir', dist], {
      stdio: ['ignore', 'pipe', 'inherit'],
      env,
    });
    mkdirSync(PID_DIR, { recursive: true });
    const pidFile = join(PID_DIR, String(child.pid));
    writeFileSync(pidFile, `${child.pid}\n`);
    try {
      const url = await waitForServer(child);
      await use({ url, project });
    } finally {
      child.kill('SIGTERM');
      await new Promise((r) => (child.exitCode !== null ? r(null) : child.once('exit', r)));
      rmSync(pidFile, { force: true });
      rmSync(project, { recursive: true, force: true });
    }
  },
  agent: async ({ served }, use) => {
    const agent = await Agent.connect(served.url, 'e2e-agent');
    try {
      await use(agent);
    } finally {
      await agent.close();
    }
  },
});

export { expect };

/** Opens the app on the demo board, or another, and waits until its footprints are drawn. */
export async function openApp(page: Page, served: Served, board = BOARD) {
  // `?debug` exposes `window.__leadframe`, which the helpers below read.
  await page.goto(`${served.url}/?debug&board=${encodeURIComponent(board)}`);
  await page.waitForFunction(() => (window as any).__leadframe?.viewer.footprints().length > 0);
  await expect(page.locator('footer .rev')).toHaveText('rev 0');
}

export const revText = (page: Page) => page.locator('footer .rev');
export const originText = (page: Page) => page.locator('footer .origin');

export interface Spot {
  x: number;
  y: number;
  angle: number;
  px: number;
  py: number;
}

/** A footprint's position and rotation in the viewer, and its pixel on the page. */
export function spot(page: Page, reference: string): Promise<Spot> {
  return page.evaluate((reference) => {
    const { viewer } = (window as any).__leadframe;
    const f = viewer.footprints().find((f: any) => f.reference === reference);
    const s = viewer.to_screen(f.x, f.y);
    const r = document.querySelector('canvas')!.getBoundingClientRect();
    return { x: f.x, y: f.y, angle: f.angle, px: r.left + s[0], py: r.top + s[1] };
  }, reference);
}

/** Two pads on different footprints whose centres a click on them snaps to, with the page
 * point to click. */
export function twoPads(page: Page) {
  return page.evaluate(() => {
    const { viewer } = (window as any).__leadframe;
    const canvas = document.querySelector('canvas')!;
    const r = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const found: { id: string; owner: string; x: number; y: number }[] = [];
    for (const item of viewer.find(JSON.stringify({ kinds: ['pad'], limit: 2000 }), '').items) {
      const p = item.position_mm;
      const [px, py] = viewer.to_screen(p.x, p.y);
      if (px < 20 || py < 20 || px > canvas.width - 20 || py > canvas.height - 20) continue;
      const s = viewer.snap(px, py, 25 * dpr);
      if (!s || Math.abs(s.x - p.x) > 1e-6 || Math.abs(s.y - p.y) > 1e-6) continue;
      if (found.some((f) => f.owner === item.owner)) continue;
      found.push({ id: item.id, owner: item.owner, x: r.left + px / dpr, y: r.top + py / dpr });
      if (found.length === 2) return found;
    }
    throw new Error('no two pads to measure between');
  });
}
