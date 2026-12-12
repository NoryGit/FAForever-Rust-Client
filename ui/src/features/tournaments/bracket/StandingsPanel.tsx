// Where everyone finished, or stands right now.
//
// Three tables behind one heading, because a reader wants the same thing from
// all of them and the format is not their concern: Swiss is a record, an
// elimination bracket is a depth, an import is a placing somebody else decided.
// Which one applies is `standingsKind`, and the columns follow from it.
//
// The rows come from `shared/rules/tourneyRules`, which is a twin of
// `Tourney::standings` pinned by the conformance harness. The service sends no
// table at all: the website works one out in the browser and so do we, so the
// only thing keeping the three honest is that pin.
import { memo } from "react";

import { Icon } from "../../../design-system/Icon";

import type { PlayerSummary, Tourney, TourneyTeam } from "../../../ipc/bindings";
import type { Standing, StandingsKind } from "../../../shared/rules/tourneyRules";
import { swissDivisionEvent, swissDivisions, tiebreakText } from "./swissPresentation";
import { divisionLabel } from "./bracketPresentation";
import type { MessageKey } from "../../../i18n";
import { useTranslation } from "../../../i18n/useTranslation";
import { EntrantName } from "../EntrantName";
import { useTourneyDisplay } from "../display";
import { BRACKET_LABELS } from "../tourneyPresentation";
import { profileOf, standings, standingsKind, teamMembers } from "../../../shared/rules/tourneyRules";

const OUTCOME_LABELS: Record<
  "champion" | "stillIn" | "lostFinal" | "wonThirdPlace" | "lostThirdPlace" | "placed",
  MessageKey
> = {
  champion: "tournaments.standings.champion",
  stillIn: "tournaments.standings.stillIn",
  lostFinal: "tournaments.standings.lostFinal",
  wonThirdPlace: "tournaments.standings.wonThirdPlace",
  lostThirdPlace: "tournaments.standings.lostThirdPlace",
  placed: "tournaments.standings.placed",
};

interface StandingsPanelProps {
  event: Tourney;
  profiles: PlayerSummary[];
}

/**
 * An import's own tables: one per group, then its final placings. Shown instead
 * of anything worked out here, as the website does, because they are the
 * source's record and the matches behind them never came over.
 */
