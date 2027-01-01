<!-- Ported from KiCad: common/widgets/net_selector.cpp (NET_SELECTOR: a list of the nets filtered by what is typed, "<no net>" first) and pcbnew/widgets/pcb_properties_panel.cpp (PG_NET_SELECTOR_EDITOR; updateLists: nets sorted without regard to case) @ 97647cd -->
<!-- Deliberate differences: a name no net has is offered as a new net, after a confirmation, where KiCad adds it outright. The filter takes plain text, not KiCad's wildcards, and the list shows its first entries only. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { MIXED } from '../../lib/panel';
  import Dialog from '../Dialog.svelte';

  const NO_NET = '<no net>';
  /** A large board has thousands of nets; typing narrows them. */
  const SHOWN = 200;

  let {
    label,
    text = $bindable(),
    nets,
    oncommit,
    onrevert,
    onasking,
    unchanged,
    oninput,
  }: {
    label: string;
    text: string;
    /** The names of the nets that contain a text, ignoring case. */
    nets: (contains: string) => string[];
    /** A net was chosen, `create` when the board has none of the name. */
    oncommit: (name: string, create: boolean) => void;
    /** The field was put back. */
    onrevert?: () => void;
    /** The question whether to add a net opened, or was answered. */
    onasking?: (open: boolean) => void;
    /** Whether a chosen name is the board's; by default, the name at the focus. */
    unchanged?: (text: string) => boolean;
    oninput?: () => void;
  } = $props();

  const list = $props.id();
  let kept = '';
  /** What is typed, while something is. */
  let typed = $state<string | null>(null);
  let open = $state(false);
  let at = $state(-1);
  /** The new name being asked about. */
  let asking = $state<string | null>(null);

  const options = $derived.by(() => {
    if (!open) return [];
    const filter = (typed ?? '').toLowerCase();
    const found = nets(typed ?? '').filter((n) => n !== '');
    found.sort((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()));
    if (NO_NET.includes(filter)) found.unshift(NO_NET);
    return found.slice(0, SHOWN);
  });

  const shown = (name: string) => (name === '' ? NO_NET : name);

  function focus(e: FocusEvent & { currentTarget: HTMLInputElement }) {
    if (asking !== null) return;
    kept = text;
    e.currentTarget.select();
  }

  function close() {
    open = false;
    at = -1;
  }

  function revert() {
    text = kept;
    typed = null;
    close();
    onrevert?.();
  }

  function send(name: string, create: boolean) {
    typed = null;
    close();
    text = shown(name);
    if (unchanged ? unchanged(text) : text === kept) return;
    kept = text;
    oncommit(name, create);
  }

  function choose(option: string) {
    send(option === NO_NET ? '' : option, false);
  }

  function enter() {
    if (at >= 0 && options[at] !== undefined) return choose(options[at]);
    if (typed === null) return;
    if (typed === MIXED) return revert();
    const name = typed === NO_NET ? '' : typed;
    if (name === '' || nets(name).includes(name)) return send(name, false);
    close();
    // Before the dialog takes the focus.
    onasking?.(true);
    asking = name;
  }

  function key(e: KeyboardEvent) {
    if (e.isComposing) return;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!open) open = true;
      else if (options.length) {
        const step = e.key === 'ArrowDown' ? 1 : -1;
        at = (Math.max(at, step > 0 ? -1 : 0) + step + options.length) % options.length;
      }
    } else if (e.key === 'Enter') {
      e.preventDefault();
      enter();
    } else if (e.key === 'Escape') {
      revert();
    }
  }

  function input(e: Event & { currentTarget: HTMLInputElement }) {
    typed = e.currentTarget.value;
    open = true;
    at = -1;
    oninput?.();
  }

  // Leaving the list chooses nothing, as KiCad's popup does.
  function blur() {
    if (asking === null) revert();
  }

  function answer(create: boolean) {
    const name = asking;
    asking = null;
    if (name !== null && create) send(name, true);
    else revert();
    onasking?.(false);
  }
</script>

<div class="net">
  <input
    role="combobox"
    aria-label={label}
    aria-expanded={open}
    aria-controls={list}
    autocomplete="off"
    bind:value={text}
    onfocus={focus}
    onclick={() => (open = true)}
    onblur={blur}
    onkeydown={key}
    oninput={input}
  />
  {#if open && options.length}
    <ul id={list} role="listbox" aria-label="Nets">
      {#each options as option, i (option)}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <li
          role="option"
          aria-selected={i === at}
          onpointerdown={(e) => e.preventDefault()}
          onclick={() => choose(option)}
        >
          {option}
        </li>
      {/each}
    </ul>
  {/if}
</div>

{#if asking !== null}
  <Dialog title="Add Net" open error="" onok={() => answer(true)} oncancel={() => answer(false)}>
    <p>The board has no net named “{asking}”. Add it?</p>
  </Dialog>
{/if}

<style>
  .net {
    position: relative;
  }
  ul {
    position: absolute;
    z-index: 2;
    left: 0;
    right: 0;
    max-height: 12em;
    overflow-y: auto;
    margin: 0;
    padding: 0;
    list-style: none;
    background: var(--bg-panel);
    border: 1px solid var(--line-strong);
    box-shadow: var(--shadow);
  }
  li {
    padding: var(--sp-1) var(--sp-3);
    cursor: default;
  }
  li:hover,
  li[aria-selected='true'] {
    background: var(--bg-input);
  }
</style>
