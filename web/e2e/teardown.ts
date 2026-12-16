// SPDX-License-Identifier: GPL-3.0-or-later
// Kills any `leadframe serve` a test left running, for a run that was interrupted before a
// fixture's cleanup. Each server's PID is a file in `PID_DIR`; a clean exit removes its own.
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, rmSync } from 'node:fs';
import { PID_DIR } from './support';

function isLeadframe(pid: number): boolean {
  try {
    // The PID may have been reused since: only a leadframe process is killed.
    return execFileSync('ps', ['-p', String(pid), '-o', 'comm='], { encoding: 'utf8' }).includes(
      'leadframe',
    );
  } catch {
    return false;
  }
}

export default function globalTeardown() {
  if (!existsSync(PID_DIR)) return;
  for (const name of readdirSync(PID_DIR)) {
    const pid = Number(name);
    if (Number.isInteger(pid) && pid > 0 && isLeadframe(pid)) {
      try {
        process.kill(pid, 'SIGKILL');
      } catch {
        // gone already
      }
    }
  }
  rmSync(PID_DIR, { recursive: true, force: true });
}
