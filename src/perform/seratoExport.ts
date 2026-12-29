/**
 * Export Playlist for Serato (docs/perform/serato-format.md).
 *
 * The playlist menu lists each stick twice: as upstream's rekordbox export,
 * and with "(Serato)" after its name. The second carries the stick's path
 * behind a prefix, so the menus pass it on as any other target.
 *
 * Used by: `App.tsx`.
 */
import { exportPlaylistToSerato } from "@/ipc/perform";
import type { MenuTarget } from "@/lib/contextMenus";

const PREFIX = "serato:";

export function withSerato(sticks: readonly MenuTarget[]): MenuTarget[] {
  return sticks.flatMap((stick) => [stick, { id: `${PREFIX}${stick.id}`, name: `${stick.name} (Serato)` }]);
}

export function isSeratoTarget(target: string): boolean {
  return target.startsWith(PREFIX);
}

/** The path of the stick a menu target names, whichever export it is for. */
export function stickOf(target: string): string {
  return isSeratoTarget(target) ? target.slice(PREFIX.length) : target;
}

export const exportToSerato = exportPlaylistToSerato;
