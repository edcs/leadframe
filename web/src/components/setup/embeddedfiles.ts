// Ported from KiCad: common/dialogs/panel_embedded_files.cpp (PANEL_EMBEDDED_FILES: AddEmbeddedFile, onFontEmbedClick, TransferDataFromWindow's question) @ 97647cd
// Deliberate differences: those of EmbeddedFiles.svelte.
// SPDX-License-Identifier: GPL-3.0-or-later
// What the Embedded Files page works out from its list.
import type { PageFields } from './setup';

/** A file of the list: one the page was read with, or a new one with its data. */
export interface FileRow {
  name: string;
  type?: string;
  inherited?: boolean;
  in_footprints?: boolean;
  data_base64?: string;
}

/** The page as it was read. */
export interface FilesRead {
  read: FileRow[];
  fontsRead: boolean;
}

/** The most base64 the new files may hold, so that OK's command fits in one message. */
export const MOST = (64 << 20) - (1 << 16);
/** The extensions that make a new file a font, as the server takes them. */
const FONT = /.\.(woff2?|ttf|otf)$/i;

const was = ({ read }: FilesRead, name: string) => read.find((r) => r.name === name);

/** Whether another file of `size` bytes still fits beside the new ones. */
export function fits(rows: FileRow[], size: number): boolean {
  const used = rows.reduce((sum, r) => sum + (r.data_base64?.length ?? 0), 0);
  return size > 0 && used + Math.ceil(size / 3) * 4 <= MOST;
}

/** Whether unticking the box takes a file out. */
export function dropped(as: FilesRead, row: FileRow, embed: boolean): boolean {
  if (!as.fontsRead || embed || row.data_base64 !== undefined) return false;
  return (was(as, row.name)?.type ?? (FONT.test(row.name) ? 'font' : '')) === 'font';
}

/** Whether a file footprints hold is to leave the board. */
export function held(as: FilesRead, rows: FileRow[], embed: boolean): boolean {
  return as.read.some(
    (r) =>
      r.in_footprints &&
      !r.inherited &&
      !rows.some((row) => row.name === r.name && !dropped(as, row, embed)),
  );
}

/** What a chosen file's name meets in the list. */
export function conflict(
  as: FilesRead,
  rows: FileRow[],
  name: string,
  data_base64: string,
): 'none' | 'same' | 'inherited' | 'ask' {
  const there = rows.find((r) => r.name === name);
  if (!there) return 'none';
  if (was(as, name)?.inherited) return 'inherited';
  return there.data_base64 === data_base64 ? 'same' : 'ask';
}

/** The list with `file` in it, in place of one of its name. */
export function added(rows: FileRow[], file: FileRow): FileRow[] {
  return rows.some((r) => r.name === file.name)
    ? rows.map((r) => (r.name === file.name ? file : r))
    : [...rows, file];
}

/** The page's fields for the list `rows`. An unchanged list is the one that was read, so that
 * OK sends none. */
export function panelFields(
  as: FilesRead,
  rows: FileRow[],
  embed: boolean,
  deleteFromFootprints: boolean,
): PageFields {
  const unchanged =
    rows.length === as.read.length &&
    rows.every((r) => r.data_base64 === undefined && was(as, r.name) !== undefined);
  const files = unchanged
    ? as.read
    : rows.map(({ name, data_base64 }) =>
        data_base64 === undefined ? { name } : { name, data_base64 },
      );
  const fields: PageFields = { embed_fonts: embed, files };
  if (!deleteFromFootprints && held(as, rows, embed)) fields.delete_from_footprints = false;
  return fields;
}
