import { useRef } from "react";
import type { Tourney } from "../../ipc/bindings";
import { ipc } from "../../ipc/client";
import { useForegroundInterval } from "../../shared/hooks/useForegroundInterval";
import { hasVeto, vetoSettled } from "./bracket/vetoPresentation";
import { settle } from "./tourneyCommands";

/** A turn the reader is waiting on: the other captain's pick, the next draft step. */
const TURN_MS = 5_000;
/** A veto somebody else is running, which a spectator may be following. */
const WATCH_MS = 30_000;

/**
 * How often the open event is read again, or `null` for not at all.
 *
 * The service has no push stream, so whatever another person does reaches
 * this client only by reading the event again. The captains' draft always
 * was; a map veto was not, and a captain saw the other side's ban or pick
 * only after restarting the client (#821). A veto the reader takes part in,
 * or runs as an organiser, is read as often as the draft; one between two
 * other teams more slowly.
 */
export function tourneyRefreshDelay(event: Tourney | null): number | null {
  if (event === null) return null;
  if (event.status === "draft") return TURN_MS;
  // Both sides known: a later round's veto exists before anybody can act on it.
  const running = event.matches.filter((entry) =>
    entry.team1 !== null && entry.team2 !== null && hasVeto(event, entry) && !vetoSettled(event, entry));
  if (running.length === 0) return null;
  const team = event.viewer.memberTeamId;
  const involved = event.viewer.organiser
    || (team !== null && running.some((entry) => entry.team1 === team || entry.team2 === team));
  return involved ? TURN_MS : WATCH_MS;
}

/** Keep the open event current while somebody else can change it under the reader. */
export function useTourneyLiveRefresh(event: Tourney | null) {
  const inFlight = useRef(new Set<string>());
  const delay = tourneyRefreshDelay(event);
  const tournamentId = event?.id ?? null;
  useForegroundInterval(() => {
    if (tournamentId === null || inFlight.current.has(tournamentId)) return;
    const requests = inFlight.current;
    requests.add(tournamentId);
    ipc.run(settle({ type: "refreshDetail", payload: { tournamentId } })
      .finally(() => requests.delete(tournamentId)));
  }, delay ?? TURN_MS, delay !== null, true);
}
