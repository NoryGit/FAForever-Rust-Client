// How a tournament's typed facts read on screen.
//
// Pure functions rather than fields on the state: every one of these is derived
// from something the state already carries, and adding a rendered string per
// tournament would grow the payload to say what the client can work out.
//
// Presentation only. The rules the panes *gate* on are twins of
// `faf_domain::state::tourney` and live in `shared/rules/tourneyRules.ts`, where the
// conformance harness can pin them: `store/` may not import from `features/`,
// so a twin left here would be a twin nothing can hold.

import { t, type MessageKey } from "../../i18n";
import type {
  BracketKind,
  BracketSide,
  Formation,
  InviteStatus,
  Prize,
  RatingKind,
  Tourney,
  TourneyMatch,
  TourneyPlayer,
  TourneyStatus,
} from "../../ipc/bindings";
import { thirdPlaceOn } from "../../shared/rules/tourneyRules";
import { clientIntlTag, formatDate, formatDateTime } from "../../shared/format/dates";

export const STATUS_LABELS: Record<TourneyStatus, MessageKey> = {
  draft: "tournaments.status.draft",
  signup: "tournaments.status.signup",
  drafted: "tournaments.status.drafted",
  running: "tournaments.status.running",
  finished: "tournaments.status.finished",
  unknown: "tournaments.status.unknown",
};

/**
 * How an outstanding invitation reads.
 *
 * A record rather than a key built from `invite.status`: a template literal has
 * to be asserted past the `MessageKey` union, and that assertion is what would
 * hide a missing translation until an organiser saw the raw key on screen.
 */
export const INVITE_STATUS_LABELS: Record<InviteStatus, MessageKey> = {
  pending: "tournaments.admin.invite.pending",
  accepted: "tournaments.admin.invite.accepted",
  declined: "tournaments.admin.invite.declined",
};

export const BRACKET_LABELS: Record<BracketSide, MessageKey> = {
  winners: "tournaments.bracket.winners",
  losers: "tournaments.bracket.losers",
  grandFinal: "tournaments.bracket.grandFinal",
  thirdPlace: "tournaments.bracket.thirdPlace",
  swiss: "tournaments.bracket.swiss",
  freeForAll: "tournaments.bracket.freeForAll",
  decider: "tournaments.bracket.decider",
  qualifierWinners: "tournaments.bracket.qualifierWinners",
  qualifierLosers: "tournaments.bracket.qualifierLosers",
};

/**
 * A Unix-seconds timestamp as a readable local date and time, or a fallback.
 *
 * In the client's language, like every other date in the app: this was
 * `en-US` whatever the player had picked (issue 473).
 */
export function formatMoment(seconds: number | null, fallback: string): string {
  if (seconds === null) return fallback;
  return formatDateTime(seconds * 1000, fallback);
}

/** Just the day, for a signup deadline where the hour is noise. */
export function formatDay(seconds: number | null, fallback: string): string {
  if (seconds === null) return fallback;
  return formatDate(seconds * 1000, fallback, { dateStyle: "medium" });
}

/**
 * The team size as players call it: `1v1`, `2v2`, or `FFA`.
 *
 * A free-for-all has no two sides, so a `6v6` there would be a lie about the
 * format rather than a shorthand for it.
 */
export function formatOf(event: Tourney): string {
  if (event.competition === "freeForAll") return t("tournaments.format.freeForAll");
  return `${event.teamSize}v${event.teamSize}`;
}

/**
 * The team the signed-in account plays for, if it has one.
 *
 * Read from the viewer block the server sends rather than matched on FAF id:
 * the server authorises every write against that same answer.
 */
export function myTeamId(event: Tourney): string | null {
  return event.viewer.memberTeamId;
}

/** Whether this account is one of the two sides of a match. */
export function isMyMatch(event: Tourney, entry: TourneyMatch): boolean {
  const mine = myTeamId(event);
  if (mine === null) return false;
  return entry.team1 === mine || entry.team2 === mine;
}

/**
 * The rating gate as one line, or empty when the organiser set none.
 *
 * Worth showing before entering rather than after: the server refuses a signup
 * below the minimum, and finding that out by being refused is a bad way to
 * learn the tournament was never for you.
 */
export function ratingGateOf(
  event: Tourney,
  t: (key: MessageKey, values?: Record<string, string | number>) => string,
): string {
  const { min, max } = event.rating;
  if (min !== null && max !== null) return t("tournaments.overview.ratingBetween", { min, max });
  if (min !== null) return t("tournaments.overview.ratingFrom", { min });
  if (max !== null) return t("tournaments.overview.ratingUpTo", { max });
  return "";
}

/**
 * Entrants in the order the website ranks them: by the rating this tournament
 * seeds on, highest first, with the unrated at the bottom.
 *
 * Presentation, and deliberately not a twin: nothing in `faf_domain` orders
 * entrants, because nothing in the client *decides* anything from this order.
 * It is the row position that the `#` column shows and nothing else.
 *
 * The sort is stable, so entrants on the same rating stay in the order the
 * service listed them, which is the order they signed up in.
 */
