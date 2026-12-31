<script lang="ts">
  import { onMount } from 'svelte';

  import BoardCanvas from './components/BoardCanvas.svelte';
  import BoardSetup from './components/BoardSetup.svelte';
  import FootprintChooser from './components/FootprintChooser.svelte';
  import DimensionProperties from './components/dialogs/DimensionProperties.svelte';
  import CopperZoneProperties from './components/dialogs/CopperZoneProperties.svelte';
  import NonCopperZoneProperties from './components/dialogs/NonCopperZoneProperties.svelte';
  import RuleAreaProperties from './components/dialogs/RuleAreaProperties.svelte';
  import TrackViaProperties from './components/dialogs/TrackViaProperties.svelte';
  import FootprintProperties from './components/dialogs/FootprintProperties.svelte';
  import PadProperties from './components/dialogs/PadProperties.svelte';
  import TextBoxProperties from './components/dialogs/TextBoxProperties.svelte';
  import TextProperties from './components/dialogs/TextProperties.svelte';
  import MoveExact from './components/dialogs/MoveExact.svelte';
  import PasteSpecial from './components/dialogs/PasteSpecial.svelte';
  import PositionRelative from './components/dialogs/PositionRelative.svelte';
  import DeleteNet from './components/dialogs/DeleteNet.svelte';
  import LibraryTables from './components/dialogs/LibraryTables.svelte';
  import RenameNet from './components/dialogs/RenameNet.svelte';
  import CleanupTracksVias from './components/dialogs/CleanupTracksVias.svelte';
  import ExchangeFootprints from './components/dialogs/ExchangeFootprints.svelte';
  import GlobalEditTextGraphics from './components/dialogs/GlobalEditTextGraphics.svelte';
  import GlobalEditTracksVias from './components/dialogs/GlobalEditTracksVias.svelte';
  import RemoveUnusedPads from './components/dialogs/RemoveUnusedPads.svelte';
  import ItemBrowser from './components/ItemBrowser.svelte';
  import LayerList from './components/LayerList.svelte';
  import MenuBar from './components/MenuBar.svelte';
  import ViewOptions from './components/ViewOptions.svelte';
  import Properties from './components/Properties.svelte';
  import StatusBar from './components/StatusBar.svelte';
  import init, { Viewer } from './lib/wasm/lf_wasm.js';
  import { isMac } from './lib/selection';
  import { BoardStore, type ViewerLike } from './lib/stores';
  import type { Envelope } from './lib/api';
  import { LiveConnection } from './lib/ws';
  import { browserEnv, zoomSweep, type SweepEnv, type SweepOptions } from './lib/sweep';

  let store = $state<BoardStore | null>(null);
  let viewer = $state<ViewerLike | null>(null);
  let boards = $state<string[]>([]);
  let choosing = $state(false);
  let failure = $state('');
  /** Why the board list couldn't be read, when it couldn't. */
  let listError = $state('');
  let chooser = $state<HTMLDivElement>();
  let theme = $state(document.documentElement.dataset.theme === 'light' ? 'light' : 'dark');

  let conn: LiveConnection | null = null;

  /** The browser's storage, or none where it is blocked. */
  function localStorageOrNull(): Storage | null {
    try {
      return localStorage;
    } catch {
      return null;
    }
  }

  const notice = $derived(store ? store.notice : null);
  const conflict = $derived(store ? store.conflict : null);
  const board = $derived(store ? store.board : null);
  const dialog = $derived(store ? store.dialog : null);
  const picking = $derived(store ? store.picking : null);

  /**
   * Which board opens: `?board=<path>` if given; otherwise the project's only board;
   * otherwise the user chooses from the project's boards.
   */
  async function chooseBoard(s: BoardStore) {
    const asked = new URLSearchParams(location.search).get('board');
    try {
      const response = await fetch('/boards.json');
      if (!response.ok) throw new Error(`the server answered ${response.status}`);
      boards = ((await response.json()) as { boards: string[] }).boards;
    } catch (e) {
      boards = [];
      listError = `Can't list the project's boards: ${e instanceof Error ? e.message : e}.`;
      s.say(listError, true);
    }
    if (asked) return s.openBoard(asked);
    if (boards.length === 1) return s.openBoard(boards[0]);
    choosing = true;
  }

  function start(s: BoardStore) {
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    const c = new LiveConnection({ url: `${proto}://${location.host}/ws` });
    conn = c;
    c.onFrame = (frame) => s.handleFrame(frame);
    c.onState = (state) => s.linkState.set(state);
    let first = true;
    c.onOpen = () => {
      if (first) {
        first = false;
        void chooseBoard(s);
      } else {
        s.resubscribe();
      }
    };
    c.connect();
    return c;
  }

  async function oncanvas(canvas: HTMLCanvasElement) {
    try {
      await init();
      // WebGL2 unless the address asks for WebGPU, which CI can't test (no WebGPU on Linux Chrome).
      const webgpu = new URLSearchParams(location.search).get('gpu') === 'webgpu';
      viewer = (await Viewer.create(canvas, webgpu)) as unknown as ViewerLike;
    } catch (e) {
      failure = `The board view can't start: ${e}`;
      return;
    }
  }

  $effect(() => {
    if (viewer && !store) {
      // The link is the connection; the store is made first so frames have somewhere to go.
      const link = {
        subscribe: (b: string) => conn?.subscribe(b) ?? false,
        reload: (b: string) => conn?.reload(b) ?? false,
        command: (e: Envelope) =>
          conn ? conn.command(e) : Promise.reject(new Error('Not connected.')),
      };
      const s = new BoardStore({ viewer, link, storage: localStorageOrNull() });
      store = s;
      start(s);
      // The test hook: dev builds, or a page opened with `?debug`.
      if (import.meta.env.DEV || new URLSearchParams(location.search).has('debug')) {
        const zoom = (opts: SweepOptions) =>
          zoomSweep(opts, browserEnv(document.querySelector('canvas')!, viewer as unknown as SweepEnv['viewer']));
        (window as unknown as Record<string, unknown>).__leadframe = {
          store: s,
          viewer,
          zoomSweep: zoom,
        };
      }
    }
  });

  onMount(() => () => conn?.close());

  // The chooser takes focus when it opens, so the keyboard works in it at once.
  $effect(() => {
    chooser?.querySelector('button')?.focus();
  });

  function pick(path: string) {
    choosing = false;
    store?.openBoard(path);
  }

  function toggleTheme() {
    theme = theme === 'dark' ? 'light' : 'dark';
    document.documentElement.dataset.theme = theme;
    localStorage.setItem('leadframe-theme', theme);
  }
