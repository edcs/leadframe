// Ported from KiCad: pcbnew/dialogs/dialog_board_setup.cpp (DIALOG_BOARD_SETUP: the page tree, its titles and order) @ 97647cd
// Deliberate differences: the rule pages under each family of Design Rules aren't listed, only the families, which wait for design rule checks. A page Leadframe doesn't offer is greyed and says why, where KiCad has every page. A heading opens the first offered page under it, and one with none is only a title.
// SPDX-License-Identifier: GPL-3.0-or-later
// Board Setup's page tree.

export interface SetupNode {
  title: string;
  /** The page's name in `get_board_setup`; a heading with pages under it has none. */
  page?: string;
  /** Why a page isn't offered here, as the tree says it. */
  note?: string;
  children?: SetupNode[];
}

const RULES = 'waits for design rule checks';
const ZONES = 'waits for zones and teardrops';
const ROUTING = 'waits for routing';
/** A page the server offers, which has no panel here yet. */
const LATER = 'not in this dialog yet';
/** A page that neither the server nor this dialog has. */
const EMBEDDING = 'waits for embedded file editing';

const offered = (title: string, page: string): SetupNode => ({ title, page });
const waits = (title: string, page: string, note: string): SetupNode => ({ title, page, note });

/** The copper counts Physical Stackup's "Copper layers:" offers. */
export const COPPER_CHOICES = Array.from({ length: 16 }, (_, i) => 2 * (i + 1));

export const SETUP_PAGES: SetupNode[] = [
  {
    title: 'Board Stackup',
    children: [
      offered('Board Editor Layers', 'board_editor_layers'),
      offered('Physical Stackup', 'physical_stackup'),
      offered('Board Finish', 'board_finish'),
      offered('Drill Chart', 'drill_chart'),
    ],
  },
  {
    title: 'Text & Graphics',
    children: [
      waits('Defaults', 'defaults', LATER),
      waits('Formatting', 'formatting', LATER),
      waits('Text Variables', 'text_variables', LATER),
    ],
  },
  {
    title: 'Design Rules',
    children: [
      waits('Constraints', 'constraints', RULES),
      waits('Clearance', 'clearance', RULES),
      waits('Tracks and Vias', 'tracks_and_vias', RULES),
      waits('Holes', 'holes', RULES),
      waits('Silkscreen', 'silkscreen', RULES),
      // The family's own page is empty in KiCad, and opens the first page under it.
      { title: 'Mask and Paste', children: [offered('Solder Mask/Paste', 'solder_mask_paste')] },
      waits('High Speed', 'high_speed', RULES),
      waits('Footprints', 'footprints', RULES),
      waits('Pre-defined Sizes', 'pre_defined_sizes', LATER),
      waits('Microvia Stacks', 'microvia_stacks', LATER),
      waits('Zones', 'zones', ZONES),
      waits('Teardrops', 'teardrops', ZONES),
      waits('Length-tuning Patterns', 'length_tuning_patterns', ROUTING),
      waits('Tuning Profiles', 'tuning_profiles', ROUTING),
      waits('Net Classes', 'net_classes', LATER),
      waits('Component Classes', 'component_classes', LATER),
      waits('Custom Rules', 'custom_rules', RULES),
      waits('Violation Severity', 'violation_severity', RULES),
    ],
  },
  { title: 'Board Data', children: [waits('Embedded Files', 'embedded_files', EMBEDDING)] },
];

/** The tree as a list, each node with how deep it is. */
export function flatPages(nodes = SETUP_PAGES, depth = 0): { node: SetupNode; depth: number }[] {
  return nodes.flatMap((node) => [{ node, depth }, ...flatPages(node.children ?? [], depth + 1)]);
}

/** The page a heading opens: the first under it that is offered, as KiCad's tree drops
 * through an empty page to the one below. */
export function firstOffered(node: SetupNode): string | undefined {
  return flatPages(node.children ?? []).find(({ node }) => node.page && !node.note)?.node.page;
}

/** The page's title in the tree. */
export function pageTitle(page: string): string {
  return flatPages().find(({ node }) => node.page === page)?.node.title ?? page;
}
