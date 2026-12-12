// Replay vault search form.
//
// The union of both reference clients' vault searches, which overlap but don't
// match:
//
//   Python (`_replayswidget.prepareFilters`)  player (+exact toggle), map,
//     leaderboard, featured mod, min rating, date range, result count,
//     "hide unranked"
//   Java (`OnlineReplayVaultController`)      the above plus map author, game
//     title, replay id, host, faction, victory condition, map slots/size,
//     ranked-map-only, rating/duration/review-score *range sliders*,
//     multi-select mod and leaderboard filters, a sortable-property picker,
//     and the Own/Newest/Highest-rated show-room presets
//
// The ranges are sliders rather than number boxes because that is what the
// Java client uses (ControlsFX `RangeSlider`) and because the useful bounds
// aren't obvious from an empty field; a slider shows you that ratings run to
// 4000 and that games are usually under an hour.
//
// The form is local state; only pressing Search (or Enter, paging, or the sort
// direction toggle) sends a query to the backend. A text box that dispatched
// IPC on every keystroke would hammer the API, and the reference clients are
// explicit that unbounded vault queries are expensive. What the backend
// *executed* lives in `state.replays.vaultQuery`, so the results and their
// description can't drift.

import { useEffect, useMemo, useRef, useState } from "react";
import type { RatingLeaderboard, ReplayQuery, ReplaySortField } from "../../../ipc/bindings";
import { Button } from "../../../design-system/Button";
import { Icon } from "../../../design-system/Icon";
import { RangeSlider } from "../../../design-system/RangeSlider";
import {
  advancedReplayFilterCount,
  ALL_TIME_AFTER,
  EMPTY_REPLAY_QUERY,
  isRecentBound,
  isoDaysAgo,
} from "../../../shared/replayQuery";
import { AdvancedReplayFilters, ReplayGameTypeField, ReplaySearchSliders } from "./AdvancedReplayFilters";
import { replayGameModes, selectedGameModes, withGameModes } from "./replayGameModes";
import { activeReplayPreset, SHORT_GAME_MINUTES } from "../replayPresets";
import { ReplaySavedSearches, type SavedSearchEntry } from "../ReplaySavedSearches";
import {
  decodeOnlineReplayPreset,
  type DecodedOnlineReplayPreset,
  encodeOnlineReplayPreset,
  ONLINE_REPLAY_PRESET_LIST,
  onlinePresetSignature,
  presetsForList,
  summarizeOnlineReplayPreset,
} from "../savedReplaySearches";
import { FriendReplayPicker } from "./FriendReplayPicker";
import { MultiSelect } from "../../../design-system/MultiSelect";
import { useAppStore } from "../../../store/store";
import { allReplayTags, gameReplayNotes, replayIdsTagged } from "../../../shared/rules/replayNotes";
import "../../../design-system/search-panel.css";
import type { MessageKey } from "../../../i18n";
import { useTranslation } from "../../../i18n/useTranslation";
import { DateInput } from "../../../design-system/DateInput";

const MIN_RATING = -1000;
const MAX_RATING = 4000;

const SORT_LABELS: Record<ReplaySortField, MessageKey> = {
  startTime: "replays.search.sort.datePlayed",
  endTime: "replays.search.sort.dateFinished",
  duration: "replays.search.sort.duration",
  reviewScore: "replays.search.sort.reviewScore",
  title: "replays.search.sort.gameTitle",
  id: "replays.search.sort.replayId",
  victoryCondition: "replays.search.sort.victoryCondition",
  averageRating: "replays.search.sort.averageRating",
};

/** The Java client's show-room categories, as one-click presets. */
type Preset = "newest" | "highestRated" | "own";

interface Props {
  /** Featured mod technical names from the API. */
  featuredMods: string[];
  /**
   * The API's rating boards, which are what a replay's rating changes name.
   * Not the league list: those are a different resource with different
   * technical names, and a search for one of those matches nothing.
   */
  leaderboards: RatingLeaderboard[];
  /** Logged-in player, for the "My replays" preset. */
  self: string;
  /** Logins from `social.friends`, for the friends picker beside it. */
  friends: string[];
  /** Executed query (or the first query about to execute) when this form mounts. */
  initialQuery: ReplayQuery;
  onSearch: (query: ReplayQuery) => void;
}

/** A query's filters, without the page it is on or how long its pages are. */
function filtersKey(query: ReplayQuery): string {
  return JSON.stringify({ ...query, page: 0, pageSize: 0 });
}

