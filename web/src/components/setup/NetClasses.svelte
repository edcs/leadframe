<!-- Ported from KiCad: common/dialogs/panel_setup_netclasses.cpp (PANEL_SETUP_NETCLASSES), common/dialogs/panel_setup_netclasses_base.cpp (the layout and labels) @ 97647cd -->
<!-- Deliberate differences: the nets' own colours and the classes assigned to nets by name are grids here, where KiCad edits them in the Appearance panel and the schematic; a net's classes are one box, separated by commas. A net named on two rows, or a row with no net, stops OK. The schematic columns, which KiCad's board editor hides, aren't shown. A colour is typed as CSS text, with no picker, and the tuning profile is typed, not picked. A name's check and a clearance over 500 mm are refused at OK, where KiCad vetoes the cell and clips the value. There is no "Import colors from schematic". -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { untrack } from 'svelte';

  import type { Row } from './grid';
  import Grid, { type Column } from './Grid.svelte';
  import {
    assignmentMap,
    assignmentRows,
    colourMap,
    colourRows,
    netProblem,
    renamedClass,
    withoutClass,
  } from './netclasses';
  import type { PageFields } from './setup';
  import './setup.css';

  let {
    fields,
    onchange,
    onproblem,
    matching,
    refuse,
  }: {
    fields: PageFields;
    onchange: (fields: PageFields) => void;
    onproblem: (box: string, message: string | null) => void;
    /** The board's nets a pattern matches. */
    matching: (pattern: string) => string[];
    /** Says why a row can't go. */
    refuse: (message: string) => void;
  } = $props();

  const classes = $derived(fields.classes as Row[]);
  const patterns = $derived(fields.patterns as Row[]);
  /** The Default class is last. */
  const isDefault = (_: Row, i: number) => i === classes.length - 1;

  const length = (key: string, label: string, tip: string): Column => ({
    key,
    label,
    tip,
    kind: 'length',
    nullable: (row, i) => !isDefault(row, i),
  });
  const COLUMNS: Column[] = [
    { key: 'name', label: 'Name', kind: 'text', disabled: isDefault },
    length('clearance', 'Clearance', 'Minimum copper clearance'),
    length('track_width', 'Track Width', 'Optimum track width'),
    length('via_size', 'Via Size', 'Via pad diameter'),
    length('via_hole', 'Via Hole', 'Via plated hole diameter'),
    length('microvia_size', 'Microvia Size', 'Microvia pad diameter'),
    length('microvia_hole', 'Microvia Hole', 'Microvia plated hole diameter'),
    length('dp_width', 'DP Width', 'Differential pair track width'),
    length('dp_gap', 'DP Gap', 'Differential pair gap'),
    { key: 'tuning_profile', label: 'Tuning Profile', kind: 'text' },
    { key: 'pcb_color', label: 'PCB Color', kind: 'colour', tip: 'PCB netclass color', disabled: isDefault },
  ];
  const names = $derived(classes.map((c) => c.name as string).filter(Boolean));
  const ASSIGNMENTS = $derived<Column[]>([
    { key: 'pattern', label: 'Pattern', kind: 'text' },
    {
      key: 'net_class',
      label: 'Net Class',
      kind: 'select',
      choices: names,
    },
  ]);

  const fresh = () => ({
    name: '',
    clearance: null,
    track_width: null,
    via_size: null,
    via_hole: null,
    microvia_size: null,
    microvia_hole: null,
    dp_width: null,
    dp_gap: null,
    tuning_profile: '',
    pcb_color: 'rgba(0, 0, 0, 0.000)',
  });

  /** The name each class being renamed had while it was still one to follow. */
  const followed = new Map<number, string>();

  /** A renamed class takes its patterns along, once it has a name of its own. */
  function renamed(id: number, index: number, key: string, before: string) {
    if (key !== 'name') return;
    const from = followed.get(id) ?? before;
    const to = classes[index].name as string;
    const free = (name: string) =>
      name.trim() !== '' &&
      !classes.some((c, i) => i !== index && c.name.trim().toLowerCase() === name.trim().toLowerCase());
    if (from === '') return;
    if (free(to)) {
      followed.delete(id);
      onchange({ ...fields, patterns: renamedClass(patterns, from, to) });
    } else followed.set(id, from);
  }

  const canMove = (index: number, delta: -1 | 1) =>
    index < classes.length - 1 && index + delta >= 0 && index + delta < classes.length - 1;

  let cursor = $state(0);
  const pattern = $derived((patterns[cursor]?.pattern ?? '') as string);
  const nets = $derived(matching(pattern));

  // Held as rows, so that a net being typed doesn't merge with another on the way.
  let colours = $state.raw(untrack(() => colourRows(fields.net_colors)));
  let assigned = $state.raw(untrack(() => assignmentRows(fields.assignments)));
  const COLOURS: Column[] = [
    { key: 'net', label: 'Net', kind: 'text' },
    { key: 'color', label: 'Net colour', kind: 'colour' },
  ];
  const ASSIGNED: Column[] = [
    { key: 'net', label: 'Assigned net', kind: 'text' },
    { key: 'classes', label: 'Assigned classes', kind: 'text' },
  ];

  let sorted = { key: 'pattern', ascending: false };
  function sort(key: string) {
    sorted = { key, ascending: key !== sorted.key || !sorted.ascending };
    const order = sorted.ascending ? 1 : -1;
    const rows = [...patterns].sort((a, b) =>
      a[key] === b[key] ? 0 : a[key] < b[key] ? -order : order,
    );
    onchange({ ...fields, patterns: rows });
  }
