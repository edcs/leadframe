// SPDX-License-Identifier: GPL-3.0-or-later
// The editable Properties panel and its fields, on the pic_programmer demo board.
import type { Page } from '@playwright/test';

import { BOARD, expect, openApp, revText, test, type Agent } from './support';

const properties = (page: Page) => page.getByRole('region', { name: 'Properties' });
const field = (page: Page, name: string) =>
  properties(page).locator(`dd[data-property="${name}"]`).locator('input, select');
const notice = (page: Page) => page.locator('.notice');

/** The `set_properties` commands the page has sent, in order. */
function sentBy(page: Page): Record<string, any>[] {
  const sent: Record<string, any>[] = [];
  page.on('websocket', (ws) =>
    ws.on('framesent', ({ payload }) => {
      const message = JSON.parse(String(payload));
      const command = message.command === 'set_properties' ? message : message.envelope;
      if (command?.command === 'set_properties') sent.push(command);
    }),
  );
  return sent;
}

/** Two tracks, selected. */
async function tracks(page: Page, count = 2): Promise<{ id: string; net: string; width: number }[]> {
  return page.evaluate((count) => {
    const { viewer, store } = (window as any).__leadframe;
    const found = viewer
      .find(JSON.stringify({ kinds: ['track'], limit: 100 }), '')
      .items.map((item: any) => viewer.describe(item.id, ''))
      .filter((d: any) => d.net)
      .slice(0, count);
    store.select(found.map((d: any) => d.id));
    return found.map((d: any) => ({ id: d.id, net: d.net, width: d.geometry.width_mm }));
  }, count);
}

/** Pads of one footprint, selected. A track takes its net from the pads it joins, so a net is
 * set on pads. */
async function pads(page: Page, count: number): Promise<{ id: string; net: string }[]> {
  return page.evaluate((count) => {
    const { viewer, store } = (window as any).__leadframe;
    const found = viewer
      .find(JSON.stringify({ kinds: ['pad'], limit: 100 }), '')
      .items.map((item: any) => viewer.describe(item.id, ''))
      .filter((d: any) => d.net)
      .slice(0, count);
    store.select(found.map((d: any) => d.id));
    return found.map((d: any) => ({ id: d.id, net: d.net }));
  }, count);
}

async function property(agent: Agent, id: string, name: string): Promise<string | undefined> {
  const item = await agent.call('get_item', { board: BOARD, id });
  return item.properties.find((p: any) => p.name === name)?.value;
}

const rev = (page: Page, n: number) => expect(revText(page)).toHaveText(`rev ${n}`, { timeout: 2000 });

test('typing_a_width_sends_one_set_properties_for_the_whole_selection', async ({ page, served, agent }) => {
  const sent = sentBy(page);
  await openApp(page, served);
  const [a, b] = await tracks(page);
  await expect(properties(page)).toContainText('2 items selected');
  const width = field(page, 'Width');
  await width.fill('0.9');
  // Keys typed in a field are the field's, so R turns nothing.
  await width.press('r');
  await width.press('Backspace');
  await width.press('Enter');
  await rev(page, 1);
  expect(await property(agent, a.id, 'Width')).toBe('0.9');
  expect(await property(agent, b.id, 'Width')).toBe('0.9');
  await expect(width).toHaveValue('0.9 mm');
  // Leaving the field after Enter sends nothing more.
  await width.press('Tab');
  await rev(page, 1);
  expect(sent).toHaveLength(1);
  expect(sent[0]).toMatchObject({ ids: [a.id, b.id], properties: { Width: 0.9 }, expected_revision: 0 });
});

test('a_refused_value_shows_the_servers_message_and_keeps_the_field', async ({ page, served }) => {
  const sent = sentBy(page);
  await openApp(page, served);
  const [a] = await tracks(page, 1);
  const width = field(page, 'Width');
  await width.fill('-1');
  await width.press('Enter');
  await expect(notice(page)).toContainText('Width takes a length of zero or more');
  await expect(width).toHaveValue('-1');
  await width.blur();
  await expect(width).toHaveValue('-1');
  await rev(page, 0);
  expect(sent).toHaveLength(1);
  // Esc puts the board's value back.
  await width.focus();
  await width.press('Escape');
  await expect(width).toHaveValue(`${a.width} mm`);

  // A cleared field sends no zero.
  await width.fill('');
  await width.press('Enter');
  await expect.poll(() => sent.length).toBe(2);
  expect(sent[1].properties).toEqual({ Width: null });
  await rev(page, 0);

  // A value the field itself refuses isn't sent.
  await width.fill('wide');
  await width.press('Enter');
  await expect(notice(page)).toContainText('Width: “wide” is not a value.');
  await expect(width).toHaveValue('wide');
  expect(sent).toHaveLength(2);
});

