// SPDX-License-Identifier: GPL-3.0-or-later
// Test support: a `leadframe serve` per test on a free port over a scratch copy of a demo
// project, an MCP client for it, and small page helpers.
import { type ChildProcess, spawn } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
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

function freePort(): Promise<number> {
  return new Promise((ok, fail) => {
    const s = createServer();
    s.once('error', fail);
    s.listen(0, '127.0.0.1', () => {
      const { port } = s.address() as { port: number };
      s.close(() => ok(port));
    });
  });
}

async function waitForServer(url: string, child: ChildProcess) {
  const deadline = Date.now() + 30_000;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) throw new Error(`leadframe exited with ${child.exitCode}`);
    try {
      if ((await fetch(`${url}/boards.json`)).ok) return;
    } catch {
      // not listening yet
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error('leadframe did not start');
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

export const test = base.extend<{ served: Served; agent: Agent }>({
  served: async ({}, use, info) => {
    const bin = join(repo, 'target/debug/leadframe');
    const dist = join(repo, 'web/dist');
    if (!existsSync(bin)) throw new Error('run `cargo build -p lf-server` first');
    if (!existsSync(join(dist, 'index.html'))) throw new Error('run `pnpm -C web build` first');
    const project = join(repo, 'target/tmp/e2e', `${info.workerIndex}-${info.testId}`);
    rmSync(project, { recursive: true, force: true });
    mkdirSync(project, { recursive: true });
    const demo = join(repo, 'vendor/kicad/demos', DEMO);
    for (const ext of ['kicad_pcb', 'kicad_pro']) {
      cpSync(join(demo, `${DEMO}.${ext}`), join(project, `${DEMO}.${ext}`));
    }
    const port = await freePort();
    const url = `http://127.0.0.1:${port}`;
    const child = spawn(bin, ['serve', project, '--bind', `127.0.0.1:${port}`, '--web-dir', dist], {
      stdio: ['ignore', 'ignore', 'inherit'],
    });
    try {
      await waitForServer(url, child);
      await use({ url, project });
    } finally {
      child.kill('SIGTERM');
      await new Promise((r) => (child.exitCode !== null ? r(null) : child.once('exit', r)));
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

/** Opens the app on the demo board and waits until its footprints are drawn. */
export async function openApp(page: Page, served: Served) {
  page.on('pageerror', (e) => {
    throw e;
  });
  await page.goto(`${served.url}/?board=${encodeURIComponent(BOARD)}`);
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
