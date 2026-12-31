<!-- Ported from KiCad: pcbnew/dialogs/panel_assign_component_classes.cpp (PANEL_ASSIGN_COMPONENT_CLASSES, PANEL_COMPONENT_CLASS_ASSIGNMENT, the condition panels), panel_assign_component_classes_base.cpp (the layout and labels) @ 97647cd -->
<!-- Deliberate differences: the matching footprints aren't highlighted, as rules aren't evaluated yet, and the footprint condition has no library chooser. Add condition is a list, not a menu, and Import references a button. A side is picked from KiCad's three. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { untrack } from 'svelte';

  import type { PageFields } from './setup';
  import './setup.css';

  let {
    fields,
    onchange,
    choices,
    selected,
  }: {
    fields: PageFields;
    onchange: (fields: PageFields) => void;
    /** The footprints' field names and sheet names. */
    choices: () => { fields: string[]; sheets: string[] };
    /** The references of the selected footprints. */
    selected: () => string[];
  } = $props();

  // Read once, as the page is made: the board is walked for them.
  const offered = untrack(() => choices());
  const references = untrack(() => selected());

  interface Condition {
    type: string;
    primary: string;
    secondary?: string;
  }
  interface Assignment {
    component_class: string;
    conditions_operator: string;
    conditions: Condition[];
  }

  const assignments = $derived(fields.custom_assignments as Assignment[]);

  const KINDS: Record<string, { add: string; label: string }> = {
    REFERENCE: { add: 'Add Reference Condition', label: 'Reference:' },
    FOOTPRINT: { add: 'Add Footprint Condition', label: 'Footprint:' },
    SIDE: { add: 'Add Side Condition', label: 'Side:' },
    ROTATION: { add: 'Add Rotation Condition', label: 'Rotation:' },
    FOOTPRINT_FIELD: { add: 'Add Footprint Field Value Condition', label: 'Footprint field:' },
    SHEET_NAME: { add: 'Add Sheet Condition', label: 'Sheet name:' },
    CUSTOM: { add: 'Add Custom Expression Condition', label: 'Custom:' },
  };
  const SIDES = ['Any', 'Front', 'Back'];
  const ROTATIONS = ['Any', '0', '90', '180', '-90'];

  const give = (custom_assignments: Assignment[]) => onchange({ ...fields, custom_assignments });
  const set = (index: number, cells: Partial<Assignment>) =>
    give(assignments.map((a, i) => (i === index ? { ...a, ...cells } : a)));
  const setCondition = (index: number, at: number, cells: Partial<Condition>) =>
    set(index, {
      conditions: assignments[index].conditions.map((c, i) => (i === at ? { ...c, ...cells } : c)),
    });

  function addCondition(index: number, list: HTMLSelectElement) {
    const type = list.value;
    list.value = '';
    const condition: Condition = {
      type,
      primary: type === 'SIDE' || type === 'ROTATION' ? 'Any' : '',
    };
    if (type === 'FOOTPRINT_FIELD') condition.secondary = '';
    set(index, { conditions: [...assignments[index].conditions, condition] });
  }
</script>

<div class="panel">
  <label>
    <input
      type="checkbox"
      checked={fields.assign_component_class_per_sheet}
      onchange={(e) =>
        onchange({ ...fields, assign_component_class_per_sheet: e.currentTarget.checked })}
    />
    Assign component class per sheet
  </label>
  <h3>Custom Assignments:</h3>
  <datalist id="setup-rotations">
    {#each ROTATIONS as value (value)}<option {value}></option>{/each}
  </datalist>
  <datalist id="setup-fields">
    {#each offered.fields as value (value)}<option {value}></option>{/each}
  </datalist>
  <datalist id="setup-sheets">
    {#each offered.sheets as value (value)}<option {value}></option>{/each}
  </datalist>
  {#each assignments as assignment, i (i)}
    <fieldset class="assignment" aria-label="Assignment {i + 1}">
      <div class="bar">
        <label>
          Component class:
          <input
            value={assignment.component_class}
            oninput={(e) => set(i, { component_class: e.currentTarget.value })}
          />
        </label>
        {#each [['ALL', 'Match all'], ['ANY', 'Match any']] as [value, label] (value)}
          <label>
            <input
              type="radio"
              name="setup-operator-{i}"
              checked={assignment.conditions_operator === value}
              onchange={() => set(i, { conditions_operator: value })}
            />
            {label}
          </label>
        {/each}
        <button type="button" onclick={() => give(assignments.filter((_, at) => at !== i))}>
          Delete assignment
        </button>
      </div>
      {#each assignment.conditions as condition, at (at)}
        {@const label = KINDS[condition.type]?.label ?? condition.type}
        <div class="bar">
          <label>
            {label}
            {#if condition.type === 'SIDE'}
              <select
                value={condition.primary}
                onchange={(e) => setCondition(i, at, { primary: e.currentTarget.value })}
              >
                {#each SIDES as side (side)}<option value={side}>{side}</option>{/each}
              </select>
            {:else}
              <input
                list={condition.type === 'ROTATION'
                  ? 'setup-rotations'
                  : condition.type === 'FOOTPRINT_FIELD'
                    ? 'setup-fields'
                    : condition.type === 'SHEET_NAME'
                      ? 'setup-sheets'
                      : undefined}
                value={condition.primary}
                oninput={(e) => setCondition(i, at, { primary: e.currentTarget.value })}
              />
            {/if}
          </label>
          {#if condition.type === 'ROTATION'}<span>deg</span>{/if}
          {#if condition.type === 'FOOTPRINT_FIELD'}
            <label>
              Field value:
              <input
                value={condition.secondary ?? ''}
                oninput={(e) => setCondition(i, at, { secondary: e.currentTarget.value })}
              />
            </label>
          {/if}
          {#if condition.type === 'REFERENCE'}
            <button
              type="button"
              title="Import references from selection"
              disabled={references.length === 0}
              onclick={() => setCondition(i, at, { primary: references.join(',') })}
            >
              Import references
            </button>
          {/if}
          <button
            type="button"
            aria-label="Delete condition {at + 1}"
            onclick={() => set(i, { conditions: assignment.conditions.filter((_, c) => c !== at) })}
          >
            Delete row
          </button>
        </div>
      {/each}
      <select aria-label="Add condition" onchange={(e) => addCondition(i, e.currentTarget)}>
        <option value="">Add condition...</option>
        {#each Object.entries(KINDS) as [type, kind] (type)}
          <option value={type}>{kind.add}</option>
        {/each}
      </select>
    </fieldset>
  {/each}
  <button
    type="button"
    onclick={() =>
      give([...assignments, { component_class: '', conditions_operator: 'ALL', conditions: [] }])}
  >
    Add Custom Assignment
  </button>
</div>

<style>
  .assignment {
    margin-bottom: var(--sp-4);
    padding: var(--sp-3);
    border: 1px solid var(--line);
    border-radius: var(--radius-md);
  }
</style>
