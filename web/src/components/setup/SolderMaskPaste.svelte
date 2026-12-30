<!-- Ported from KiCad: pcbnew/dialogs/panel_setup_mask_and_paste.cpp (PANEL_SETUP_MASK_AND_PASTE), pcbnew/dialogs/panel_setup_mask_and_paste_base.cpp (the layout and labels) @ 97647cd -->
<!-- Deliberate differences: the paste clearance and its percentage are two boxes, where KiCad takes both in one, and the clearance box's tooltip leaves out what KiCad's says of typing a percentage. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { PageFields } from './setup';
  import Value from './Value.svelte';
  import './setup.css';

  let {
    fields,
    onchange,
    onproblem,
  }: {
    fields: PageFields;
    onchange: (fields: PageFields) => void;
    onproblem: (box: string, message: string | null) => void;
  } = $props();

  const MASK = [
    ['solder_mask_expansion', 'Solder mask expansion:'],
    ['solder_mask_minimum_web_width', 'Solder mask minimum web width:'],
    ['solder_mask_to_copper_clearance', 'Solder mask to copper clearance:'],
  ];
  const TIPS: Record<string, string> = {
    solder_mask_expansion:
      'Global clearance between pads and the solder mask.\nThis value can be superseded by local values for a footprint or a pad.\nPositive clearance means a solder mask opening bigger than the pad (typical for solder mask clearance).',
    solder_mask_minimum_web_width:
      'Minimum distance between openings in the solder mask.\nPad openings closer than this distance will be plotted as a single opening.',
    solder_mask_to_copper_clearance:
      "Minimum distance between a solder mask opening and a copper item with a different net than the solder mask opening's parent.\nDistances smaller than this minimum will create a DRC error.",
    // KiCad's tooltip, without what it says of typing a percentage in the same box.
    solder_paste_clearance:
      'Solder paste clearance relative to pad size.\nThis value can be superseded by local values for a footprint or a pad.',
    solder_paste_relative_clearance:
      'Global clearance ratio between pads and the solder paste as a percentage of the pad size.\nA value of 10 means the clearance value is 10 percent of the pad size.\nThis value can be superseded by local values for a footprint or a pad.\nFinal clearance value is the sum of this value and the absolute clearance value.',
  };
</script>

{#snippet number(name: string, label: string, unit: string, kind: 'length' | 'number')}
  <label for="setup-{name}" title={TIPS[name]}>{label}</label>
  <Value
    id="setup-{name}"
    title={TIPS[name]}
    {kind}
    value={fields[name]}
    onvalue={(v) => onchange({ ...fields, [name]: v })}
    onproblem={(m) => onproblem(name, m)}
  />
  <span>{unit}</span>
{/snippet}

<div class="panel">
  <p class="note">
    Consult your PCB manufacturer's specifications for solder mask expansion, web width, and
    clearance settings.<br />
    If no specifications are provided, setting these values to zero is recommended.
  </p>
  <h3>Solder Mask Settings</h3>
  <div class="form">
    {#each MASK as [name, label] (name)}
      {@render number(name, label, 'mm', 'length')}
    {/each}
    <label
      class="wide"
      title="Disable DRC error checking for solder mask aperture bridging between pads in the same footprint."
    >
      <input
        type="checkbox"
        checked={fields.allow_bridged_solder_mask_apertures_between_pads_within_footprints}
        onchange={(e) =>
          onchange({
            ...fields,
            allow_bridged_solder_mask_apertures_between_pads_within_footprints:
              e.currentTarget.checked,
          })}
      />
      Allow bridged solder mask apertures between pads within footprints
    </label>
  </div>
  <h3>Solder Paste Settings</h3>
  <div class="form">
    {@render number('solder_paste_clearance', 'Solder paste clearance:', 'mm', 'length')}
    {@render number('solder_paste_relative_clearance', 'Solder paste relative clearance:', '%', 'number')}
  </div>
</div>
