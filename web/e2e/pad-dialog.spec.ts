// SPDX-License-Identifier: GPL-3.0-or-later
// The pad properties dialog, on the pic_programmer demo board.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, test } from './support';

/** A round through-hole pad of C1. */
const PAD = '9a28a224-d529-43c3-a5a2-2254f4c1c34e';

/** A page point on the pad where a click selects it alone, beside its hole. */
function onPad(page: Page, id: string): Promise<{ x: number; y: number }> {
  return page.evaluate((id) => {
    const { viewer } = (window as any).__leadframe;
    const canvas = document.querySelector('canvas')!;
    const r = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const values = new Map(
      viewer.describe(id, '').properties.map((p: any) => [p.name, Number(p.value)]),
    );
    for (let dx = -1.1; dx <= 1.1; dx += 0.1) {
      for (let dy = -1.1; dy <= 1.1; dy += 0.1) {
        const [px, py] = viewer.to_screen(
          (values.get('Position X') as number) + dx,
          (values.get('Position Y') as number) + dy,
        );
        const { items } = viewer.selection_candidates(px, py);
        if (items.length === 1 && items[0].id === id) {
          return { x: r.left + px / dpr, y: r.top + py / dpr };
        }
      }
    }
    throw new Error('no place on the pad selects it alone');
  }, id);
}

/** Opens the dialog of the pad, zoomed in so that it is wider than the click tolerance. */
async function open(page: Page, served: Parameters<typeof openApp>[1]) {
  await openApp(page, served);
  await page.evaluate((id) => {
    const { viewer, store } = (window as any).__leadframe;
    const values = new Map(
      viewer.describe(id, '').properties.map((p: any) => [p.name, Number(p.value)]),
    );
    const [x, y] = [values.get('Position X') as number, values.get('Position Y') as number];
    viewer.show_box(x - 8, y - 8, x + 8, y + 8);
    store.invalidate();
  }, PAD);
  const at = await onPad(page, PAD);
  await page.mouse.click(at.x, at.y);
  await page.keyboard.press('e');
  const dialog = page.getByRole('dialog', { name: 'Pad Properties' });
  await expect(dialog).toBeVisible();
  return dialog;
}

test('e_on_a_pad_opens_the_dialog_and_ok_makes_it_a_rounded_rectangle', async ({ page, agent, served }) => {
  const dialog = await open(page, served);

  const preview = dialog.getByRole('img', { name: 'Pad preview' });
  const corners = () => preview.locator('polygon').first().getAttribute('points');
  const round = await corners();
  await dialog.getByLabel('Pad shape:').selectOption({ label: 'Rounded rectangle' });
  await expect(dialog.getByLabel('Corner size:')).toBeVisible();
  await expect.poll(corners).not.toBe(round);

  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });
  const item = await agent.call('get_item', { board: BOARD, id: PAD });
  expect(item.padstack.copper_layers[0].shape).toBe('roundrect');
});

test('the_server_takes_every_value_the_dialog_sends', async ({ page, agent, served }) => {
  const dialog = await open(page, served);
  const fill = async (label: string, value: string) => {
    const field = dialog.getByLabel(label, { exact: true });
    await field.fill(value);
    await field.blur();
  };
  await fill('Pad number:', '9');
  await dialog.getByLabel('Net name:').selectOption('VCC');
  await fill('Position X:', '85.6');
  await fill('Position Y:', '79');
  await fill('Orientation:', '90');
  await dialog.getByLabel('Pad shape:').selectOption({ label: 'Trapezoidal' });
  await fill('Pad size Y:', '2.8');
  await fill('Trapezoid delta:', '0.3');
  await dialog.getByLabel('Trapezoid axis:').selectOption({ label: 'Horizontal' });
  await dialog.getByLabel('Offset shape from hole').check();
  await fill('Offset X:', '0.2');
  await dialog.getByLabel('Hole shape:').selectOption('Oblong');
  await fill('Hole size X:', '1');
  await fill('Hole size Y:', '1.4');
  await fill('Pad to die length:', '0.5');
  await dialog.getByLabel('Fabrication property:').selectOption({ label: 'Heatsink pad' });
  await dialog.getByLabel('Simulation electrical type:').selectOption('Sink');
  await dialog.getByLabel('Connected layers only', { exact: true }).check();
  await dialog.getByRole('tab', { name: 'Clearance Overrides' }).click();
  await fill('Pad clearance:', '0.3');
  await fill('Solder mask expansion:', '0.05');
  await fill('Solder paste clearance:', '-0.1mm - 5%');
  await dialog.getByLabel('Zone connection:').selectOption('Solid');
  await fill('Spoke width:', '0.6');
  await fill('Spoke angle:', '45');
  await fill('Thermal gap:', '0.4');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(revText(page)).toHaveText('rev 1', { timeout: 2000 });
  const item = await agent.call('get_item', { board: BOARD, id: PAD });
  expect(item.pad).toMatchObject({ number: '9', position_mm: { x: 85.6, y: 79 } });
  expect(item.padstack.copper_layers[0]).toMatchObject({
    shape: 'trapezoid',
    size_mm: { x: 2.4, y: 2.8 },
    offset_mm: { x: 0.2, y: 0 },
    trapezoid_delta_mm: { x: 0.3, y: 0 },
  });
});
