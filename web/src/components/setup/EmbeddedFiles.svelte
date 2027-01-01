<!-- Ported from KiCad: common/dialogs/panel_embedded_files.cpp (PANEL_EMBEDDED_FILES: TransferDataToWindow, AddEmbeddedFile, RemoveEmbeddedFile, onFontEmbedClick), common/dialogs/panel_embedded_files_base.cpp (the layout and labels) @ 97647cd -->
<!-- Deliberate differences: a name already listed is asked about whatever the new file holds, where KiCad compares the contents first, and a file only footprints hold is refused. "Embed fonts" hides the font files it takes out, as the board was when the page was read, and changing it back shows them again, so only a box left changed at OK takes any out; the fonts the text uses are embedded by the server at OK, so they are listed when the dialog is next opened. Files added at once are limited by the size of one command. There is no Export... and no menu to copy a reference. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { untrack } from 'svelte';

  import { added, conflict, dropped, fits, panelFields, type FileRow } from './embeddedfiles';
  import type { PageFields } from './setup';
  import './setup.css';

  let {
    fields,
    onchange,
  }: {
    fields: PageFields;
    onchange: (fields: PageFields) => void;
  } = $props();

  // The page as it was read.
  const read: FileRow[] = untrack(() => fields.files);
  const fontsRead: boolean = untrack(() => fields.embed_fonts);

  let picker: HTMLInputElement;
  let questions = $state<{ name: string; data_base64: string }[]>([]);
  let message = $state('');

  const rows = $derived(fields.files as FileRow[]);
  const was = (name: string) => read.find((r) => r.name === name);

  const asRead = { read, fontsRead };
  const shown = $derived(rows.filter((r) => !dropped(asRead, r, fields.embed_fonts)));

  function emit(list: FileRow[], embed: boolean) {
    onchange(panelFields(asRead, list, embed));
  }

  function remove(name: string) {
    if (was(name)?.inherited) {
      message = 'Embedded files inherited from a parent symbol cannot be removed.';
      return;
    }
    message = '';
    emit(
      rows.filter((r) => r.name !== name),
      fields.embed_fonts,
    );
  }

  const base64 = (file: File) =>
    new Promise<string>((ok, fail) => {
      const reader = new FileReader();
      reader.onload = () => ok((reader.result as string).replace(/^[^,]*,/, ''));
      reader.onerror = () => fail(reader.error);
      reader.readAsDataURL(file);
    });

  async function add(files: File[]) {
    message = '';
    for (const file of files) {
      const name = file.name;
      let data_base64: string;
      try {
        if (!fits(rows, file.size)) throw new Error();
        data_base64 = await base64(file);
      } catch {
        message = `Failed to add file '${name}'.`;
        continue;
      }
      const clash = conflict(asRead, rows, name, data_base64);
      if (clash === 'none') emit(added(rows, { name, data_base64 }), fields.embed_fonts);
      else if (clash === 'ask') questions.push({ name, data_base64 });
      else if (clash === 'inherited') {
        message = `A file named '${name}' is already embedded, but the file on disk has different content.`;
      }
    }
  }

  function answer(replace: boolean) {
    const file = questions.shift();
    if (file && replace) {
      emit(added(rows, file), fields.embed_fonts);
    }
  }
</script>

<div class="panel">
  <table aria-label="Embedded files">
    <thead>
      <tr><th>Filename</th><th>Embedded Reference</th><th></th></tr>
    </thead>
    <tbody>
      {#each shown as row (row.name)}
        <tr>
          <td>{row.name}</td>
          <td>kicad-embed://{row.name}</td>
          <td>
            <button
              type="button"
              aria-label="Remove embedded file {row.name}"
              onclick={() => remove(row.name)}>Remove</button
            >
          </td>
        </tr>
      {/each}
    </tbody>
  </table>

  <div class="bar">
    <button type="button" onclick={() => picker.click()}>Add embedded file…</button>
    <input
      bind:this={picker}
      type="file"
      multiple
      hidden
      aria-label="Add embedded file"
      onchange={(e) => {
        const chosen = [...(e.currentTarget.files ?? [])];
        e.currentTarget.value = '';
        void add(chosen);
      }}
    />
    <label title="Store a copy of all fonts used">
      <input
        type="checkbox"
        checked={fields.embed_fonts}
        onchange={(e) => emit(rows, e.currentTarget.checked)}
      />
      Embed fonts
    </label>
  </div>

  {#if message}<p role="status">{message}</p>{/if}
  {#if questions.length > 0}
    <div role="alertdialog" aria-label="Embedded File Conflict" class="question">
      <p>A file named '{questions[0].name}' is already embedded.</p>
      <p>Do you want to replace the embedded file with the new version?</p>
      <button type="button" onclick={() => answer(true)}>Replace</button>
      <button type="button" onclick={() => answer(false)}>Reuse Existing</button>
    </div>
  {/if}
</div>

<style>
  .bar {
    margin-top: var(--sp-4);
  }
  .question {
    margin-top: var(--sp-4);
    padding: var(--sp-4);
    background: var(--warn-soft);
    border: 1px solid var(--warn);
    border-radius: var(--radius-md);
  }
</style>
