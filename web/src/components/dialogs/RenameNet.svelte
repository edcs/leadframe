<!-- Ported from KiCad: pcbnew/widgets/pcb_net_inspector_panel.cpp (PCB_NET_INSPECTOR_PANEL::onRenameSelectedNet: the "Rename Net" prompt) @ 97647cd -->
<!-- Deliberate differences: those of lib/nets.ts. A refusal shows in the prompt, which keeps what was typed, where KiCad clears a name in use. The rename can be undone. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { untrack } from 'svelte';
  import { get } from 'svelte/store';

  import { renamedNet, shortNetName } from '../../lib/nets';
  import type { BoardStore } from '../../lib/stores';
  import Dialog from '../Dialog.svelte';

  let { store, net }: { store: BoardStore; net: string } = $props();

  let typed = $state(untrack(() => shortNetName(net)));
  const dialog = $derived(store.dialog);

  function ok() {
    const names = get(store.nets).map((n) => n.name);
    const answer = renamedNet(net, typed, names);
    if ('error' in answer) store.dialogError(answer.error);
    else if (answer.name === null) store.closeDialog();
    else void store.submitDialog({ command: 'rename_net', net, name: answer.name }, []);
  }
</script>

<Dialog
  title="Rename Net"
  open
  error={$dialog?.error ?? ''}
  onok={ok}
  oncancel={() => store.closeDialog()}
  okDisabled={$dialog?.busy}
>
  <label>Net name: <input bind:value={typed} data-initial spellcheck="false" /></label>
</Dialog>

<style>
  label {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
  }
  input {
    flex: 1;
  }
</style>
