<!-- Ported from KiCad: pcbnew/widgets/pcb_net_inspector_panel.cpp (PCB_NET_INSPECTOR_PANEL::onDeleteSelectedNet: the question before deleting a net in use) @ 97647cd -->
<!-- Deliberate differences: the deletion can be undone. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { deleteNetFields } from '../../lib/actions';
  import { unescapeName } from '../../lib/nets';
  import type { BoardStore } from '../../lib/stores';
  import Dialog from '../Dialog.svelte';

  let { store, net }: { store: BoardStore; net: string } = $props();

  const dialog = $derived(store.dialog);
</script>

<Dialog
  title="Confirmation"
  open
  error={$dialog?.error ?? ''}
  onok={() => void store.submitDialog(deleteNetFields(net), [])}
  oncancel={() => store.closeDialog()}
  okDisabled={$dialog?.busy}
  okLabel="Yes"
  cancelLabel="No"
>
  <p>Net '{unescapeName(net)}' is in use.  Delete anyway?</p>
</Dialog>

<style>
  p {
    margin: 0;
  }
</style>