function ImportedTables({ event }: { event: Tourney }) {
  const { t } = useTranslation();
  return (
    <div className="tournament-standings-layout">
      {event.importedGroups.map((group) => (
        <section className="tournament-panel tournament-standings-panel" key={group.name}>
          <h4>{group.name}</h4>
          <div className="tournament-standings">
            <table aria-label={group.name}>
              <thead>
                <tr>
                  <th scope="col" className="tournament-standings-place">{t("tournaments.standings.place")}</th>
                  <th scope="col">{t("tournaments.standings.player")}</th>
                  <th scope="col" className="tournament-standings-number">{t("tournaments.standings.winLoss")}</th>
                  <th scope="col" className="tournament-standings-number">{t("tournaments.standings.games")}</th>
                </tr>
              </thead>
              <tbody>
                {group.rows.map((row, index) => (
                  <tr key={`${row.name}-${index}`}>
                    <td className="mono muted">{index + 1}</td>
                    <th scope="row">{row.name}</th>
                    <td className="tournament-standings-number">
                      {row.wins}
                      {"–"}
                      {row.losses}
                    </td>
                    <td className="tournament-standings-number">
                      {row.gamesWon}
                      {"–"}
                      {row.gamesLost}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      ))}
      {event.importedStandings.length > 0 && (
        <section className="tournament-panel tournament-standings-panel">
          <h4>{t("tournaments.standings.finalPlacings")}</h4>
          <ol className="tournament-placings">
            {event.importedStandings.map((placing, index) => (
              <li
                key={`${placing.name}-${index}`}
                className={placing.rank <= 3 ? `rank-${placing.rank}` : undefined}
              >
                <span className="mono">{placing.rank}</span>
                <span>{placing.name}</span>
              </li>
            ))}
          </ol>
          <p className="muted">{t("tournaments.standings.placingsNote")}</p>
        </section>
      )}
    </div>
  );
}

/** Memoised: it ranks every entrant on each draw, and the pane above redraws often. */
export const StandingsPanel = memo(function StandingsPanel({ event, profiles }: StandingsPanelProps) {
  const { t } = useTranslation();
  const display = useTourneyDisplay();
  const kind = standingsKind(event);
  const rows = standings(event);

  // The whole table would give every result away at once.
  if (display.streamer) {
    return <p className="muted">{t("tournaments.display.standingsHidden")}</p>;
  }

  if (event.imported && (event.importedGroups.length > 0 || event.importedStandings.length > 0)) {
    return <ImportedTables event={event} />;
  }

  if (kind === "none" || rows.length === 0) {
    return <p className="muted">{t("tournaments.standings.none")}</p>;
  }

  if (kind !== "swiss") {
    return (
      <div className="tournament-standings-layout">
        <section className="tournament-panel tournament-standings-panel">
          <StandingsTable event={event} profiles={profiles} kind={kind} rows={rows} />
        </section>
      </div>
    );
  }

  // A Swiss in divisions (#773): a table per division, the top one first,
  // each placed from 1 and with its own champion, as the website shows them.
  const divisions = swissDivisions(event);
  if (divisions.length > 0) {
    const withCuts = event.swissCuts.wins > 0 || event.swissCuts.losses > 0;
    const wideTables = withCuts || event.swissTiebreak === "beaten";
    return (
      <div className={wideTables ? "tournament-standings-layout" : "tournament-standings-layout is-split"}>
        {event.swissTiebreak === "beaten" && <p className="muted">{tiebreakText(event, t)}</p>}
        {divisions.map((division) => {
          const own = swissDivisionEvent(event, division);
          const ownRows = standings(own);
          if (ownRows.length === 0) return null;
          const label = divisionLabel(division, t);
          return (
            <section className="tournament-panel tournament-standings-panel" key={division}>
              <h4>{label}</h4>
              <StandingsTable
                event={own}
                profiles={profiles}
                kind={kind}
                rows={ownRows}
                label={label}
                withStatus={withCuts}
              />
            </section>
          );
        })}
      </div>
    );
  }

  // A Swiss with playoffs: the playoffs decide the places, so their table
  // comes first, worked out like any elimination bracket's from the playoff
  // matches and field. The Swiss table below is how everyone got there.
  const playoffs = event.playoffs;
  const field = playoffs !== null && playoffs.built ? playoffs.field : [];
  const playoffEvent: Tourney | null =
    field.length > 0
      ? {
          ...event,
          bracketKind: playoffs?.double === true ? "double" : "single",
          teams: event.teams.filter((team) => field.includes(team.id)),
          matches: event.matches.filter((entry) => entry.bracket !== "swiss"),
        }
      : null;
  const playoffRows = playoffEvent === null ? [] : standings(playoffEvent);
  const cuts = event.swissCuts;
  const withCuts = cuts.wins > 0 || cuts.losses > 0;
  const cutTo = playoffs?.cutTo ?? event.stageTwoPlan?.cutTo ?? 0;
  const cutLabel =
    cuts.wins > 0 && cuts.losses > 0
      ? t("tournaments.swiss.cutBoth", { wins: cuts.wins, losses: cuts.losses })
      : cuts.wins > 0
        ? t("tournaments.swiss.cutWins", { wins: cuts.wins })
        : t("tournaments.swiss.cutLosses", { losses: cuts.losses });
  const note = [withCuts ? cutLabel : "", cutTo > 0 ? t("tournaments.standings.throughToPlayoffs", { count: cutTo }) : ""]
    .filter((part) => part !== "")
    .join(" · ");

  return (
    <div className="tournament-standings-layout">
      {playoffEvent !== null && playoffRows.length > 0 && (
        <section className="tournament-panel tournament-standings-panel">
          <h4>{t("tournaments.standings.playoffTitle")}</h4>
          <StandingsTable
            event={playoffEvent}
            profiles={profiles}
            kind={standingsKind(playoffEvent)}
            rows={playoffRows}
            label={t("tournaments.standings.playoffTitle")}
          />
        </section>
      )}
      <section className="tournament-panel tournament-standings-panel">
        {playoffEvent !== null && <h4>{t("tournaments.standings.swissTitle")}</h4>}
        {note !== "" && <p className="muted">{note}</p>}
        {event.swissTiebreak === "beaten" && <p className="muted">{tiebreakText(event, t)}</p>}
        <StandingsTable
          event={event}
          profiles={profiles}
          kind={kind}
          rows={rows}
          label={playoffEvent !== null ? t("tournaments.standings.swissTitle") : undefined}
          withStatus={withCuts}
        />
      </section>
    </div>
  );
});

interface StandingsTableProps {
  event: Tourney;
  profiles: PlayerSummary[];
  kind: StandingsKind;
  rows: Standing[];
  label?: string;
  /** A Swiss stage with record cuts says what each record means. */
  withStatus?: boolean;
}

function StandingsTable({ event, profiles, kind, rows, label, withStatus: withCutStatus = false }: StandingsTableProps) {
  const { t } = useTranslation();
  const cuts = event.swissCuts;
  // A team an organiser withdrew from the Swiss (#820) keeps its row and
  // record, and says why it plays no more rounds.
  const withdrawnAfter = (teamId: string) => event.teams.find((team) => team.id === teamId)?.withdrawnAfter ?? null;
  const withStatus = withCutStatus || (kind === "swiss" && rows.some((row) => withdrawnAfter(row.teamId) !== null));
  const statusOf = (row: Standing) => {
    const withdrawn = withdrawnAfter(row.teamId);
    if (withdrawn !== null) {
      return <span className="tournament-badge">{t("tournaments.standings.withdrawn", { round: withdrawn })}</span>;
    }
    if (cuts.wins > 0 && row.wins >= cuts.wins) {
      return <span className="tournament-badge is-ok">{t("tournaments.standings.qualified")}</span>;
    }
    if (cuts.losses > 0 && row.losses >= cuts.losses) {
      return <span className="tournament-badge">{t("tournaments.standings.eliminated")}</span>;
    }
    const need = [
      cuts.wins > 0 ? t("tournaments.standings.moreWins", { count: cuts.wins - row.wins }) : "",
      cuts.losses > 0 ? t("tournaments.standings.lossesLeft", { count: cuts.losses - row.losses }) : "",
    ].filter((part) => part !== "");
    return <span className="muted">{need.join(" · ")}</span>;
  };

  const teamOf = (teamId: string): TourneyTeam | undefined =>
    event.teams.find((team) => team.id === teamId);

  /* A solo event's "team" is one person, so it is shown as the person: the
     bracket already does this, and a table that said "Ada's team" beside a
     bracket that said "Ada" would read as two different entrants. */
  const nameOf = (teamId: string) => {
    const team = teamOf(teamId);
    if (team === undefined) return teamId;
    if (event.teamSize === 1) {
      const only = teamMembers(event, team)[0];
      if (only !== undefined) {
        const profile = profileOf(profiles, only);
        return <EntrantName name={only.name} fafId={only.fafId} profile={profile} />;
      }
    }
    const named = team.name.trim();
    return named === "" ? teamId : named;
  };

  const showBeaten = kind === "swiss" && rows.some((row) => row.beaten !== null);

  const resultOf = (row: (typeof rows)[number]) => {
    if (typeof row.outcome === "object") {
      return t("tournaments.standings.outIn", {
        round: t(BRACKET_LABELS[row.outcome.outIn.bracket]),
        number: row.outcome.outIn.round,
      });
    }
    if (row.outcome === "swiss") return "";
    return t(OUTCOME_LABELS[row.outcome]);
  };

  return (
    <div className="tournament-standings">
      <table aria-label={label ?? t("tournaments.section.standings")}>
        <thead>
          <tr>
            <th scope="col" className="tournament-standings-place">{t("tournaments.standings.place")}</th>
            <th scope="col">
              {t(event.teamSize === 1 ? "tournaments.standings.player" : "tournaments.standings.team")}
            </th>
            {kind === "swiss" && (
              <>
                <th scope="col" className="tournament-standings-number">{t("tournaments.standings.wins")}</th>
                <th scope="col" className="tournament-standings-number">{t("tournaments.standings.losses")}</th>
                <th scope="col" className="tournament-standings-number">{t("tournaments.standings.gameDiff")}</th>
                {/* Only where the event breaks ties this way, so the order the
                    server sends can be checked against the number behind it. */}
                {showBeaten && (
                  <th scope="col" className="tournament-standings-number" title={t("tournaments.standings.beatenHint")}>
                    {t("tournaments.standings.beaten")}
                  </th>
                )}
              </>
            )}
            {/* A points table carries its total in the same field a Swiss table
                keeps wins in, so only the heading differs. */}
            {kind === "points" && <th scope="col" className="tournament-standings-number">{t("tournaments.standings.points")}</th>}
            {kind !== "swiss" && kind !== "points" && (
              <th scope="col">{t("tournaments.standings.result")}</th>
            )}
            {withStatus && <th scope="col">{t("tournaments.standings.status")}</th>}
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr
              key={row.teamId}
              /* Only the podium is marked, and only once the place is real: a
                 leader mid-event has no place yet and must not look like one. */
              className={row.place !== null && row.place <= 3 ? `rank-${row.place}` : undefined}
            >
              <td>
                <span className="tournament-standings-rank">{row.place ?? t("tournaments.standings.unplaced")}</span>
              </td>
              <th scope="row">
                <span className="tournament-standings-name">
                  {nameOf(row.teamId)}
                  {row.outcome === "champion" && (
                    <Icon
                      name="trophy"
                      size={14}
                      role="img"
                      aria-hidden={kind !== "swiss"}
                      aria-label={t("tournaments.standings.champion")}
                    />
                  )}
                </span>
              </th>
              {kind === "swiss" && (
                <>
                  <td className="tournament-standings-number">{row.wins}</td>
                  <td className="tournament-standings-number">{row.losses}</td>
                  <td className="tournament-standings-number" data-diff={Math.sign(row.gameDiff)}>
                    {row.gameDiff > 0 ? "+" : ""}
                    {row.gameDiff}
                  </td>
                  {showBeaten && <td className="tournament-standings-number">{row.beaten ?? 0}</td>}
                </>
              )}
              {kind === "points" && <td className="tournament-standings-number">{row.wins}</td>}
              {kind !== "swiss" && kind !== "points" && (
                <td className="muted">{resultOf(row)}</td>
              )}
              {withStatus && <td>{statusOf(row)}</td>}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
