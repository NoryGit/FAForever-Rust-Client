// How often the open event is read again (#821): a map veto between two
// captains used to reach the other side only after a client restart.

import { describe, expect, it } from "vitest";
import type { MatchVeto } from "../../ipc/bindings";
import { match, team, tourney } from "./fixtures";
import { tourneyRefreshDelay } from "./useTourneyLiveRefresh";

const run = (over: Partial<MatchVeto> = {}): MatchVeto => ({
  remaining: ["m2", "m3"],
  banned: [{ map: "m1", by: "t1", game: null }],
  picks: [],
  sequence: [
    { action: "ban", team: "a" },
    { action: "ban", team: "b" },
    { action: "pick", team: "a" },
  ],
  stepIndex: 1,
  teamA: "t1",
  teamB: "t2",
  done: false,
  decider: null,
  ...over,
});

const event = (over: Parameters<typeof tourney>[0] = {}) => tourney({
  status: "running",
  veto: { enabled: true, mode: "upfront", teamA: "lowerA", revealBans: false },
  teams: [team({ id: "t1", captainId: "p1" }), team({ id: "t2", captainId: "p2" }), team({ id: "t3", captainId: "p3" })],
  matches: [match({ veto: run() })],
  ...over,
});
const viewer = (memberTeamId: string | null, organiser = false) => ({ ...tourney().viewer, memberTeamId, organiser });

describe("tourneyRefreshDelay", () => {
  it("reads a veto the reader takes part in as often as the draft", () => {
    expect(tourneyRefreshDelay(event({ viewer: viewer("t2") }))).toBe(5_000);
    expect(tourneyRefreshDelay(tourney({ status: "draft" }))).toBe(5_000);
  });

  it("reads it for an organiser as for a captain", () => {
    expect(tourneyRefreshDelay(event({ viewer: viewer(null, true) }))).toBe(5_000);
  });

  it("follows somebody else's veto more slowly", () => {
    expect(tourneyRefreshDelay(event({ viewer: viewer("t3") }))).toBe(30_000);
    expect(tourneyRefreshDelay(event({ viewer: viewer(null) }))).toBe(30_000);
  });

  it("does not poll once every veto is over, or before both sides are known", () => {
    expect(tourneyRefreshDelay(event({ viewer: viewer("t1"), matches: [match({ veto: run({ done: true }) })] }))).toBeNull();
    expect(tourneyRefreshDelay(event({ viewer: viewer("t1"), matches: [match({ veto: run(), status: "done" })] }))).toBeNull();
    expect(tourneyRefreshDelay(event({ viewer: viewer("t1"), matches: [match({ veto: run(), team2: null })] }))).toBeNull();
    expect(tourneyRefreshDelay(event({ viewer: viewer("t1"), veto: { ...event().veto, enabled: false } }))).toBeNull();
    expect(tourneyRefreshDelay(tourney({ status: "signup" }))).toBeNull();
    expect(tourneyRefreshDelay(null)).toBeNull();
  });
});
