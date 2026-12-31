<!-- Ported from KiCad: pcbnew/dialogs/panel_setup_defaults.cpp (PANEL_SETUP_DEFAULTS), pcbnew/dialogs/panel_setup_text_and_graphics.cpp (PANEL_SETUP_TEXT_AND_GRAPHICS), pcbnew/dialogs/panel_setup_dimensions.cpp (PANEL_SETUP_DIMENSIONS), and their _base.cpp files (the layout and labels) @ 97647cd -->
<!-- Deliberate differences: a text thickness out of range is refused at OK with what it would be truncated to, and the box keeps what was typed, where KiCad truncates it. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import type { Row } from './grid';
  import Grid, { type Column } from './Grid.svelte';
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

  const ROWS = [
    ['silk_layers', 'Silk Layers'],
    ['copper_layers', 'Copper Layers'],
    ['edge_cuts', 'Edge Cuts'],
    ['courtyards', 'Courtyards'],
    ['fab_layers', 'Fab Layers'],
    ['other_layers', 'Other Layers'],
  ];
  const LINES_ONLY = ['edge_cuts', 'courtyards'];
  const rows = $derived(ROWS.map(([key]) => fields[key] as Row));

  const textOnly = (_: Row, i: number) => LINES_ONLY.includes(ROWS[i][0]);
  const COLUMNS: Column[] = [
    { key: 'line_thickness', label: 'Line Thickness', kind: 'length' },
    { key: 'text_width', label: 'Text Width', kind: 'length', disabled: textOnly },
    { key: 'text_height', label: 'Text Height', kind: 'length', disabled: textOnly },
    { key: 'text_thickness', label: 'Text Thickness', kind: 'length', disabled: textOnly },
    { key: 'italic', label: 'Italic', kind: 'check', disabled: textOnly },
    { key: 'keep_upright', label: 'Keep Upright', kind: 'check', disabled: textOnly },
  ];

  const CHOICES = [
    ['units', 'Units:', ['Inches', 'Mils', 'Millimeters', 'Automatic']],
    ['text_position', 'Text position:', ['Outside', 'Inline']],
    ['units_format', 'Units format:', ['1234', '1234 mm', '1234 (mm)']],
    ['precision', 'Precision:', ['0', '0.0', '0.00', '0.000', '0.0000', '0.00000']],
  ] as const;
  const TIPS: Record<string, string> = {
    text_position: 'Where to position the dimension text relative to the dimension line',
    units_format: 'How the unit is shown after the dimension value: not at all, plain, or in brackets',
    precision: 'How many digits of precision to show',
    keep_text_aligned: 'When checked, dimension text will be kept aligned with dimension lines',
    arrow_length: 'Length of the arrowheads drawn at each end of the dimension line',
    extension_line_offset: 'Gap between the point being measured and the start of its extension line',
  };

  const set = (name: string, value: unknown) => onchange({ ...fields, [name]: value });
</script>

<div class="panel">
  <h3>Default Properties for New Graphics and Text</h3>
  <Grid
    name="Graphics and text"
    columns={COLUMNS}
    {rows}
    rowLabels={ROWS.map(([, label]) => label)}
    onchange={(next) =>
      onchange({ ...fields, ...Object.fromEntries(ROWS.map(([key], i) => [key, next[i]])) })}
    {onproblem}
  />
  <h3>Default Properties for New Dimension Objects</h3>
  <div class="form">
    {#each CHOICES as [name, label, choices] (name)}
      <label for="setup-{name}" title={TIPS[name]}>{label}</label>
      <select
        id="setup-{name}"
        title={TIPS[name]}
        value={fields[name]}
        onchange={(e) => set(name, e.currentTarget.value)}
      >
        <!-- A project can hold a precision the list leaves out. -->
        {#each (choices as readonly string[]).includes(fields[name]) ? choices : [...choices, fields[name]] as choice (choice)}
          <option value={choice}>{choice}</option>
        {/each}
      </select>
      <span></span>
    {/each}
    {#each [['suppress_trailing_zeroes', 'Suppress trailing zeroes'], ['keep_text_aligned', 'Keep text aligned']] as [name, label] (name)}
      <label class="wide" title={TIPS[name]}>
        <input type="checkbox" checked={fields[name]} onchange={(e) => set(name, e.currentTarget.checked)} />
        {label}
      </label>
    {/each}
    {#each [['arrow_length', 'Arrow length:'], ['extension_line_offset', 'Extension line offset:']] as [name, label] (name)}
      <label for="setup-{name}" title={TIPS[name]}>{label}</label>
      <Value
        id="setup-{name}"
        title={TIPS[name]}
        value={fields[name]}
        onvalue={(v) => set(name, v)}
        onproblem={(m) => onproblem(name, m)}
      />
      <span>mm</span>
    {/each}
  </div>
</div>
