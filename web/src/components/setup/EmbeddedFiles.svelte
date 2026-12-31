<!-- Ported from KiCad: common/dialogs/panel_embedded_files.cpp (PANEL_EMBEDDED_FILES: TransferDataToWindow, AddEmbeddedFile, RemoveEmbeddedFile, onFontEmbedClick, TransferDataFromWindow's question), common/dialogs/panel_embedded_files_base.cpp (the layout and labels) @ 97647cd -->
<!-- Deliberate differences: a name already listed is asked about whatever the new file holds, where KiCad compares the contents first, and a file only footprints hold is refused. The question about footprints is a box shown once a file they hold is removed, ticked as the question's default is, where KiCad asks at OK. "Embed fonts" hides the font files when unticked and shows them again when ticked, and adds none. Files added at once are limited by the size of one command. There is no Export... and no menu to copy a reference. -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<script lang="ts">
  import { untrack } from 'svelte';

  import type { PageFields } from './setup';
  import './setup.css';

  let {
    fields,
    onchange,
  }: {
    fields: PageFields;
    onchange: (fields: PageFields) => void;
  } = $props();

  interface Row {
    name: string;
    type?: string;
    inherited?: boolean;
    in_footprints?: boolean;
    data_base64?: string;
  }

  /** The most base64 the new files may hold, so that OK's command fits in one message. */
  const MOST = (64 << 20) - (1 << 16);
  /** The extensions of the font files the server will find in a new file's name. */
  const FONT = /.\.(woff2?|ttf|otf)$/i;

  // The page as it was read.
  const read: Row[] = untrack(() => fields.files);
  const fontsRead: boolean = untrack(() => fields.embed_fonts);

  let picker: HTMLInputElement;
  let questions = $state<{ name: string; data_base64: string }[]>([]);
  let message = $state('');
  let deleteToo = $state(true);

  const rows = $derived(fields.files as Row[]);
  const was = (name: string) => read.find((r) => r.name === name);

  /** Whether unticking the box takes a file out. */
  const dropped = (row: Row, embed: boolean) =>
    fontsRead &&
    !embed &&
    row.data_base64 === undefined &&
    (was(row.name)?.type ?? (FONT.test(row.name) ? 'font' : '')) === 'font';

  /** Whether a file footprints hold is to leave the board. */
  const held = (list: Row[], embed: boolean) =>
    read.some(
      (r) =>
        r.in_footprints &&
        !r.inherited &&
        !list.some((row) => row.name === r.name && !dropped(row, embed)),
    );

  const shown = $derived(rows.filter((r) => !dropped(r, fields.embed_fonts)));

  function emit(list: Row[], embed: boolean, fromFootprints = deleteToo) {
    const unchanged =
      list.length === read.length &&
      list.every((r) => r.data_base64 === undefined && was(r.name) !== undefined);
    const files = unchanged
      ? read
      : list.map(({ name, data_base64 }) =>
          data_base64 === undefined ? { name } : { name, data_base64 },
        );
    const next: PageFields = { embed_fonts: embed, files };
    if (!fromFootprints && held(list, embed)) next.delete_from_footprints = false;
    onchange(next);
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
      const size = rows.reduce((sum, r) => sum + (r.data_base64?.length ?? 0), 0);
      let data_base64: string;
      try {
        if (file.size === 0 || size + Math.ceil(file.size / 3) * 4 > MOST) throw new Error();
        data_base64 = await base64(file);
      } catch {
        message = `Failed to add file '${name}'.`;
        continue;
      }
      const there = rows.find((r) => r.name === name);
      if (!there) emit([...rows, { name, data_base64 }], fields.embed_fonts);
      else if (was(name)?.inherited) {
        message = `A file named '${name}' is already embedded, but the file on disk has different content.`;
      } else if (there.data_base64 !== data_base64) questions.push({ name, data_base64 });
    }
  }

  function answer(replace: boolean) {
    const file = questions.shift();
    if (file && replace) {
      emit(
        rows.map((r) => (r.name === file.name ? file : r)),
        fields.embed_fonts,
      );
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

  {#if held(rows, fields.embed_fonts)}
    <p>Deleted embedded files are also referenced in some footprints.</p>
    <label>
      <input
        type="checkbox"
        checked={deleteToo}
        onchange={(e) => {
          deleteToo = e.currentTarget.checked;
          emit(rows, fields.embed_fonts, deleteToo);
        }}
      />
      Delete from footprints as well
    </label>
  {/if}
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