</script>

<div class="app">
  <header>
    <span class="mark" aria-hidden="true"></span>
    <strong>Leadframe</strong>
    {#if store}<MenuBar {store} />{/if}
    {#if store && boards.length > 1}
      <select
        aria-label="Board"
        value={$board ?? ''}
        onchange={(e) => store?.openBoard(e.currentTarget.value)}
      >
        {#each boards as b (b)}<option value={b}>{b}</option>{/each}
      </select>
    {/if}
    <span class="grow"></span>
    {#if store}
      <button class="quiet" onclick={() => store?.undo()} title="Undo">Undo <kbd>Ctrl Z</kbd></button>
      <button class="quiet" onclick={() => store?.redo()} title="Redo">Redo <kbd>Shift Ctrl Z</kbd></button>
      <button class="quiet" onclick={() => store?.fit()} title="Fit the board">Fit <kbd>{isMac() ? 'Cmd 0' : 'Home'}</kbd></button>
      <button onclick={() => store?.save(false)} title="Save the board file">Save <kbd>Ctrl S</kbd></button>
    {/if}
    <button class="quiet" onclick={toggleTheme} aria-label="Switch to {theme === 'dark' ? 'light' : 'dark'} theme">
      {theme === 'dark' ? 'Light' : 'Dark'}
    </button>
  </header>

  {#if conflict && $conflict}
    <div class="banner" role="alert">
      <span>The file changed on disk while you have unsaved edits.</span>
      <button onclick={() => store?.reload()}>Reload</button>
      <button class="primary" onclick={() => store?.save(true)}>Keep mine and save</button>
    </div>
  {/if}

  <aside class="left">
    {#if store}
      <div class="layers"><LayerList {store} /></div>
      <ViewOptions {store} />
    {/if}
  </aside>

  <main>
    <BoardCanvas {store} {viewer} {oncanvas} />
    {#if failure}
      <p class="overlay-msg" role="alert">{failure}</p>
    {:else if choosing && boards.length}
      <div
        class="overlay-msg chooser"
        role="dialog"
        aria-modal="true"
        aria-label="Choose a board"
        tabindex="-1"
        bind:this={chooser}
      >
        <h2>Open a board</h2>
        <ul>
          {#each boards as b (b)}
            <li><button onclick={() => pick(b)}><span class="mono">{b}</span></button></li>
          {/each}
        </ul>
      </div>
    {:else if choosing}
      <p class="overlay-msg" role={listError ? 'alert' : undefined}>
        {listError || 'No board files in this project. Add a .kicad_pcb to the folder you served.'}
      </p>
    {/if}
    {#if picking && $picking}
      <p class="pick" role="status">{$picking.message} Esc cancels.</p>
    {/if}
    {#if notice && $notice}
      <div class="notice" class:sticky={$notice.sticky} role="status">
        <span>{$notice.text}</span>
        <button class="quiet" onclick={() => store?.dismiss()} aria-label="Dismiss">Dismiss</button>
      </div>
    {/if}
  </main>

  <aside class="right">
    {#if store}
      <div class="top"><ItemBrowser {store} /></div>
      <div class="bottom"><Properties {store} /></div>
    {/if}
  </aside>

  {#if store}<div class="status"><StatusBar {store} /></div>{/if}
</div>

{#if store && dialog && $dialog}
  {#key $dialog.key}
    {#if $dialog.name === 'boardSetup'}
      <BoardSetup {store} />
    {:else if $dialog.name === 'exchangeFootprints'}
      <ExchangeFootprints
        {store}
        mode={$dialog.props.mode as 'update' | 'change'}
        ids={$dialog.props.ids as string[]}
        selected={$dialog.props.selected as boolean}
      />
    {:else if $dialog.name === 'globalEditTracksVias'}
      <GlobalEditTracksVias {store} />
    {:else if $dialog.name === 'globalEditTextGraphics'}
      <GlobalEditTextGraphics {store} />
    {:else if $dialog.name === 'cleanupTracksVias'}
      <CleanupTracksVias {store} />
    {:else if $dialog.name === 'removeUnusedPads'}
      <RemoveUnusedPads {store} />
    {:else if $dialog.name === 'libraryTables'}
      <LibraryTables {store} />
    {:else if $dialog.name === 'renameNet'}
      <RenameNet {store} net={$dialog.props.net as string} />
    {:else if $dialog.name === 'deleteNet'}
      <DeleteNet {store} net={$dialog.props.net as string} />
    {:else if $dialog.name === 'moveExact'}
      <MoveExact {store} ids={$dialog.props.ids as string[]} />
    {:else if $dialog.name === 'pasteSpecial'}
      <PasteSpecial {store} text={$dialog.props.text as string} />
    {:else if $dialog.name === 'positionRelative'}
      <PositionRelative {store} ids={$dialog.props.ids as string[]} />
    {:else if $dialog.name === 'footprintChooser'}
      <FootprintChooser {store} />
    {:else if $dialog.name === 'padProperties'}
      <PadProperties {store} id={$dialog.props.id as string} />
    {:else if $dialog.name === 'footprintProperties'}
      <FootprintProperties {store} id={$dialog.props.id as string} />
    {:else if $dialog.name === 'textProperties'}
      <TextProperties {store} id={$dialog.props.id as string} />
    {:else if $dialog.name === 'textBoxProperties'}
      <TextBoxProperties {store} id={$dialog.props.id as string} />
    {:else if $dialog.name === 'dimensionProperties'}
      <DimensionProperties {store} id={$dialog.props.id as string} />
    {:else if $dialog.name === 'trackViaProperties'}
      <TrackViaProperties {store} ids={$dialog.props.ids as string[]} />
    {:else if $dialog.name === 'copperZoneProperties'}
      <CopperZoneProperties {store} id={$dialog.props.id as string} />
    {:else if $dialog.name === 'nonCopperZoneProperties'}
      <NonCopperZoneProperties {store} id={$dialog.props.id as string} />
    {:else if $dialog.name === 'ruleAreaProperties'}
      <RuleAreaProperties {store} id={$dialog.props.id as string} />
    {/if}
  {/key}
{/if}

<style>
  .app {
    display: grid;
    height: 100%;
    grid-template-columns: var(--side-w) minmax(0, 1fr) var(--side-w-right);
    grid-template-rows: var(--toolbar-h) auto minmax(0, 1fr) var(--status-h);
    grid-template-areas:
      'head head head'
      'banner banner banner'
      'left main right'
      'status status status';
  }
  header {
    grid-area: head;
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    padding: 0 var(--sp-4) 0 var(--sp-5);
    background: var(--bg-panel);
    border-bottom: 1px solid var(--line);
  }
  header strong {
    font-weight: 600;
    letter-spacing: 0.01em;
    margin-right: var(--sp-4);
  }
  .mark {
    width: 14px;
    height: 14px;
    border-left: 3px solid var(--accent);
    border-bottom: 3px solid var(--accent);
  }
  .grow {
    flex: 1;
  }
  header kbd {
    margin-left: var(--sp-2);
  }
  .banner {
    grid-area: banner;
    display: flex;
    align-items: center;
    gap: var(--sp-4);
    padding: var(--sp-3) var(--sp-5);
    background: var(--warn-soft);
    border-bottom: 1px solid var(--warn);
    color: var(--text);
  }
  .banner span {
    flex: 1;
  }
  .left {
    display: grid;
    grid-template-rows: minmax(0, 1fr) auto;
    overflow-y: auto;
    grid-area: left;
    background: var(--bg-panel);
    border-right: 1px solid var(--line);
    min-height: 0;
  }
  .layers {
    min-height: 120px;
    overflow: hidden;
  }
  .right {
    grid-area: right;
    display: grid;
    grid-template-rows: minmax(0, 1fr) auto;
    background: var(--bg-panel);
    border-left: 1px solid var(--line);
    min-height: 0;
  }
  .right .top {
    min-height: 0;
  }
  .right .bottom {
    border-top: 1px solid var(--line-strong);
  }
  main {
    grid-area: main;
    position: relative;
    min-width: 0;
    min-height: 0;
  }
  .status {
    grid-area: status;
  }
  .overlay-msg {
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    margin: 0;
    padding: var(--sp-5) var(--sp-6);
    background: var(--bg-panel);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow);
    max-width: 420px;
  }
  .chooser {
    padding: 0;
    min-width: 280px;
    max-height: 70%;
    overflow: auto;
  }
  .chooser h2 {
    margin: 0;
    padding: var(--sp-4) var(--sp-5);
    font-size: var(--text-sm);
    font-weight: 600;
    border-bottom: 1px solid var(--line);
  }
  .chooser ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .chooser li button {
    width: 100%;
    height: 28px;
    border: 0;
    border-radius: 0;
    background: transparent;
  }
  .chooser li button:hover {
    background: var(--bg-hover);
  }
  .pick {
    position: absolute;
    top: var(--sp-5);
    left: 50%;
    transform: translateX(-50%);
    margin: 0;
    padding: var(--sp-3) var(--sp-5);
    background: var(--bg-raised);
    border: 1px solid var(--accent);
    border-radius: var(--radius-md);
    pointer-events: none;
  }
  .notice {
    position: absolute;
    left: 50%;
    bottom: var(--sp-6);
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: var(--sp-4);
    padding: var(--sp-3) var(--sp-3) var(--sp-3) var(--sp-5);
    background: var(--bg-raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow);
    max-width: 80%;
  }
  .notice.sticky {
    border-color: var(--danger);
  }
</style>