export function rankedEntrants(players: TourneyPlayer[]): TourneyPlayer[] {
  return [...players].sort((left, right) => {
    if (left.rating === null && right.rating === null) return 0;
    // Unrated last, whichever way round the pair arrives.
    if (left.rating === null) return 1;
    if (right.rating === null) return -1;
    return right.rating - left.rating;
  });
}

/**
 * How a tournament's rows are grouped in the list.
 *
 * The same four the website uses, and for the same reason: an unfiltered list
 * of every tournament FAF has ever run is a scroll with the useful part at the
 * top and no way to tell where it ends. `past` holds the finished and the
 * abandoned, and it is the one that folds away.
 */
export type ListGroup = "proposals" | "myDrafts" | "drafts" | "upcoming" | "ongoing" | "past";

/** Which group a tournament belongs in. One group each, checked in order. */
export function groupOf(event: Tourney): ListGroup {
  // Proposals this account may take over or decline (#569), apart from the
  // drafts, as the website's "Proposals waiting for a TD".
  if (!event.published && event.proposal?.state === "proposed" && event.proposal.canDecide) return "proposals";
  // The website's two (issue 610): "My drafts", the ones this account
  // organises or proposed, and "Drafts", everybody else's, which a director or
  // a site admin sees without any right to them.
  if (!event.published) return event.canManage || event.proposal?.mine ? "myDrafts" : "drafts";
  // Abandoned outranks the status: the event still says `signup` or `running`,
  // and it is neither. It is over, and it belongs with the things that are.
  if (event.abandoned || event.status === "finished") return "past";
  if (event.status === "signup") return "upcoming";
  return "ongoing";
}

/**
 * The list, split into its groups, each in the order that group is read in.
 *
 * Upcoming and ongoing keep the service's own order, which already puts the
 * soonest event first. The past is re-sorted here because this group is not a
 * status: an abandoned event keeps saying `signup` and can still carry a date
 * in the future, so the service filed it among the things ahead of us and only
 * this grouping knows better.
 */
export function groupedEvents(events: Tourney[]): Record<ListGroup, Tourney[]> {
  const groups: Record<ListGroup, Tourney[]> = {
    proposals: [],
    myDrafts: [],
    drafts: [],
    upcoming: [],
    ongoing: [],
    past: [],
  };
  for (const event of events) groups[groupOf(event)].push(event);
  // The one closest to going back first.
  groups.proposals.sort((left, right) => (left.proposal?.until ?? 0) - (right.proposal?.until ?? 0));
  groups.past.sort((left, right) => (right.eventDate ?? 0) - (left.eventDate ?? 0));
  return groups;
}

/**
 * How long until an instant, as `2d 3h 40m`, or null once it passes.
 *
 * The website's own shape, down to dropping the hours when there is no day and
 * always keeping the minutes: a countdown that says "in 2 days" tells nobody
 * whether to wait for it. The units are the client's duration messages, one per
 * shape, so a Russian list reads `3 ч 40 мин` rather than English letters
 * (issue 473).
 */
export function countdownTo(seconds: number | null, now: number): string | null {
  if (seconds === null) return null;
  const left = seconds - now;
  if (left <= 0) return null;
  const days = Math.floor(left / 86_400);
  const hours = Math.floor((left % 86_400) / 3_600);
  const minutes = Math.floor((left % 3_600) / 60);
  if (days > 0) return t("duration.daysHoursMinutes", { days, hours, minutes });
  if (hours > 0) return t("duration.hoursMinutes", { hours, minutes });
  return t("duration.minutes", { minutes });
}

/**
 * The headline cash prize, as the website writes it.
 *
 * Twin of its `formatPrize`, down to where the symbol sits: rubles put it
 * after the number, the other two before. Held in cents, so a round amount
 * prints without decimals and an odd one keeps both. The number itself is
 * grouped in the client's language, so `1,500` is `1.500` in German.
 */
export function formatPrize(prize: Prize | null): string {
  if (prize === null) return "";
  const units = prize.amountCents / 100;
  const number = units.toLocaleString(clientIntlTag(), { maximumFractionDigits: 2 });
  const symbol = { usd: "$", eur: "\u20ac", rub: "\u20bd" }[prize.currency];
  return prize.currency === "rub" ? `${number} ${symbol}` : `${symbol}${number}`;
}

/**
 * What kind of event this is, in one line: the website's `typeLine`.
 *
 * An import says where it came from instead of describing a format, because
 * Challonge never told the service the team size and inventing one would put a
 * confident lie at the top of the page.
 */
