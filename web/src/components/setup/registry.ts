// SPDX-License-Identifier: GPL-3.0-or-later
// The pages Board Setup has a panel for, in the order KiCad stores them, which is the order OK
// sets them in. A page is one entry here.
import type { Component } from 'svelte';
import { get } from 'svelte/store';

import BoardEditorLayers from './BoardEditorLayers.svelte';
import BoardFinish from './BoardFinish.svelte';
import ComponentClasses from './ComponentClasses.svelte';
import Defaults from './Defaults.svelte';
import DrillChart from './DrillChart.svelte';
import EmbeddedFiles from './EmbeddedFiles.svelte';
import Formatting from './Formatting.svelte';
import MicroviaStacks from './MicroviaStacks.svelte';
import NetClasses from './NetClasses.svelte';
import { matchingNets } from './netclasses';
import PhysicalStackup from './PhysicalStackup.svelte';
import PreDefinedSizes from './PreDefinedSizes.svelte';
import type { BoardSetupSession, SetupState } from './setup';
import SolderMaskPaste from './SolderMaskPaste.svelte';
import TextVariables from './TextVariables.svelte';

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
  defaults: { component: Defaults },
  formatting: { component: Formatting },
  text_variables: { component: TextVariables },
  solder_mask_paste: { component: SolderMaskPaste },
  pre_defined_sizes: { component: PreDefinedSizes },
  microvia_stacks: {
    component: MicroviaStacks,
    props: (state, session) => ({
      copper: session.copperLayers(state),
      layerName: session.layerNames(state),
    }),
  },
  net_classes: {
    component: NetClasses,
    props: (_, session) => ({
      matching: (pattern: string) => matchingNets(session.store.viewer, pattern),
      refuse: (message: string) => session.store.dialogError(message),
    }),
  },
  component_classes: {
    component: ComponentClasses,
    props: (_, { store }) => ({
      choices: () => store.viewer.component_class_choices(),
      selected: () => {
        const chosen = new Set(get(store.selection));
        return store.viewer
          .footprints()
          .filter((f) => chosen.has(f.id))
          .map((f) => f.reference)
          .sort();
      },
    }),
  },
  embedded_files: { component: EmbeddedFiles },
};
