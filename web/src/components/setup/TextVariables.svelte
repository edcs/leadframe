<!-- Ported from KiCad: common/dialogs/panel_text_variables.cpp (PANEL_TEXT_VARIABLES), common/dialogs/panel_text_variables_base.cpp (the layout and labels) @ 97647cd -->
<!-- Deliberate differences: an empty name is refused at OK, not as the cell is left. There is no reload offered when the variables change elsewhere: OK is then refused. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import Grid, { type Column } from './Grid.svelte';
  import type { PageFields } from './setup';

  let {
    fields,
    onchange,
    onproblem,
  }: {
    fields: PageFields;
    onchange: (fields: PageFields) => void;
    onproblem: (box: string, message: string | null) => void;
  } = $props();

  const COLUMNS: Column[] = [
    {
      key: 'name',
      label: 'Variable Name',
      kind: 'text',
      filter: (text) => text.replace(/[{}[\]()%~<>"='`;:.,&?/\\|$]/g, ''),
    },
    { key: 'value', label: 'Text Substitution', kind: 'text' },
  ];
</script>

<div class="panel">
  <Grid
    name="Text variables"
    columns={COLUMNS}
    rows={fields.variables}
    onchange={(variables) => onchange({ ...fields, variables })}
    {onproblem}
    add={{ label: 'Add text variable', row: () => ({ name: '', value: '' }) }}
    remove={{ label: 'Delete text variable' }}
    enterAdds
  />
</div>
