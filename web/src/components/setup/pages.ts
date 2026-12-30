// Ported from KiCad: pcbnew/dialogs/dialog_board_setup.cpp (DIALOG_BOARD_SETUP: the page tree, its titles and order) @ 97647cd
// Deliberate differences: the rule pages under each family of Design Rules aren't listed, only the families, which wait for design rule checks. A page Leadframe doesn't offer is greyed and says what it waits for.
// SPDX-License-Identifier: GPL-3.0-or-later
// Board Setup's page tree.

export interface SetupNode {
  title: string;
  /** The page's name in `get_board_setup`; a heading with pages under it has none. */
  page?: string;
  /** What a page that isn't offered here waits for. */
  waitsFor?: string;
  children?: SetupNode[];
}

const RULES = 'design rule checks';
const ZONES = 'zones and teardrops';
const ROUTING = 'routing';
/** A page the server offers, whose panel the browser doesn't have yet. */
const BROWSER = 'the browser';

const offered = (title: string, page: string): SetupNode => ({ title, page });
const waits = (title: string, page: string, waitsFor: string): SetupNode => ({
  title,
  page,
  waitsFor,
});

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
      waits('Defaults', 'defaults', BROWSER),
      waits('Formatting', 'formatting', BROWSER),
      waits('Text Variables', 'text_variables', BROWSER),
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
      {
        ...waits('Mask and Paste', 'mask_and_paste', RULES),
        children: [offered('Solder Mask/Paste', 'solder_mask_paste')],
      },
      waits('High Speed', 'high_speed', RULES),
      waits('Footprints', 'footprints', RULES),
      waits('Pre-defined Sizes', 'pre_defined_sizes', BROWSER),
      waits('Microvia Stacks', 'microvia_stacks', BROWSER),
      waits('Zones', 'zones', ZONES),
      waits('Teardrops', 'teardrops', ZONES),
      waits('Length-tuning Patterns', 'length_tuning_patterns', ROUTING),
      waits('Tuning Profiles', 'tuning_profiles', ROUTING),
      waits('Net Classes', 'net_classes', BROWSER),
      waits('Component Classes', 'component_classes', BROWSER),
      waits('Custom Rules', 'custom_rules', RULES),
      waits('Violation Severity', 'violation_severity', RULES),
    ],
  },
  { title: 'Board Data', children: [waits('Embedded Files', 'embedded_files', BROWSER)] },
];

/** The tree as a list, each node with how deep it is. */
export function flatPages(nodes = SETUP_PAGES, depth = 0): { node: SetupNode; depth: number }[] {
  return nodes.flatMap((node) => [{ node, depth }, ...flatPages(node.children ?? [], depth + 1)]);
}

/** The page's title in the tree. */
export function pageTitle(page: string): string {
  return flatPages().find(({ node }) => node.page === page)?.node.title ?? page;
}
