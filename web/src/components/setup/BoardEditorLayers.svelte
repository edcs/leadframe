<!-- Ported from KiCad: pcbnew/dialogs/panel_setup_layers.cpp (PANEL_SETUP_LAYERS::initialize_front_tech_layers, initialize_layers_controls, initialize_back_tech_layers, append_user_layer, mandatoryLayerCbSetup, addUserDefinedLayer), pcbnew/dialogs/panel_setup_layers_base.cpp (the layout) @ 97647cd -->
<!-- Deliberate differences: Add User Defined Layer is a list, not a second dialog. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { PageFields } from './setup';
  import './setup.css';

  let { fields, onchange }: { fields: PageFields; onchange: (fields: PageFields) => void } = $props();

  interface Row {
    layer: string;
    name?: string;
    type?: string;
    enabled?: boolean;
  }

  const rows = $derived(fields.layers as Row[]);

  const COPPER_TYPES = ['signal', 'power plane', 'mixed', 'jumper'];
  const USER_TYPES = ['Auxiliary', 'Off-board, front', 'Off-board, back'];
  const REQUIRED = ['F.CrtYd', 'B.CrtYd', 'Edge.Cuts', 'Margin'];
  const KINDS: Record<string, string> = {
    'F.CrtYd': 'Off-board, testing',
    'F.Fab': 'Off-board, manufacturing',
    'F.Adhes': 'On-board, non-copper',
    'F.Paste': 'On-board, non-copper',
    'F.SilkS': 'On-board, non-copper',
    'F.Mask': 'On-board, non-copper',
    'B.Mask': 'On-board, non-copper',
    'B.SilkS': 'On-board, non-copper',
    'B.Paste': 'On-board, non-copper',
    'B.Adhes': 'On-board, non-copper',
    'B.Fab': 'Off-board, manufacturing',
    'B.CrtYd': 'Off-board, testing',
    'Edge.Cuts': 'Board contour',
    Margin: 'Board contour setback',
    'Eco1.User': 'Auxiliary',
    'Eco2.User': 'Auxiliary',
    'Cmts.User': 'Auxiliary',
    'Dwgs.User': 'Auxiliary',
  };

  /** Each technical layer's own tooltip; the ones KiCad gives none have none. */
  const TIPS: Record<string, string> = {
    'F.Fab': 'If you want a fabrication layer for the front side of the board',
    'F.Adhes': 'If you want an adhesive template for the front side of the board',
    'F.Paste': 'If you want a solder paste layer for front side of the board',
    'F.SilkS': 'If you want a silk screen layer for the front side of the board',
    'F.Mask': 'If you want a solder mask layer for the front of the board',
    'B.Mask': 'If you want a solder mask layer for the back side of the board',
    'B.SilkS': 'If you want a silk screen layer for the back side of the board',
    'B.Paste': 'If you want a solder paste layer for the back side of the board',
    'B.Adhes': 'If you want an adhesive layer for the back side of the board',
    'B.Fab': 'If you want a fabrication layer for the back side of the board',
    'Cmts.User': 'If you want a separate layer for comments or notes',
    'Dwgs.User': 'If you want a layer for documentation drawings',
  };
  const COPPER_TIP =
    "Copper layer type for Freerouter and other external routers.\nPower plane layers are removed from Freerouter's layer menus.";
  const USER_TIP = 'Auxiliary layers do not flip with board side, while back and front layers do.';

  const isCopper = (layer: string) => layer.endsWith('.Cu');
  const userNumber = (layer: string) => Number(/^User\.(\d+)$/.exec(layer)?.[1] ?? 0);
  const free = $derived(
    Array.from({ length: 45 }, (_, i) => `User.${i + 1}`).filter(
      (layer) => !rows.some((r) => r.layer === layer),
    ),
  );
  /** The layers this opening added. */
  let added = $state<string[]>([]);

  function set(layer: string, cells: Partial<Row>) {
    onchange({ ...fields, layers: rows.map((r) => (r.layer === layer ? { ...r, ...cells } : r)) });
  }

  function enable(layer: string, enabled: boolean) {
    // A layer added here and taken off again was never on the board.
    if (!enabled && added.includes(layer)) {
      added = added.filter((l) => l !== layer);
      onchange({ ...fields, layers: rows.filter((r) => r.layer !== layer) });
    } else set(layer, { enabled });
  }

  function add(list: HTMLSelectElement) {
    const layer = list.value;
    list.value = '';
    added = [...added, layer];
    const row = { layer, name: layer, type: 'Auxiliary', enabled: true };
    const after = rows.findIndex((r) => userNumber(r.layer) > userNumber(layer));
    const at = after < 0 ? rows.length : after;
    onchange({ ...fields, layers: [...rows.slice(0, at), row, ...rows.slice(at)] });
  }
</script>

<div class="panel">
  <div class="bar">
    <select aria-label="Add User Defined Layer" onchange={(e) => add(e.currentTarget)}>
      <option value="">Add User Defined Layer...</option>
      {#each free as layer (layer)}<option value={layer}>{layer}</option>{/each}
    </select>
  </div>
  <table aria-label="Layers">
    <tbody>
      {#each rows as row (row.layer)}
        {@const locked = isCopper(row.layer) || REQUIRED.includes(row.layer)}
        <tr data-layer={row.layer}>
          <td>
            <input
              type="checkbox"
              aria-label="Use {row.layer}"
              title={isCopper(row.layer)
                ? 'Use the Physical Stackup page to change the number of copper layers.'
                : REQUIRED.includes(row.layer)
                  ? 'This layer is required and cannot be disabled'
                  : TIPS[row.layer]}
              disabled={locked}
              checked={locked || row.enabled}
              onchange={(e) => enable(row.layer, e.currentTarget.checked)}
            />
          </td>
          <td>
            <input
              aria-label="{row.layer} name"
              title="Layer Name"
              value={row.name}
              oninput={(e) => set(row.layer, { name: e.currentTarget.value })}
            />
          </td>
          <td>
            {#if row.type !== undefined}
              <select
                aria-label="{row.layer} type"
                title={isCopper(row.layer) ? COPPER_TIP : USER_TIP}
                value={row.type}
                onchange={(e) => set(row.layer, { type: e.currentTarget.value })}
              >
                {#each isCopper(row.layer) ? COPPER_TYPES : USER_TYPES as type (type)}
                  <option value={type}>{type}</option>
                {/each}
              </select>
            {:else}
              {KINDS[row.layer] ?? ''}
            {/if}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>
