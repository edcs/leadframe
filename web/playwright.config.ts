// SPDX-License-Identifier: GPL-3.0-or-later
import { defineConfig } from '@playwright/test';

// The specs start their own `leadframe serve` per test (see e2e/support.ts), so there is no
// webServer here. Build first: `cargo build -p lf-server` and `pnpm -C web build`.
// Run with `--workers=2`; each worker is a full browser.
export default defineConfig({
  testDir: './e2e',
  timeout: 60_000,
  fullyParallel: false,
  retries: 0,
  // A failed test leaves its trace, and the HTML report, for CI to upload.
  reporter: [['list'], ['html', { outputFolder: '../target/tmp/playwright-report', open: 'never' }]],
  globalTeardown: './e2e/teardown.ts',
  outputDir: '../target/tmp/playwright-results',
  use: {
    trace: 'retain-on-failure',
    // WebGL2 is the app's default backend; no `?gpu=` here.
    launchOptions: {
      executablePath: process.env.LEADFRAME_CHROMIUM || undefined,
      // Only where the sandbox can't start (a container as root, as in CI).
      args: process.env.CI || process.env.LEADFRAME_CHROMIUM_NO_SANDBOX ? ['--no-sandbox'] : [],
    },
    viewport: { width: 1280, height: 800 },
  },
});
