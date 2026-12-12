import type { ReplayQuery } from "../ipc/bindings";
import { INITIAL_STATE } from "../ipc/initialState";

/**
 * The shared unfiltered, newest-first query, with an exact player match.
 *
 * Read from the generated initial state rather than written out here: the
 * slice's `vaultQuery` starts as `ReplayQuery::default()`, so a change to that
 * default reaches the search form with the next `pnpm run bindings`.
 */
export const EMPTY_REPLAY_QUERY: ReplayQuery = INITIAL_STATE.replays.vaultQuery;

/**
 * The bound that means "no bound", predating FAF itself.
 *
 * What unticking "Recent only" writes. It dates from when the backend floored a
 * narrowing search without `after` to the last few months, so "all of history"
 * had to be a date older than any replay. The backend adds no floor any more and
 * an empty `after` searches all of history too; this value stays because saved
 * searches carry it.
 */
export const ALL_TIME_AFTER = "2010-01-01";

/**
 * Whether an `after` value is a real "recent" bound.
 *
 * Three states hide in one string field: a date the user (or a preset) chose,
 * [`ALL_TIME_AFTER`] meaning "explicitly all of history", and empty meaning "no
 * bound in the query", which searches all of history as well. Only the first
 * is "Recent only".
 */
export function isRecentBound(after: string): boolean {
  return after !== "" && after !== ALL_TIME_AFTER;
}

/** The most slots a FAF lobby has. */
export const MAX_SLOT = 16;

/**
 * A typed slot number, or `null` for "any slot": blank, not a whole number,
 * or outside 1 to [`MAX_SLOT`]. Issue 791.
 */
export function parseSlot(value: string): number | null {
  const trimmed = value.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const slot = Number.parseInt(trimmed, 10);
  return slot >= 1 && slot <= MAX_SLOT ? slot : null;
}

/** A date `n` days ago as `YYYY-MM-DD`, the form the search inputs use. */
export function isoDaysAgo(days: number): string {
  return new Date(Date.now() - days * 86_400_000).toISOString().slice(0, 10);
}

/**
 * Personal, newest-first landing query; falls back to the public feed pre-auth.
 *
 * The date bound is explicit on purpose. The backend used to apply its own
 * six-month floor to a player search and silently hide everything older, which
 * looked like the vault having only five pages; it applies none now, so this
 * bound is what keeps the landing page to the recent past. One year, matching
 * the "Recent only"
 * toggle that controls it: the bound is visible in the form, and the toggle
 * turns it off.
 */
export function personalReplayQuery(player: string, after: string): ReplayQuery {
  return player
    ? { ...EMPTY_REPLAY_QUERY, player, exactPlayer: true, after }
    : { ...EMPTY_REPLAY_QUERY };
}

/**
 * The featured mod every co-op game runs.
 *
 * Here rather than beside the search form because the count below has to know
 * it: co-op is chosen from the *visible* game-mode control, and a filter the
 * reader can see is not one to warn them about.
 */
export const COOP_FEATURED_MOD = "coop";

/** Number of logical filters hidden by the replay search's compact view. */
export function advancedReplayFilterCount(query: ReplayQuery): number {
  return [
    // `exactPlayer` is not in here: it sits in the search bar next to "Recent
    // only", so it is neither hidden nor a surprise. Nor are the game mode,
    // the rating range or the date range, which are all in the row the reader
    // is looking at. Nor are duration, players in the game, map size and
    // review score, which moved up beside the rating into the search panel's
    // always-visible row of sliders.
    // The player's slot sits under More filters (#791).
    query.playerSlot != null,
    query.title.trim() !== "",
    query.host !== "",
    query.mapAuthor !== "",
    query.factions.length > 0,
    query.victoryConditions.length > 0,
    query.mapMinPlayers !== null || query.mapMaxPlayers !== null,
    query.rankedMapOnly,
    // The reader's tags, which arrive as the ids of the games carrying them.
    (query.replayIds ?? []).length > 0,
    // Not the game type (the featured mod) or the page size: both moved up
    // into the search panel's first row.
    query.onlyRanked,
  ].filter(Boolean).length;
}