export function typeLine(
  event: Tourney,
  t: (key: MessageKey, values?: Record<string, string | number>) => string,
): string {
  if (event.imported) {
    // What the source called its format, and whether only its table came over:
    // the two facts an import does carry.
    const parts = [t("tournaments.overview.imported")];
    if (event.importedType.trim() !== "") parts.push(event.importedType.trim());
    if (event.standingsOnly) parts.push(t("tournaments.overview.resultsOnly"));
    return parts.join(" · ");
  }

  const cap =
    event.maxTeams > 0
      ? ` \u00b7 ${t("tournaments.overview.capMax", { count: event.maxTeams })}`
      : "";

  if (event.competition === "freeForAll" && event.ffa !== null) {
    const size =
      event.teamSize === 1
        ? t("tournaments.overview.ffaSolo")
        : t("tournaments.overview.ffaTeams", { size: event.teamSize });
    const mode = t(
      event.ffa.mode === "points"
        ? "tournaments.overview.ffaPoints"
        : "tournaments.overview.ffaKnockout",
    );
    return `${mode} \u00b7 ${size} \u00b7 ${t("tournaments.overview.ffaPerLobby", {
      count: event.ffa.perMatch,
    })}${cap}`;
  }

  const bracket = t(BRACKET_KIND_LABELS[event.bracketKind]);
  const shape =
    event.teamSize === 1
      ? "1v1"
      : `${event.teamSize}v${event.teamSize} \u00b7 ${t(FORMATION_LABELS[event.formation])}`;
  return `${shape} \u00b7 ${bracket}${cap}`;
}

export const BRACKET_KIND_LABELS: Record<BracketKind, MessageKey> = {
  single: "tournaments.overview.singleElim",
  double: "tournaments.overview.doubleElim",
  swiss: "tournaments.overview.swiss",
};

/** Which FAF rating an event seeds and gates on, as players name it. */
export const RATING_KIND_LABELS: Record<RatingKind, MessageKey> = {
  global: "tournaments.rating.global",
  ladder1v1: "tournaments.rating.ladder",
  team2v2: "tournaments.rating.team2v2",
  team3v3: "tournaments.rating.team3v3",
  team4v4: "tournaments.rating.team4v4",
  combined: "tournaments.rating.combined",
  none: "tournaments.rating.none",
};

export const FORMATION_LABELS: Record<Formation, MessageKey> = {
  solo: "tournaments.overview.formationSolo",
  open: "tournaments.overview.formationOpen",
  draft: "tournaments.overview.formationDraft",
};

/**
 * How long the matches are: the website's `planSummary`.
 *
 * Empty when the event has no plan, which is what a free-for-all and an import
 * both are. The per-round overrides the website can also show are not read
 * here, because the client cannot set them either.
 */
export function planSummary(
  event: Tourney,
  t: (key: MessageKey, values?: Record<string, string | number>) => string,
): string {
  if (event.competition === "freeForAll" && event.ffa !== null) {
    const ffa = event.ffa;
    if (ffa.mode === "points") {
      const parts = [t("tournaments.overview.ffaRounds", { count: ffa.rounds })];
      if (ffa.cutTo > 0) parts.push(t("tournaments.overview.ffaCut", { count: ffa.cutTo }));
      parts.push(
        ffa.finalSize > 0
          ? t("tournaments.overview.ffaFinal", { count: ffa.finalSize })
          : t("tournaments.overview.ffaHighest"),
      );
      return parts.join(" \u00b7 ");
    }
    return t("tournaments.overview.ffaAdvance", { count: ffa.advance });
  }

  const plan = event.plan;
  if (plan === null) return "";
  if (plan.type === "single") {
    const line = t("tournaments.overview.planSingle", {
      early: plan.payload.early,
      semi: plan.payload.semi,
      final: plan.payload.finalBo,
    });
    return thirdPlaceOn(event) ? `${line} · ${t("tournaments.bracket.thirdPlace")}` : line;
  }
  if (plan.type === "double") {
    const line = t("tournaments.overview.planDouble", {
      wb: plan.payload.wb,
      wbFinal: plan.payload.wbFinal,
      lb: plan.payload.lb,
      lbFinal: plan.payload.lbFinal,
      gf: plan.payload.gf,
    });
    return plan.payload.lbHandicap
      ? `${line} \u00b7 ${t("tournaments.overview.planHandicap")}`
      : line;
  }
  const parts = [
    t("tournaments.overview.planSwiss", { bo: plan.payload.bestOf }),
    plan.payload.finalMatch
      ? t("tournaments.overview.planSwissFinal", { bo: plan.payload.finalBestOf })
      : t("tournaments.overview.planSwissNoFinal"),
  ];
  if (plan.payload.fast) parts.push(t("tournaments.overview.planSwissFast"));
  return parts.join(" \u00b7 ");
}

/**
 * The rating clamp spelled out, or empty where there is none.
 *
 * The range and the team cap are the hero's, in one line over every section;
 * the clamp is the one rule that needs a sentence: an entrant refused for
 * being too strong and one silently counted as weaker are very different
 * things to be told about beforehand.
 */
export function ratingClampLine(
  event: Tourney,
  t: (key: MessageKey, values?: Record<string, string | number>) => string,
): string {
  const { cap } = event.rating;
  return cap === null ? "" : t("tournaments.overview.ratingClamp", { cap });
}