test('a_field_commits_once_reverts_on_esc_and_brings_back_its_expression', async ({ page, served }) => {
  const sent = sentBy(page);
  await openApp(page, served);
  const [a] = await tracks(page, 1);
  const width = field(page, 'Width');
  // Untouched, or typed back to what it was, sends nothing.
  await width.focus();
  await width.press('Enter');
  await width.blur();
  await width.fill('7');
  await width.press('Escape');
  await expect(width).toHaveValue(`${a.width} mm`);
  await width.blur();
  await rev(page, 0);
  expect(sent).toHaveLength(0);

  await width.fill('2*0.3');
  await width.press('Enter');
  await rev(page, 1);
  await expect(width).toHaveValue('0.6 mm');
  await width.blur();
  expect(sent).toHaveLength(1);
  // Reached by Tab, the expression comes back selected, so typing replaces it.
  await field(page, 'Width').focus();
  await page.keyboard.press('Shift+Tab');
  await page.keyboard.press('Tab');
  await expect(width).toBeFocused();
  await expect(width).toHaveValue('2*0.3');
  await page.keyboard.type('0.8');
  await expect(width).toHaveValue('0.8');
  await page.keyboard.press('Enter');
  await rev(page, 2);
  expect(sent).toHaveLength(2);
});

test('an_agents_edit_while_typing_keeps_the_typed_text_until_enter', async ({ page, served, agent }) => {
  await openApp(page, served);
  const [a] = await tracks(page, 1);
  const width = field(page, 'Width');
  await width.fill('0.5');
  await agent.call('set_properties', { board: BOARD, ids: [a.id], properties: { Width: 0.7 } });
  await rev(page, 1);
  await expect(width).toHaveValue('0.5');
  await width.press('Enter');
  await expect(notice(page)).toContainText('The board changed while you were editing.');
  await expect(width).toHaveValue('0.5');
  expect(await property(agent, a.id, 'Width')).toBe('0.7');
  await width.press('Escape');
  await expect(width).toHaveValue('0.7 mm');
});

test('an_item_an_agent_deletes_while_typing_is_never_changed_silently', async ({ page, served, agent }) => {
  await openApp(page, served);
  const [a, b] = await tracks(page, 2);
  const width = field(page, 'Width');
  await width.fill('0.5');
  await agent.call('delete_items', { board: BOARD, ids: [b.id] });
  await rev(page, 1);
  // The selection drops it, and the typed text stays for the item left.
  await expect(properties(page)).not.toContainText('2 items selected');
  await expect(width).toHaveValue('0.5');
  await width.press('Enter');
  await expect(notice(page)).toContainText('The board changed while you were editing.');
  await rev(page, 1);
  // With every item gone there is nothing to type into, and nothing is changed.
  await width.press('Escape');
  await width.fill('0.6');
  await agent.call('delete_items', { board: BOARD, ids: [a.id] });
  await rev(page, 2);
  await expect(width).toHaveCount(0);
  await rev(page, 2);
});

test('picking_a_net_from_the_list_sets_it', async ({ page, served, agent }) => {
  const sent = sentBy(page);
  await openApp(page, served);
  const [a, b] = await pads(page, 2);
  const net = field(page, 'Net');
  const other = await page.evaluate(
    (taken) => (window as any).__leadframe.viewer.nets(null).nets.map((n: any) => n.name).find((n: string) => n && !taken.includes(n)),
    [a.net, b.net],
  );
  await net.click();
  await net.fill(other);
  await properties(page).getByRole('option', { name: other, exact: true }).click();
  await rev(page, 1);
  expect(await property(agent, a.id, 'Net')).toBe(other);
  expect(await property(agent, b.id, 'Net')).toBe(other);
  await expect(net).toHaveValue(other);
  expect(sent).toHaveLength(1);
});

test('a_net_the_board_lacks_asks_before_creating_it', async ({ page, served, agent }) => {
  const sent = sentBy(page);
  await openApp(page, served);
  const [a] = await pads(page, 1);
  const net = field(page, 'Net');
  const dialog = page.getByRole('dialog', { name: 'Add Net' });
  await net.fill('NEW_NET');
  await net.press('Enter');
  await expect(dialog).toContainText('NEW_NET');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(net).toHaveValue(a.net);
  await rev(page, 0);
  expect(sent).toHaveLength(0);

  await net.fill('NEW_NET');
  await net.press('Enter');
  await dialog.getByRole('button', { name: 'OK' }).click();
  await rev(page, 1);
  expect(sent).toEqual([expect.objectContaining({ properties: { Net: 'NEW_NET' }, create_nets: true })]);
  expect(await property(agent, a.id, 'Net')).toBe('NEW_NET');
  await expect(net).toHaveValue('NEW_NET');
});

test('a_locked_item_refuses_a_change_until_the_panel_unlocks_it', async ({ page, served, agent }) => {
  await openApp(page, served);
  const [a] = await tracks(page, 1);
  const locked = properties(page).getByRole('checkbox', { name: 'Locked' });
  await locked.click();
  await rev(page, 1);
  await expect(locked).toBeChecked();
  const width = field(page, 'Width');
  await width.fill('0.9');
  await width.press('Enter');
  await expect(notice(page)).toContainText('locked');
  await expect(notice(page)).not.toContainText(a.id);
  await rev(page, 1);
  await locked.click();
  await rev(page, 2);
  expect(await property(agent, a.id, 'Locked')).toBe('false');

  // A list sets what is chosen in it.
  await field(page, 'Layer').selectOption('B.Cu');
  await rev(page, 3);
  expect(await property(agent, a.id, 'Layer')).toBe('B.Cu');
});

