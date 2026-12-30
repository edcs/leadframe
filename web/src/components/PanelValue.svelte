<!-- Ported from KiCad: common/widgets/properties_panel.cpp (createPGProperty: one editor per type of value; a read-only property can't be edited), pcbnew/widgets/pcb_properties_panel.cpp (valueChanged: the value goes to every selected item, as one commit, a pad's position moving its footprint as lib/panel.ts has it) and common/properties/pg_editors.cpp (PG_UNIT_EDITOR) @ 97647cd -->
<!-- Deliberate differences: what is typed stays in its field while the board changes, and is sent on the revision the typing started from, so another client's edit in between refuses it; KiCad has one editor of the board. A refused value stays in the field until Esc. A cleared number is sent as unset, which clears an override as KiCad does and is refused for the rest, where KiCad sets 0. Esc puts back the board's value. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  // One row's value: its editor, and what is typed into it until the board has it.
  import { onDestroy } from 'svelte';

  import { MIXED, sameAsShown, shownValue, type PanelRow } from '../lib/panel';
  import type { BoardStore, EditStart } from '../lib/stores';
  import type { ValueKind } from '../lib/units';
  import Angle from './fields/Angle.svelte';
  import Bool from './fields/Bool.svelte';
  import Choice from './fields/Choice.svelte';
  import Color from './fields/Color.svelte';
  import Field from './fields/Field.svelte';
  import Layer from './fields/Layer.svelte';
  import LayerSet from './fields/LayerSet.svelte';
  import Length from './fields/Length.svelte';
  import Net from './fields/Net.svelte';
  import NumberField from './fields/Number.svelte';
  import Text from './fields/Text.svelte';

  let { store, row, ids }: { store: BoardStore; row: PanelRow; ids: string[] } = $props();
  const layers = store.layers;

  /** What a typed field holds apart from the board's value. */
  interface Draft {
    text: string;
    /** The board's value when the field began to differ from it. */
    base: string;
    /** The items selected then. */
    ids: string[];
    /** Something was typed: the board's changes leave the field alone. */
    typed: boolean;
    /** What the next commit is sent on, while there is something to send. */
    edit?: EditStart;
    /** Kept until the server answers. */
    pending?: boolean;
    refused?: boolean;
  }

  const shown = $derived.by(() => {
    if (row.mixed) return MIXED;
    if (row.value === undefined) return '';
    if (row.type === 'net') return row.value === '' ? '<no net>' : row.value;
    return shownValue(row.value, row.unit);
  });

  let draft = $state.raw<Draft | null>(null);
  /** The draft while it holds: a typed one for items still selected, else until the board's
   * value changes. */
  const live = $derived(
    draft && draft.ids.some((id) => ids.includes(id)) && (draft.typed || draft.base === shown)
      ? draft
      : null,
  );

  const getText = () => live?.text ?? shown;

  /** The commits waiting for the server. */
  let inFlight = 0;
  /** The question whether to add a net is open. */
  let asking = false;

  /** Whether a committed text is the board's value, which needn't be sent. While an earlier
   * value is on its way the board's is about to change, so nothing is taken as the same. */
  const unchanged = (text: string) => inFlight === 0 && sameAsShown(text, shown, row.type);

  function setText(text: string) {
    draft = live ? { ...live, text } : { text, base: shown, ids, typed: false };
  }

  function typed() {
    const from: Draft = live ?? { text: shown, base: shown, ids, typed: false };
    // Typed over a value already on its way, a refused one, or a draft that no longer holds:
    // another edit, of the items selected now.
    if (draft?.edit && !live && !draft.pending) store.endEdit(draft.edit);
    const held = from.pending ? undefined : from.edit;
    draft = {
      ...from,
      ids: held ? from.ids : ids,
      typed: true,
      refused: false,
      pending: false,
      edit: held ?? store.startEdit(),
    };
  }

  function drop() {
    if (draft?.edit && !draft.pending) store.endEdit(draft.edit);
    draft = null;
  }

  async function commit(value: unknown, createNets = false) {
    const sent: Draft | null = live && { ...live, pending: true, refused: false };
    if (sent) draft = sent;
    const edit = sent?.edit;
    inFlight++;
    const ok = await store.setProperties(sent?.ids ?? ids, { [row.name]: value }, { edit, createNets });
    if (ok) await store.settled();
    inFlight--;
    if (edit) store.endEdit(edit);
    // Typed into again meanwhile: that is a new draft, with an edit of its own.
    if (!sent || draft?.edit !== edit) return;
    // What was typed stays; a choice from a list goes back to the board's.
    draft = ok || !sent.typed ? null : { ...draft!, edit: undefined, pending: false, refused: true };
  }

  function refuse(text: string) {
    store.say(`${row.name}: “${text}” is not a value.`);
    if (draft?.edit) store.endEdit(draft.edit);
    if (draft) draft = { ...draft, edit: undefined, refused: true };
  }

  // Leaving a field that has nothing to send or to answer for shows the board's value.
  function left() {
    if (draft && !draft.pending && !draft.refused && !asking) drop();
  }

  onDestroy(() => {
    if (draft?.edit && !draft.pending) store.endEdit(draft.edit);
  });

  const UNIT_FIELDS = { length: Length, coord: Length, angle: Angle } as const;
  const NUMBERS = ['int', 'float', 'ratio'];

  const netNames = (contains: string) => store.viewer.nets_matching(contains).nets.map((n) => n.name);
  const layerColor = $derived($layers.find((l) => l.name === row.value)?.color);