export function VaultSearch({ featuredMods, leaderboards, self, friends, initialQuery, onSearch }: Props) {
  const { t } = useTranslation();
  const [form, setForm] = useState<ReplayQuery>(initialQuery);
  // The tags picked in the filters, kept beside the form because the query
  // only carries what they stand for: the ids of the games tagged with them.
  const [pickedTags, setPickedTags] = useState<string[]>([]);
  const replayNotes = useAppStore((state) => state.state.settings.social.replayNotes);
  const searchPresets = useAppStore((state) => state.state.settings.browsing.searchPresets);
  // Only the tags on games: a tag that is only on files without a game id
  // stands for no game the vault could be asked for, and picking it would
  // search everything instead.
  const tagOptions = useMemo(() => allReplayTags(gameReplayNotes(replayNotes)), [replayNotes]);
  // Shown only while the ids they produced are still in the form, so a
  // cleared or preset search does not keep claiming a tag filter.
  const selectedTags = (form.replayIds ?? []).length > 0 ? pickedTags : [];
  const pickTags = (tags: string[]) => {
    setPickedTags(tags);
    setForm((current) => ({ ...current, replayIds: replayIdsTagged(replayNotes, tags), page: 1 }));
  };
  const [advanced, setAdvanced] = useState(false);
  // Reflects the date bound already in the query, so the button matches what is
  // actually being searched rather than a separate opinion about it. An empty
  // `after` is *no* bound, not a recent one: "All replays" leaves it empty and
  // used to light this button up while searching all of history, which is
  // precisely the contradiction that made the two controls unreadable.
  const [recentOnly, setRecentOnly] = useState(() => isRecentBound(initialQuery.after));

  // Only when the executed query really changed, not every time the parent
  // hands over a fresh object with the same contents in it. The memo upstream
  // rebuilds `initialQuery` whenever anything it depends on moves, and this
  // effect used to answer that by throwing away whatever was half typed into
  // the form: set a rating range, have the store update for an unrelated
  // reason, watch the slider snap back.
  //
  // Nor when only the paging moved. Turning a page or changing the results per
  // page re-runs the executed query, and resetting the form to it threw away
  // filters the user had set but not searched for yet.
  const appliedQuery = useRef(JSON.stringify(initialQuery));
  const appliedFilters = useRef(filtersKey(initialQuery));
  useEffect(() => {
    const incoming = JSON.stringify(initialQuery);
    if (incoming === appliedQuery.current) return;
    appliedQuery.current = incoming;
    const incomingFilters = filtersKey(initialQuery);
    if (incomingFilters === appliedFilters.current) {
      setForm((current) => ({ ...current, pageSize: initialQuery.pageSize }));
      return;
    }
    appliedFilters.current = incomingFilters;
    setForm(initialQuery);
    setRecentOnly(isRecentBound(initialQuery.after));
  }, [initialQuery]);

  // `page` is not part of the form: a new search always starts at page 1, and
  // paging is driven from the executed query instead.
  const set = <K extends keyof ReplayQuery>(key: K, value: ReplayQuery[K]) =>
    setForm((f) => ({ ...f, [key]: value, page: 1 }));

  const setRange = (
    lowKey: keyof ReplayQuery,
    highKey: keyof ReplayQuery,
    low: number | null,
    high: number | null,
  ) => setForm((f) => ({ ...f, [lowKey]: low, [highKey]: high, page: 1 }));

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    onSearch({ ...form, page: 1 });
  };

  const toggleSortDirection = () => {
    const query = { ...form, sortDescending: !form.sortDescending, page: 1 };
    setForm(query);
    onSearch(query);
  };

  const reset = () => {
    setPickedTags([]);
    setForm(EMPTY_REPLAY_QUERY);
    setRecentOnly(isRecentBound(EMPTY_REPLAY_QUERY.after));
    onSearch(EMPTY_REPLAY_QUERY);
  };

  /**
   * A preset changes what it is about and leaves everything else alone.
   *
   * It used to rebuild the whole query from `EMPTY_REPLAY_QUERY`, so pressing
   * "All replays" after setting a rating range, a map and three factions threw
   * all of it away. The five fields below are the ones the presets disagree
   * about; each preset sets its own and returns the others to their default,
   * so switching between them is still clean, and a map filter set beforehand
   * survives.
   */
  const applyPreset = (preset: Preset) => {
    const base: ReplayQuery = {
      ...form,
      player: EMPTY_REPLAY_QUERY.player,
      exactPlayer: EMPTY_REPLAY_QUERY.exactPlayer,
      // The slot narrows the name, so it goes where the name goes.
      playerSlot: EMPTY_REPLAY_QUERY.playerSlot,
      sortBy: EMPTY_REPLAY_QUERY.sortBy,
      sortDescending: EMPTY_REPLAY_QUERY.sortDescending,
      minReviewScore: EMPTY_REPLAY_QUERY.minReviewScore,
      after: EMPTY_REPLAY_QUERY.after,
      page: 1,
    };
    const query: ReplayQuery =
      preset === "own"
        ? {
            ...base,
            player: self,
            exactPlayer: true,
            // Explicit, for the same reason `personalReplayQuery` is: one
            // year, shown in the date field and switched off with "Recent
            // only". Left empty, an exact login would search all of history.
            after: isoDaysAgo(365),
          }
        : preset === "highestRated"
          ? {
              ...base,
              sortBy: "reviewScore",
              sortDescending: true,
              minReviewScore: 4,
              // An explicit bound, from when the backend silently floored a
              // filtered search to three months: almost nobody reviews a
              // replay, so "best reviewed" was really "best reviewed since
              // May" and returned a handful of results. The backend floors
              // nothing now; three years keeps the preset about the recent
              // game, and the date shows up in the form.
              after: isoDaysAgo(365 * 3),
            }
          : base;
    setForm(query);
    setRecentOnly(isRecentBound(query.after));
    onSearch(query);
  };

  const gameModes = replayGameModes(leaderboards);
  const hiddenFilterCount = advancedReplayFilterCount(form);
  // Which scope button is lit. Read off the form, so it follows a search
  // arrived at by hand or handed over from a player card as well as one of
  // these three presses. See `activeReplayPreset`.
  const preset = activeReplayPreset(form, self);
  const savedEntries: SavedSearchEntry<DecodedOnlineReplayPreset>[] = [];
  for (const saved of presetsForList(searchPresets, ONLINE_REPLAY_PRESET_LIST)) {
    const decoded = decodeOnlineReplayPreset(saved.query, replayNotes, form.pageSize);
    if (!decoded) continue;
    savedEntries.push({
      name: saved.name,
      saved: saved.query,
      summary: summarizeOnlineReplayPreset(decoded, leaderboards),
      signature: onlinePresetSignature(decoded.query, decoded.tags),
      value: decoded,
    });
  }

  return (
    <form className="vault-search online-vault-search search-panel surface-panel" onSubmit={submit}>
      {/* The fields on the left, wrapping as the window narrows, and Search
          in the top-right corner beside them whatever the width. As one more
          item in a wrapping row it fell onto a line of its own once the row
          filled, which is where nobody looks for it. */}
      <div className="vault-search-primary search-panel-primary online-search-top">
        <div className="online-search-fields">
        <label className="vault-field vault-field-grow search-panel-field search-panel-field-grow">
          <span className="vault-field-label search-panel-label">{t("replays.search.player")}</span>
          <input
            className="vault-input search-panel-control"
            type="search"
            value={form.player}
            placeholder={t("replays.search.anyPlayer")}
            title={t("replays.search.playerTooltip")}
            onChange={(e) => set("player", e.target.value)}
          />
        </label>


        <label className="vault-field vault-field-grow search-panel-field search-panel-field-grow">
          <span className="vault-field-label search-panel-label">{t("replays.search.map")}</span>
          <input
            className="vault-input search-panel-control"
            type="search"
            value={form.map}
            placeholder={t("replays.search.anyMap")}
            onChange={(e) => set("map", e.target.value)}
          />
        </label>

        <label className="vault-field vault-search-replay-id search-panel-field">
          <span className="vault-field-label search-panel-label">{t("replays.search.replayId")}</span>
          <input
            className="vault-input search-panel-control"
            type="search"
            inputMode="numeric"
            value={form.replayId}
            onChange={(e) => set("replayId", e.target.value)}
          />
        </label>

        {/* The leaderboard picker, asked as the question people have: a
            leaderboard is how the API answers "which mode", not how anybody
            says it, and co-op, which is on no leaderboard at all, could not be
            asked for before. Several at once (#326): "custom and matchmaker,
            not co-op" is one question. See `replayGameModes.ts` for how co-op
            beside a leaderboard stays answerable. */}
        <div className="vault-field vault-search-mode search-panel-field">
          <MultiSelect
            label={t("replays.search.gameMode")}
            anyLabel={t("replays.search.mode.any")}
            options={gameModes.map((mode) => ({ value: mode.id, label: mode.label }))}
            selected={selectedGameModes(form)}
            onChange={(modes) => setForm(withGameModes(form, modes))}
          />
        </div>

        {/* Up here rather than three clicks into the advanced panel: "essential
            feature", and the feature it replaced in this row was the featured
            mod picker, which is now beside the rest of the narrowing filters.
            One field, two bounds, because either half alone is a usable search
            and both halves are the same question. */}
        <div className="vault-field vault-search-dates search-panel-field">
          <span className="vault-field-label search-panel-label">{t("replays.search.datePlayed")}</span>
          <div className="vault-search-date-pair">
            <DateInput
              className="vault-input search-panel-control"
              value={form.after}
              aria-label={t("replays.filters.playedAfter")}
              title={t("replays.filters.playedAfter")}
              onChange={(value) => set("after", value)}
            />
            <DateInput
              className="vault-input search-panel-control"
              value={form.before}
              aria-label={t("replays.filters.playedBefore")}
              title={t("replays.filters.playedBefore")}
              onChange={(value) => set("before", value)}
            />
          </div>
        </div>

        <ReplayGameTypeField form={form} featuredMods={featuredMods} set={set} />

        {/* The sort with the other fields, now that the game title has gone
            to More filters and left room for it. Where the row still runs
            out of width, the sort wraps with the fields, above the sliders. */}
        <div className="online-search-sort">
          <label className="vault-field vault-search-sort search-panel-field">
            <span className="vault-field-label search-panel-label">{t("replays.search.sortBy")}</span>
            <select
              className="vault-input search-panel-control"
              value={form.sortBy}
              onChange={(e) => set("sortBy", e.target.value as ReplaySortField)}
            >
              {(Object.keys(SORT_LABELS) as ReplaySortField[]).map((field) => (
                <option key={field} value={field}>
                  {t(SORT_LABELS[field])}
                </option>
              ))}
            </select>
          </label>
          <button
            type="button"
            className="vault-input search-panel-control vault-sort-order"
            aria-label={t(form.sortDescending ? "replays.search.descendingAria" : "replays.search.ascendingAria")}
            title={t(form.sortDescending ? "replays.search.descending" : "replays.search.ascending")}
            onClick={toggleSortDirection}
          >
            {form.sortDescending ? "↓" : "↑"}
          </button>
        </div>
        </div>

        <Button type="submit" variant="primary" className="vault-search-submit search-panel-submit">
          <Icon name="search" size={15} /> {t("replays.search.submit")}
        </Button>
      </div>

      {/* The second row: every range at once, so the sliders are there from
          the start rather than behind "More filters". */}
      <div className="online-search-sliders">
        {/* The label says "any player's", because that is what the API can
            answer and therefore what this does: a 500 against a 2500 comes
            back from a search for either number. It is a different question
            from the one the *local* replay search asks with the same slider,
            which is the game's average and is exact there, because a folder
            scan has every replay in hand and no window to be partial about. */}
        {/* The average was offered here too for a while, computed from each
            page as it arrived, but the API has no average field, so the answer
            could only ever cover the window the client had read. A filter that
            quietly answers a smaller question than the one asked is worse than
            one that answers a blunter question honestly, so it was withdrawn
            rather than explained. */}
        <RangeSlider
          label={t("replays.search.ratingPerPlayer")}
          min={MIN_RATING}
          max={MAX_RATING}
          step={50}
          low={form.minRating}
          high={form.maxRating}
          onChange={(lo, hi) => setRange("minRating", "maxRating", lo, hi)}
        />
        <ReplaySearchSliders form={form} setRange={setRange} />
      </div>

      <div className="vault-search-presets search-panel-secondary">
        {/* Drawn active the same way the toggles to the right of the divider
            are. Three buttons that never changed gave no sign which scope the
            list was under, which was the report. */}
        <Button
          type="button"
          className={preset === "newest" ? "active" : ""}
          aria-pressed={preset === "newest"}
          onClick={() => applyPreset("newest")}
        >
          {t("replays.search.preset.newest")}
        </Button>
        <Button
          type="button"
          className={preset === "highestRated" ? "active" : ""}
          aria-pressed={preset === "highestRated"}
          onClick={() => applyPreset("highestRated")}
        >
          {t("replays.search.preset.bestReviewed")}
        </Button>
        <Button
          type="button"
          className={preset === "own" ? "active" : ""}
          aria-pressed={preset === "own"}
          disabled={!self}
          onClick={() => applyPreset("own")}
        >
          {t("replays.search.preset.myReplays")}
        </Button>
        {/* Beside "My replays", because it is the same scope for somebody
            else. Typing a full FAF login by hand every time was the whole
            complaint. See `FriendReplayPicker`. */}
        <FriendReplayPicker
          friends={friends}
          current={form.player}
          onPick={(login) => {
            const query: ReplayQuery = {
              ...form,
              player: login,
              exactPlayer: true,
              // The same explicit, visible bound "My replays" sets, which
              // "Recent only" switches off.
              after: isoDaysAgo(365),
              page: 1,
            };
            setForm(query);
            setRecentOnly(isRecentBound(query.after));
            onSearch(query);
          }}
        />
        <ReplaySavedSearches
          list={ONLINE_REPLAY_PRESET_LIST}
          entries={savedEntries}
          currentSignature={onlinePresetSignature(form, selectedTags)}
          encodeCurrent={() => encodeOnlineReplayPreset(form, selectedTags)}
          onApply={({ query, tags }) => {
            setPickedTags(tags);
            setForm(query);
            setRecentOnly(isRecentBound(query.after));
            onSearch(query);
          }}
        />
        {/* The divider is load-bearing: everything left of it replaces the
            search, everything right of it modifies the one you have. Without it
            the toggle reads as a fourth preset, and "All replays" next to
            "Recent only" looks like a contradiction rather than a scope and a
            bound. */}
        <span className="search-panel-divider" aria-hidden="true" />
        {/* Checkboxes, not buttons: drawn as buttons, "on" was the filled
            primary look and read as an action, and the three were hard to
            tell from the presets left of the divider. These only adjust the
            search, which a tick says at a glance. */}
        <label className="search-panel-check" title={t("replays.search.recentOnlyHint")}>
          <input
            type="checkbox"
            checked={recentOnly}
            onChange={(event) => {
              const next = event.target.checked;
              setRecentOnly(next);
              const query = {
                ...form,
                after: next ? isoDaysAgo(365) : ALL_TIME_AFTER,
                page: 1,
              };
              setForm(query);
              onSearch(query);
            }}
          />
          {t("replays.search.recentOnly")}
        </label>
        {/* Next to "Recent only" rather than in the advanced panel: both narrow
            the search you already have, and an option nobody can find is the
            same as no option. On by default, so a name means that player. */}
        <label className="search-panel-check" title={t("replays.search.exactPlayerHint")}>
          <input
            type="checkbox"
            checked={form.exactPlayer}
            onChange={(event) => {
              const query = { ...form, exactPlayer: event.target.checked, page: 1 };
              setForm(query);
              onSearch(query);
            }}
          />
          {t("replays.search.exactPlayer")}
        </label>
        {/* A duration floor has always been in the advanced panel as half of a
            range. The ask was for the one value anybody sets it to: a search
            for a map comes back full of lobbies that were abandoned in the
            first minute, and nobody wants to watch those. The panel still has
            the precise range; this is the press that answers the question.

            Unticking clears the floor rather than restoring whatever was in
            the range before, which is the honest reading of a toggle. */}
        <label
          className="search-panel-check"
          title={t("replays.search.hideShortHint", { minutes: SHORT_GAME_MINUTES })}
        >
          <input
            type="checkbox"
            checked={form.minDurationMinutes === SHORT_GAME_MINUTES}
            onChange={(event) => {
              const query = {
                ...form,
                minDurationMinutes: event.target.checked ? SHORT_GAME_MINUTES : null,
                page: 1,
              };
              setForm(query);
              onSearch(query);
            }}
          />
          {t("replays.search.hideShort")}
        </label>
        <span className="spacer" />
        <Button
          className="search-panel-toggle"
          aria-expanded={advanced}
          onClick={() => setAdvanced((a) => !a)}
        >
          <Icon name="filter" size={15} />
          {advanced
            ? t("replays.search.fewerFilters")
            : hiddenFilterCount > 0
              ? t("replays.search.moreFiltersCount", { count: hiddenFilterCount })
              : t("replays.search.moreFilters")}
        </Button>
        <Button type="button" onClick={reset}>
          {t("replays.search.clear")}
        </Button>
      </div>

      {form.sortBy === "averageRating" && (
        <p className="muted vault-search-note">{t("replays.search.sort.averageRatingNote")}</p>
      )}

      {advanced && (
        <AdvancedReplayFilters
          form={form}
          set={set}
          setRange={setRange}
          tagOptions={tagOptions}
          selectedTags={selectedTags}
          onTags={pickTags}
        />
      )}
    </form>
  );
}
