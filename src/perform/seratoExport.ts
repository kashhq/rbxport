/**
 * Exports for Serato (docs/perform/serato-format.md).
 *
 * The export menus list each stick three times: as upstream's rekordbox export,
 * for Serato, and for both. The last two carry the stick's path behind a
 * prefix, so the menus pass them on as any other target.
 *
 * Used by: `App.tsx`.
 */
import type { Backend, ExportReport } from "@/ipc/types";
import { exportSummary } from "@/lib/exportSummary";
import type { MenuTarget } from "@/lib/contextMenus";

type Translate = (text: string, values?: Readonly<Record<string, string | number>>) => string;
type Format = "rekordbox" | "serato";

const SERATO = "serato:";
const BOTH = "both:";

const named = (stick: string, format: string): string => `${stick} (${format === "serato" ? "Serato" : format})`;

export function withSerato(sticks: readonly MenuTarget[]): MenuTarget[] {
  return sticks.flatMap((stick) => [
    { ...stick, name: named(stick.name, "rekordbox") },
    { id: `${SERATO}${stick.id}`, name: named(stick.name, "Serato") },
    { id: `${BOTH}${stick.id}`, name: named(stick.name, "rekordbox + Serato") },
  ]);
}

/** The path of the stick a menu target names, whichever export it is for. */
export function stickOf(target: string): string {
  const prefix = [SERATO, BOTH].find((each) => target.startsWith(each)) ?? "";
  return target.slice(prefix.length);
}

/**
 * What a target writes, in order. Serato goes first: it refuses while Serato is
 * open, and then nothing has been written yet.
 */
export function formatsOf(target: string): readonly Format[] {
  if (target.startsWith(BOTH)) return ["serato", "rekordbox"];
  return target.startsWith(SERATO) ? ["serato"] : ["rekordbox"];
}

/** Whether a target's export goes through upstream's, and so its review of the stick. */
export function writesRekordbox(target: string): boolean {
  return formatsOf(target).includes("rekordbox");
}

/** Asks before an export that puts the music on the stick twice. "No" ends it as a stopped export does. */
export async function agreeToBoth(target: string, device: string, backend: Pick<Backend, "confirm">, t: Translate): Promise<void> {
  if (!target.startsWith(BOTH)) return;
  const message = t("The music will be on {device} twice, once for rekordbox and once for Serato. This takes about twice the space and longer to write.", { device });
  if (await backend.confirm(message, { yes: t("OK"), no: t("Cancel") })) return;
  throw Object.assign(new Error("Export stopped."), { kind: "cancelled" });
}

export interface ExportStep<T> {
  item: T;
  /** Writes `item`: with `rekordbox`, or for Serato. */
  run: (rekordbox: () => Promise<ExportReport>) => Promise<ExportReport>;
  /** What to say once it is written. With both formats, the first keeps its own summary beside the second's. */
  say: (written: ExportReport) => string;
}

const isStop = (e: unknown): boolean =>
  (typeof e === "object" && e !== null && "kind" in e && e.kind === "cancelled") || (e instanceof Error && e.message === "Export stopped.");

/** `items` in each format of `target`, one format after the other. */
export function exportSteps<T>(target: string, device: string, items: readonly T[], serato: (item: T, stick: string) => Promise<ExportReport>, t: Translate): ExportStep<T>[] {
  const formats = formatsOf(target);
  const said = new Map<Format, string>();
  return formats.flatMap((format) => items.map((item) => ({
    item,
    run: async (rekordbox) => {
      if (format === "serato") return serato(item, stickOf(target));
      try {
        return await rekordbox();
      } catch (e) {
        if (!said.has("serato") || isStop(e)) throw e;
        const reason = e instanceof Error ? e.message : "That export could not be written.";
        throw new Error(t("The Serato export is done, but the rekordbox one was not finished: {reason}", { reason }), { cause: e });
      }
    },
    say: (written) => {
      said.set(format, exportSummary(formats.length > 1 ? named(device, format) : device, written, t));
      return [...said.values()].join(" ");
    },
  } satisfies ExportStep<T>)));
}

export { exportPlaylistToSerato, exportTracksToSerato } from "@/ipc/perform";