</script>

{#if row.readOnly}
  <span class="mono">{shown}</span>
{:else if row.type === 'bool'}
  <Bool label={row.name} checked={row.value === 'true'} mixed={row.mixed} oncommit={(v) => commit(v)} />
{:else if row.type === 'choice'}
  <Choice label={row.name} value={row.value} mixed={row.mixed} choices={row.choices} oncommit={(v) => commit(v)} />
{:else if row.type === 'layer'}
  <Layer
    label={row.name}
    value={row.value}
    mixed={row.mixed}
    choices={row.choices}
    color={row.mixed ? undefined : layerColor}
    oncommit={(v) => commit(v)}
  />
{:else}
  <!-- The typed editors. -->
  <span class="typed mono" onfocusout={left}>
    {#if row.type === 'net'}
      <Net
        label={row.name}
        bind:text={getText, setText}
        nets={netNames}
        oninput={typed}
        onrevert={drop}
        onasking={(open) => (asking = open)}
        {unchanged}
        oncommit={commit}
      />
    {:else if row.type === 'area'}
      <Field
        kind="area"
        aria-label={row.name}
        bind:text={getText, setText}
        oninput={typed}
        onrevert={drop}
        onrefuse={refuse}
        {unchanged}
        oncommit={(v) => commit(v)}
      />
    {:else if row.type in UNIT_FIELDS}
      {@const Unit = UNIT_FIELDS[row.type as 'length']}
      <Unit
        aria-label={row.name}
        bind:text={getText, setText}
        oninput={typed}
        onrevert={drop}
        onrefuse={refuse}
        {unchanged}
        oncommit={(v) => commit(v)}
      />
    {:else if NUMBERS.includes(row.type)}
      <NumberField
        aria-label={row.name}
        bind:text={getText, setText}
        oninput={typed}
        onrevert={drop}
        onrefuse={refuse}
        {unchanged}
        oncommit={(v) => commit(v)}
      />
    {:else}
      {@const Editor = row.type === 'layerset' ? LayerSet : row.type === 'color' ? Color : Text}
      <Editor label={row.name} bind:text={getText, setText} oninput={typed} onrevert={drop} {unchanged} oncommit={(v: string) => commit(v)} />
    {/if}
  </span>
{/if}

<style>
  .typed {
    display: block;
  }
  :global(dd) .typed :global(input),
  :global(dd) .typed :global(textarea) {
    box-sizing: border-box;
    width: 100%;
    padding: 0 var(--sp-2);
    font: inherit;
    color: var(--text);
    background: var(--bg-input);
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
  }
</style>
