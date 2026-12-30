// SPDX-License-Identifier: GPL-3.0-or-later
// The pages Board Setup has a panel for, in the order KiCad stores them, which is the order OK
// sets them in. A page is one entry here.
import type { Component } from 'svelte';

import BoardEditorLayers from './BoardEditorLayers.svelte';
import BoardFinish from './BoardFinish.svelte';
import DrillChart from './DrillChart.svelte';
import PhysicalStackup from './PhysicalStackup.svelte';
import type { BoardSetupSession, SetupState } from './setup';
import SolderMaskPaste from './SolderMaskPaste.svelte';

export interface Panel {
  component: Component<any>;
  /** The pages it shows, all read before it does; its own alone when left out. */
  reads?: string[];
  /** What it takes besides its own `fields`, `onchange` and `onproblem`. */
  props?: (state: SetupState, session: BoardSetupSession) => Record<string, unknown>;
}

export const PANELS: Record<string, Panel> = {
  board_editor_layers: { component: BoardEditorLayers },
  physical_stackup: {
    component: PhysicalStackup,
    reads: ['board_editor_layers', 'physical_stackup'],
    props: (state, session) => ({
      layers: state.pages.board_editor_layers!.fields,
      oncopper: (count: number) => session.setCopperCount(count),
    }),
  },
  board_finish: { component: BoardFinish },
  drill_chart: { component: DrillChart },
  solder_mask_paste: { component: SolderMaskPaste },
};