</script>

<div class="panel">
  <h3>Netclasses</h3>
  <Grid
    name="Netclasses"
    columns={COLUMNS}
    rows={classes}
    onchange={(rows) => onchange({ ...fields, classes: rows })}
    {onproblem}
    add={{ label: 'Add net class', row: fresh, at: 'start' }}
    move={{ can: canMove }}
    remove={{
      label: 'Delete net class',
      remove: (index) => {
        if (index === classes.length - 1) {
          refuse('The default net class is required.');
          return false;
        }
        onchange(withoutClass(fields, index));
        return true;
      },
    }}
    oncommit={renamed}
  />
  <p class="note">Set color to transparent to use layer default color.</p>
  <h3>Netclass Assignments</h3>
  <Grid
    name="Netclass assignments"
    columns={ASSIGNMENTS}
    rows={patterns}
    onchange={(rows) => onchange({ ...fields, patterns: rows })}
    {onproblem}
    add={{ label: 'Add assignment', row: () => ({ pattern: '', net_class: 'Default' }) }}
    remove={{ label: 'Delete assignment' }}
    oncursor={(index) => (cursor = index)}
    onheader={sort}
  />
  {#if pattern}
    <p id="setup-matching">Nets matching '{pattern}':</p>
    <ul aria-labelledby="setup-matching">
      {#each nets as net (net)}<li>{net}</li>{/each}
    </ul>
  {/if}
  <h3>Net Colours</h3>
  <Grid
    name="Net colours"
    columns={COLOURS}
    rows={colours}
    onchange={(rows) => {
      colours = rows;
      onproblem('net_colors', netProblem(rows));
      onchange({ ...fields, net_colors: colourMap(rows) });
    }}
    {onproblem}
    add={{ label: 'Add net colour', row: () => ({ net: '', color: 'rgba(0, 0, 0, 0.000)' }) }}
    remove={{ label: 'Delete net colour' }}
  />
  <h3>Net Assignments</h3>
  <Grid
    name="Net assignments"
    columns={ASSIGNED}
    rows={assigned}
    onchange={(rows) => {
      assigned = rows;
      onproblem('assignments', netProblem(rows));
      onchange({ ...fields, assignments: assignmentMap(rows) });
    }}
    {onproblem}
    add={{ label: 'Add net assignment', row: () => ({ net: '', classes: '' }) }}
    remove={{ label: 'Delete net assignment' }}
  />
</div>