test('an_agents_edit_while_a_new_net_is_being_confirmed_refuses_it', async ({ page, served, agent }) => {
  const sent = sentBy(page);
  await openApp(page, served);
  const [a, b] = await pads(page, 2);
  const net = field(page, 'Net');
  await net.fill('NEW_NET');
  await net.press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Add Net' });
  await expect(dialog).toBeVisible();
  await agent.call('set_properties', { board: BOARD, ids: [a.id], properties: { Net: b.net === a.net ? '' : b.net } });
  await rev(page, 1);
  await dialog.getByRole('button', { name: 'OK' }).click();
  await expect(notice(page)).toContainText('The board changed while you were editing.');
  expect(sent).toEqual([expect.objectContaining({ expected_revision: 0 })]);
  expect(await property(agent, b.id, 'Net')).toBe(b.net);
  await expect(net).toHaveValue('NEW_NET');
  await rev(page, 1);
});

test('typing_the_same_value_again_sends_it_after_a_conflict_or_another_clients_change', async ({ page, served, agent }) => {
  await openApp(page, served);
  const [a] = await tracks(page, 1);
  const width = field(page, 'Width');
  const agentSets = (w: number) =>
    agent.call('set_properties', { board: BOARD, ids: [a.id], properties: { Width: w } });
  await width.fill('0.5');
  await agentSets(0.7);
  await rev(page, 1);
  await width.press('Enter');
  await expect(notice(page)).toContainText('The board changed while you were editing.');
  await width.fill('0.5');
  await width.press('Enter');
  await rev(page, 2);
  expect(await property(agent, a.id, 'Width')).toBe('0.5');

  // With the field still focused after a value that landed.
  await agentSets(0.8);
  await rev(page, 3);
  await expect(width).toHaveValue('0.8 mm');
  await width.fill('0.5');
  await width.press('Enter');
  await rev(page, 4);
  expect(await property(agent, a.id, 'Width')).toBe('0.5');
});

test('typing_over_a_refused_value_takes_the_current_selection', async ({ page, served, agent }) => {
  await openApp(page, served);
  const [a, b] = await tracks(page, 2);
  const select = (ids: string[]) =>
    page.evaluate((ids) => (window as any).__leadframe.store.select(ids), ids);
  await select([a.id]);
  const width = field(page, 'Width');
  await width.fill('-1');
  await width.press('Enter');
  await expect(notice(page)).toContainText('a length of zero or more');
  await width.blur();
  await select([a.id, b.id]);
  await width.fill('0.9');
  await width.press('Enter');
  await rev(page, 1);
  expect(await property(agent, b.id, 'Width')).toBe('0.9');

  // After an item is deleted under a typed value, typing again names only what is left.
  await width.fill('0.5');
  await agent.call('delete_items', { board: BOARD, ids: [b.id] });
  await rev(page, 2);
  await width.press('Enter');
  await expect(notice(page)).toContainText('The board changed while you were editing.');
  await width.fill('0.6');
  await width.press('Enter');
  await rev(page, 3);
  expect(await property(agent, a.id, 'Width')).toBe('0.6');
});

test('a_pads_position_moves_its_footprint_as_kicads_panel_does', async ({ page, served, agent }) => {
  const sent = sentBy(page);
  await openApp(page, served);
  // Two pads of one footprint, which differ in X.
  const [a, b] = await page.evaluate(() => {
    const { viewer, store } = (window as any).__leadframe;
    const all = viewer
      .find(JSON.stringify({ kinds: ['pad'], limit: 500 }), '')
      .items.map((item: any) => viewer.describe(item.id, ''));
    const x = (d: any) => Number(d.properties.find((p: any) => p.name === 'Position X').value);
    const first = all[0];
    const second = all.find((d: any) => d.owner === first.owner && x(d) !== x(first));
    store.select([first.id, second.id]);
    return [first, second].map((d: any) => ({ id: d.id as string, owner: d.owner as string, x: x(d) }));
  });
  const footprintX = async () => Number(await property(agent, a.owner, 'Position X'));
  const before = await footprintX();
  const target = a.x + 5;
  const position = field(page, 'Position X');
  await position.fill(String(target));
  await position.press('Enter');
  await rev(page, 1);
  // Each pad in turn takes the footprint to it, so the second ends at the value.
  expect(await footprintX()).toBeCloseTo(before + target - b.x, 4);
  expect(Number(await property(agent, b.id, 'Position X'))).toBeCloseTo(target, 4);
  expect(Number(await property(agent, a.id, 'Position X'))).toBeCloseTo(target - b.x + a.x, 4);
  expect(sent).toHaveLength(0);
});
