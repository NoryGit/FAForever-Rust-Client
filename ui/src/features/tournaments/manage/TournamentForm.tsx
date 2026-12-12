// Creating an event, and changing one.
//
// One form for both, because they ask almost the same questions. The difference
// is which answers the server will still take: once a tournament exists, its
// format, team size and category are welded to a bracket that may already have
// been drawn, so those controls are shown as facts rather than as inputs.
// Sending them would send them nowhere.
//
// This used to be a short form, on the reasoning that the service defaults the
// best-of plan, the prize, the rich text and the veto, and that asking an
// organiser for six best-of numbers before their event has an entrant is the
// wrong first question. That reasoning was wrong about where the answers come
// from: every one of those fields is what the overview *shows*, so a form that
// skipped them produced an event with a blank front page and an organiser sent
// to the website to fill it in. It now asks what `renderHost` asks.
//
// Two things are still not here. The free-for-all configuration, which has a
// shape of its own and is the one format the client cannot yet run end to end;
// and per-round best-of overrides, which cannot be asked about before the rounds
// exist. Both stay on the website, and the map database is its own section.

import { useState, type ClipboardEvent, type ReactNode } from "react";
import { Button } from "../../../design-system/Button";
import { Modal } from "../../../design-system/Modal";
import { Icon } from "../../../design-system/Icon";
import type {
  DescImageAnswer,
  CopySource,
  DraftOrder,
  Prize,
  Tourney,
  TourneyDraft,
  TourneyLoadStatus,
  TourneyPreset,
  TourneySeries,
} from "../../../ipc/bindings";
import { CreateStarters } from "./CreateStarters";
import { BLANK_DRAFT, draftOf } from "./tourneyDraft";
import type { MessageKey } from "../../../i18n";
import { useTranslation } from "../../../i18n/useTranslation";
import { defaultPlanFor, rejectionOf, type DraftRejection } from "../../../shared/rules/tourneyRules";
import { PlanFields } from "./PlanFields";
import { defaultFfa, FfaFields, PickFields, StopAtField, SwissExtrasFields } from "./FormatExtras";
import { formatDay, formatPrize } from "../tourneyPresentation";
import { imageMarkdown, insertAt, type PasteField } from "./pastedImages";
import { usePastedImages } from "./usePastedImages";

const REJECTION_LABELS: Record<DraftRejection, MessageKey> = {
  nameRequired: "tournaments.form.nameRequired",
  teamSizeOutOfRange: "tournaments.form.teamSizeOutOfRange",
  ratingRangeInverted: "tournaments.form.ratingRangeInverted",
  ratingGateWithoutRating: "tournaments.form.ratingGateWithoutRating",
  signupWindowInverted: "tournaments.form.signupWindowInverted",
};

/** Whether a stream link is one the service would keep. */
function isStreamUrl(url: string): boolean {
  const trimmed = url.trim();
  return trimmed === "" || /^https?:\/\/[^\s"'<>]+$/.test(trimmed);
}

/**
 * The prize with a different currency, or none at all.
 *
 * `cleanPrize` needs both halves or it stores neither, so picking a currency on
 * an empty prize starts it at zero rather than leaving half of one behind.
 */
function withCurrency(prize: Prize | null, currency: string): Prize | null {
  if (currency === "") return null;
  return {
    currency: currency as Prize["currency"],
    amountCents: prize?.amountCents ?? 0,
  };
}

/** The prize with a different amount. Whole units in, cents held. */
function withAmount(prize: Prize | null, amount: string): Prize | null {
  if (prize === null) return null;
  const units = Number(amount);
  if (!Number.isFinite(units) || units < 0) return prize;
  return { ...prize, amountCents: Math.round(units * 100) };
}

/**
 * The stream list with one row edited, and empty rows dropped.
 *
 * The form always shows one blank row past the end, so editing "the last row"
 * means appending. A row emptied again disappears, which is how a link is
 * removed without a button for it.
 */
function withStream(
  streams: TourneyDraft["streams"],
  index: number,
  patch: Partial<TourneyDraft["streams"][number]>,
): TourneyDraft["streams"] {
  const next = [...streams];
  while (next.length <= index) next.push({ url: "", info: "" });
  next[index] = { ...next[index], ...patch };
  return next.filter((stream) => stream.url.trim() !== "" || stream.info.trim() !== "");
}

/** A `datetime-local` value as Unix seconds, or null when the field is empty. */
function secondsOf(value: string): number | null {
  if (value === "") return null;
  const parsed = Date.parse(value);
  return Number.isNaN(parsed) ? null : Math.floor(parsed / 1000);
}

/** Unix seconds as a `datetime-local` value, in the reader's own zone. */
function localValue(seconds: number | null): string {
  if (seconds === null) return "";
  const moment = new Date(seconds * 1000);
  const pad = (part: number) => String(part).padStart(2, "0");
  return (
    `${moment.getFullYear()}-${pad(moment.getMonth() + 1)}-${pad(moment.getDate())}` +
    `T${pad(moment.getHours())}:${pad(moment.getMinutes())}`
  );
}

/** A moment's day as `YYYY-MM-DD` in UTC, which is how the service keeps event days. */
function utcDay(seconds: number): string {
  return new Date(seconds * 1000).toISOString().slice(0, 10);
}

/** The same UTC time of day on another day. */
function onDay(seconds: number, day: string): number {
  const midnight = Date.parse(`${day}T00:00:00Z`);
  if (Number.isNaN(midnight)) return seconds;
  return Math.floor(midnight / 1000) + (((seconds % 86_400) + 86_400) % 86_400);
}

/**
 * The days a multi-day event runs on.
 *
 * The service keeps the earliest as the event date's day, with the event
 * date's own time, so the two are kept together here the same way: adding a
 * day before the event date moves the event date, and removing all but one
 * turns it back into an event on one day.
 */
function EventDays({
  eventDate,
  days,
  onChange,
}: {
  eventDate: number;
  days: string[];
  onChange: (days: string[], eventDate: number) => void;
}) {
  const { t } = useTranslation();
  const shown = days.length > 0 ? days : [utcDay(eventDate)];
  const commit = (next: string[]) => {
    const sorted = [...new Set(next)].sort();
    if (sorted.length === 0) return;
    onChange(sorted.length > 1 ? sorted : [], onDay(eventDate, sorted[0]));
  };
  return (
    <div className="tournament-field">
      <span>{t("tournaments.form.eventDays")}</span>
      <ul className="tournament-day-list">
        {shown.map((day) => (
          <li key={day} className="tournament-day">
            {/* Noon, so the reader's own zone cannot move it to another day. */}
            <span>{formatDay(Math.floor(Date.parse(`${day}T12:00:00Z`) / 1000), day)}</span>
            {shown.length > 1 && (
              <button
                type="button"
                className="tournament-day-remove"
                aria-label={t("tournaments.form.removeDay")}
                onClick={() => commit(shown.filter((held) => held !== day))}
              >
                {"×"}
              </button>
            )}
          </li>
        ))}
      </ul>
      <label className="tournament-field tournament-inline-field">
        <span>{t("tournaments.form.addDay")}</span>
        <input
          type="date"
          value=""
          onChange={(changed) => {
            if (changed.target.value !== "") commit([...shown, changed.target.value]);
          }}
        />
      </label>
      <small className="muted">{t("tournaments.form.eventDaysHint")}</small>
    </div>
  );
}

interface TournamentFormProps {
  /** The event being changed, or null when creating a new one. */
  event: Tourney | null;
  /** Every series, for filing this edition under one. Loaded when this opens. */
  series: TourneySeries[];
  busy: boolean;
  /**
   * Draw the fields where they stand instead of in a dialog.
   *
   * Creating an event is a dialog: it interrupts, and it has a beginning and an
   * end. Changing one is not. In Manage the settings *are* the section, and a
   * section whose whole content is a button that opens a dialog over it is a
   * click asking for permission to show what was already asked for.
   */
  inline?: boolean;
  onSubmit: (draft: TourneyDraft) => void;
  onClose: () => void;
  /** The create form's starting points: named formats and earlier events. */
  presets?: TourneyPreset[];
  sources?: CopySource[];
  template?: Tourney | null;
  templateStatus?: TourneyLoadStatus;
  onLoadTemplate?: (tournamentId: string) => void;
  /** Store a picture pasted into an existing event's text. */
  onUploadImage?: (dataUrl: string, requestId: number) => void;
  /** The last stored picture's path, to insert where it was pasted. */
  pastedImage?: DescImageAnswer | null;
  /**
   * Proposals to the TD team (#569), on a new event: `choice` offers "Host it
   * myself" or "Propose it", `only` is an account that may not host, which
   * can only propose. Absent while the site takes no proposals.
   */
  proposing?: "choice" | "only";
}

/**
 * One body, two frames: a dialog to create, the section itself to edit.
 *
 * Declared here rather than inside the form so it is one component for the
 * form's whole life. Built per render, each keystroke gave React a new
 * component type, which unmounted and remounted every field: focus jumped to
 * the name field's `autoFocus`, and every child's own state started over.
 */
export function FormFrame({
  inline,
  title,
  onClose,
  children,
}: {
  inline: boolean;
  title: string;
  onClose: () => void;
  children: ReactNode;
}) {
  if (inline) return <div className="tournament-form is-inline">{children}</div>;
  return (
    <Modal onClose={onClose} className="tournament-form" ariaLabel={title}>
      {children}
    </Modal>
  );
}

export function TournamentForm({
  event,
  series,
  busy,
  inline = false,
  onSubmit,
  onClose,
  presets = [],
  sources = [],
  template = null,
  templateStatus = { type: "idle" },
  onLoadTemplate,
  onUploadImage,
  pastedImage = null,
  proposing,
}: TournamentFormProps) {
  const { t } = useTranslation();
  const editing = event !== null;
  const [draft, setDraft] = useState<TourneyDraft>(() =>
    event ? draftOf(event) : { ...BLANK_DRAFT, proposal: proposing === "only" },
  );
  const proposal = !editing && draft.proposal;

  const set = (patch: Partial<TourneyDraft>) => setDraft((held) => ({ ...held, ...patch }));

  // Pictures pasted into the text, as on the website: uploaded at once to an
  // event that exists, and held behind a token until one that is being
  // created does (the service uploads them and swaps the tokens after).
  // Each upload remembers its own field and position, so several pasted in
  // a row each land where they were pasted.
  const images = usePastedImages(pastedImage, onUploadImage, (insertion) =>
    setDraft((held) => ({
      ...held,
      [insertion.field]: insertAt(held[insertion.field], insertion.at, insertion.markdown),
    })),
  );
  const pasteInto = (field: PasteField) => (pasted: ClipboardEvent<HTMLTextAreaElement>) => {
    const file = [...pasted.clipboardData.files].find((held) => held.type.startsWith("image/"));
    if (file === undefined) return;
    pasted.preventDefault();
    const at = pasted.currentTarget.selectionStart;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result !== "string") return;
      const dataUrl = reader.result;
      if (editing) {
        images.paste(field, at, dataUrl);
        return;
      }
      setDraft((held) => {
        const pending = held.pendingImages ?? [];
        const token = `pending-image-${pending.length}`;
        return {
          ...held,
          pendingImages: [...pending, { token, dataUrl }],
          [field]: insertAt(held[field], at, imageMarkdown(token)),
        };
      });
    };
    reader.readAsDataURL(file);
  };
  const setGate = (patch: Partial<TourneyDraft["rating"]>) =>
    setDraft((held) => ({ ...held, rating: { ...held.rating, ...patch } }));

  const rejection = rejectionOf(draft);
  // A team of one is solo whatever the form says, so the choice is not offered.
  const picksFormation = draft.competition === "team" && draft.teamSize > 1;
  const bound = (value: number | null) => (value === null ? "" : String(value));
  const asBound = (value: string) => (value.trim() === "" ? null : Number(value));

  const title = t(
    editing ? "tournaments.form.editTitle" : proposal ? "tournaments.form.proposeTitle" : "tournaments.form.createTitle",
  );

  return (
    <FormFrame inline={inline} title={title} onClose={onClose}>
      {!inline && <h3>{title}</h3>}

      {/* Host it or propose it (#569), as the website's create form asks
          an account that may host. One that may not can only propose, and is
          not asked. */}
      {!editing && proposing === "choice" && (
        <div className="proposal-options" role="radiogroup" aria-label={t("tournaments.form.hostMode")}>
          <label className={draft.proposal ? "proposal-option" : "proposal-option is-chosen"}>
            <input type="radio" name="tournament-host-mode" checked={!draft.proposal} onChange={() => set({ proposal: false })} />
            <span className="proposal-option-copy">
              <strong>{t("tournaments.form.hostMyself")}</strong>
            </span>
          </label>
          <label className={draft.proposal ? "proposal-option is-chosen" : "proposal-option"}>
            <input type="radio" name="tournament-host-mode" checked={draft.proposal} onChange={() => set({ proposal: true })} />
            <span className="proposal-option-copy">
              <strong>{t("tournaments.form.proposeIt")}</strong>
            </span>
          </label>
        </div>
      )}
      {proposal && (
        <p className="proposal-note">
          <Icon name="flag" size={15} />
          <span>{t("tournaments.form.proposeIntro")}</span>
        </p>
      )}

      {!editing && onLoadTemplate !== undefined && (
        <CreateStarters
          draft={draft}
          presets={presets}
          sources={sources}
          template={template}
          templateStatus={templateStatus}
          busy={busy}
          onLoadTemplate={onLoadTemplate}
          onChange={setDraft}
        />
      )}

      <label className="tournament-field">
        <span>{t("tournaments.form.name")}</span>
        <input
          value={draft.name}
          onChange={(changed) => set({ name: changed.target.value })}
          maxLength={60}
          autoFocus
        />
      </label>

      <label className="tournament-field">
        <span>{t("tournaments.form.description")}</span>
        <textarea
          value={draft.description}
          onPaste={pasteInto("description")}
          onChange={(changed) => set({ description: changed.target.value })}
          rows={6}
          maxLength={20_000}
        />
      </label>
      {/* Said once, next to the first of the four fields that take it: these are
          rendered as formatted text on the overview, and an organiser who does
          not know that writes plain prose and loses nothing, while one who does
          gets headings and lists. */}
      <p className="tournament-form-hint muted">
        {t("tournaments.form.markdownHint")} {t("tournaments.form.pasteHint")}
      </p>
      {/* Uploads land a moment after the paste, so the wait is said rather
          than left looking like the paste did nothing. */}
      {images.active > 0 && (
        <p className="tournament-form-hint muted" role="status">
          {t("tournaments.form.imagesUploading", { count: images.active })}
        </p>
      )}
      {images.failed > 0 && (
        <p className="tournament-form-hint is-error" role="alert">
          {t("tournaments.form.imagesFailed", { count: images.failed })}{" "}
          <Button onClick={images.dismissFailures}>{t("common.dismiss")}</Button>
        </p>
      )}

      <label className="tournament-field">
        <span>{t("tournaments.form.lobbyOptions")}</span>
        <textarea
          value={draft.lobbyOptions}
          onPaste={pasteInto("lobbyOptions")}
          onChange={(changed) => set({ lobbyOptions: changed.target.value })}
          rows={4}
          maxLength={20_000}
          placeholder={t("tournaments.form.lobbyOptionsPlaceholder")}
        />
      </label>

      <label className="tournament-field">
        <span>{t("tournaments.form.mods")}</span>
        <textarea
          value={draft.mods}
          onChange={(changed) => set({ mods: changed.target.value })}
          rows={2}
          maxLength={500}
          placeholder={t("tournaments.form.modsPlaceholder")}
        />
      </label>

      <fieldset className="tournament-field">
        <legend>{t("tournaments.form.rewardsLegend")}</legend>
        <div className="tournament-form-row">
          <label className="tournament-field">
            <span>{t("tournaments.form.prizeCurrency")}</span>
            <select
              value={draft.prize?.currency ?? ""}
              onChange={(changed) => set({ prize: withCurrency(draft.prize, changed.target.value) })}
            >
              <option value="">{t("tournaments.form.prizeNone")}</option>
              <option value="usd">USD $</option>
              <option value="eur">EUR \u20ac</option>
              <option value="rub">RUB \u20bd</option>
            </select>
          </label>
          <label className="tournament-field">
            <span>{t("tournaments.form.prizeAmount")}</span>
            <input
              type="number"
              min={0}
              step={1}
              value={draft.prize === null ? "" : String(draft.prize.amountCents / 100)}
              onChange={(changed) => set({ prize: withAmount(draft.prize, changed.target.value) })}
              disabled={draft.prize === null}
            />
          </label>
          {draft.prize !== null && (
            <span className="tournament-form-preview">{formatPrize(draft.prize)}</span>
          )}
        </div>
        {/* The number is the headline; the breakdown goes in the text below it,
            which is exactly how the overview draws the two. */}
        <p className="tournament-form-hint muted">{t("tournaments.form.prizeHint")}</p>

        <label className="tournament-field">
          <span>{t("tournaments.form.rewards")}</span>
          <textarea
            value={draft.rewards}
            onPaste={pasteInto("rewards")}
            onChange={(changed) => set({ rewards: changed.target.value })}
            rows={3}
            maxLength={2_000}
            placeholder={t("tournaments.form.rewardsPlaceholder")}
          />
        </label>

        <label className="tournament-field">
          <span>{t("tournaments.form.sponsors")}</span>
          <textarea
            value={draft.sponsors}
            onPaste={pasteInto("sponsors")}
            onChange={(changed) => set({ sponsors: changed.target.value })}
            rows={3}
            maxLength={2_000}
            placeholder={t("tournaments.form.sponsorsPlaceholder")}
          />
        </label>
      </fieldset>

      <fieldset className="tournament-field">
        <legend>{t("tournaments.form.streams")}</legend>
        {/* One empty row is always offered, so adding the first link needs no
            button. The service keeps at most ten and drops anything that is not
            http(s) without a word, so the form says so instead. */}
        {[...draft.streams, { url: "", info: "" }].slice(0, 10).map((stream, index) => (
          <div className="tournament-form-row" key={index}>
            <label className="tournament-field">
              <span>{t("tournaments.form.streamUrl")}</span>
              <input
                value={stream.url}
                placeholder="https://twitch.tv/..."
                onChange={(changed) =>
                  set({ streams: withStream(draft.streams, index, { url: changed.target.value }) })
                }
              />
            </label>
            <label className="tournament-field">
              <span>{t("tournaments.form.streamInfo")}</span>
              <input
                value={stream.info}
                maxLength={120}
                placeholder={t("tournaments.form.streamInfoPlaceholder")}
                onChange={(changed) =>
                  set({ streams: withStream(draft.streams, index, { info: changed.target.value }) })
                }
              />
            </label>
          </div>
        ))}
        {draft.streams.some((stream) => !isStreamUrl(stream.url)) && (
          <p className="tournament-form-hint muted">{t("tournaments.form.streamHint")}</p>
        )}
      </fieldset>

      {/* Format: fixed once the event exists, because the bracket hangs off it. */}
      <fieldset className="tournament-field">
        <legend>{t("tournaments.form.format")}</legend>
        {editing ? (
          <p className="muted tournament-form-hint">
            {t("tournaments.form.formatFixed")}
          </p>
        ) : (
          <div className="tournament-form-row">
            <label className="tournament-field">
              <span>{t("tournaments.form.competition")}</span>
              <select
                value={draft.competition}
                onChange={(changed) => {
                  const competition = changed.target.value as TourneyDraft["competition"];
                  // A free-for-all is solo or teams of up to three, with its
                  // own lobby settings; a team event gets its plan back.
                  set(
                    competition === "freeForAll"
                      ? {
                          competition,
                          teamSize: Math.min(draft.teamSize, 3),
                          formation: "solo",
                          ffa: draft.ffa ?? defaultFfa(Math.min(draft.teamSize, 3)),
                          plan: null,
                        }
                      : {
                          competition,
                          formation: draft.teamSize > 1 ? "open" : "solo",
                          ffa: null,
                          plan: defaultPlanFor(draft.bracketKind),
                        },
                  );
                }}
              >
                <option value="team">{t("tournaments.form.competitionTeam")}</option>
                <option value="freeForAll">{t("tournaments.form.competitionFfa")}</option>
              </select>
            </label>
            {/* A proposal is community until the director who takes it over
                says otherwise, so the choice is theirs, not the proposer's. */}
            {!proposal && (
              <label className="tournament-field">
                <span>{t("tournaments.form.category")}</span>
                <select
                  value={draft.category}
                  onChange={(changed) =>
                    set({ category: changed.target.value as TourneyDraft["category"] })
                  }
                >
                  <option value="community">{t("tournaments.form.categoryCommunity")}</option>
                  <option value="official">{t("tournaments.form.categoryOfficial")}</option>
                </select>
              </label>
            )}
            <label className="tournament-field">
              <span>{t("tournaments.form.teamSize")}</span>
              <select
                value={draft.teamSize}
                onChange={(changed) => set({ teamSize: Number(changed.target.value) })}
              >
                {(draft.competition === "freeForAll" ? [1, 2, 3] : [1, 2, 3, 4, 5, 6]).map((size) => (
                  <option value={size} key={size}>
                    {size}v{size}
                  </option>
                ))}
              </select>
            </label>
            {draft.competition === "team" && (
            <label className="tournament-field">
              <span>{t("tournaments.form.bracket")}</span>
              <select
                value={draft.bracketKind}
                onChange={(changed) =>
                  set({ bracketKind: changed.target.value as TourneyDraft["bracketKind"] })
                }
              >
                <option value="single">{t("tournaments.bracketKind.single")}</option>
                <option value="double">{t("tournaments.bracketKind.double")}</option>
                <option value="swiss">{t("tournaments.bracketKind.swiss")}</option>
              </select>
            </label>
            )}
            {picksFormation && (
              <label className="tournament-field">
                <span>{t("tournaments.form.formation")}</span>
                <select
                  value={draft.formation}
                  onChange={(changed) =>
                    set({ formation: changed.target.value as TourneyDraft["formation"] })
                  }
                >
                  <option value="open">{t("tournaments.form.formationOpen")}</option>
                  <option value="draft">{t("tournaments.form.formationDraft")}</option>
                </select>
              </label>
            )}
            {/* Only for a captains draft, and sent only then: the service stores
                a pick order whatever the formation, so writing one from a form
                that never showed the choice would be a guess. */}
            {picksFormation && draft.formation === "draft" && (
              <label className="tournament-field">
                <span>{t("tournaments.form.draftOrder")}</span>
                <select
                  value={draft.draftOrder}
                  onChange={(changed) => set({ draftOrder: changed.target.value as DraftOrder })}
                >
                  <option value="linear">{t("tournaments.form.draftLinear")}</option>
                  <option value="snake">{t("tournaments.form.draftSnake")}</option>
                  <option value="snakeLast">{t("tournaments.form.draftSnakeLast")}</option>
                </select>
              </label>
            )}
          </div>
        )}
      </fieldset>

      {/* The match lengths. Offered here rather than left to the service,
          because the overview states them and an organiser who never saw the
          question cannot answer for what it says. Swapped wholesale when the
          bracket type changes: the three plans have different keys, and a
          leftover one would be stored and then ignored. */}
      {!editing && draft.competition === "team" && draft.plan !== null && (
        <fieldset className="tournament-field">
          <legend>{t("tournaments.form.matchLengths")}</legend>
          <PlanFields
            plan={
              draft.plan.type === draft.bracketKind
                ? draft.plan
                : defaultPlanFor(draft.bracketKind)
            }
            onChange={(plan) => set({ plan })}
          />
          {draft.bracketKind === "swiss" && (
            <SwissExtrasFields value={draft.swiss} busy={busy} onChange={(swiss) => set({ swiss })} />
          )}
          <PickFields
            picks={draft.picks}
            tiebreak={draft.tiebreak}
            swiss={draft.bracketKind === "swiss"}
            stageTwo={draft.swiss.stageTwo !== null}
            cuts={draft.swiss.cuts}
            busy={busy}
            onChange={(picks, tiebreak) => set({ picks, tiebreak })}
          />
          {/* Elimination only: the service ignores it for a Swiss. */}
          {draft.bracketKind !== "swiss" && (
            <StopAtField value={draft.stopAtAlive} busy={busy} onChange={(stopAtAlive) => set({ stopAtAlive })} />
          )}
        </fieldset>
      )}

      {!editing && draft.competition === "freeForAll" && (
        <fieldset className="tournament-field">
          <legend>{t("tournaments.form.ffaLegend")}</legend>
          <FfaFields
            value={draft.ffa ?? defaultFfa(draft.teamSize)}
            teamSize={draft.teamSize}
            busy={busy}
            onChange={(ffa) => set({ ffa })}
          />
        </fieldset>
      )}

      <fieldset className="tournament-field">
        <legend>{t("tournaments.form.fieldLegend")}</legend>
        <div className="tournament-form-row">
          <label className="tournament-field">
            <span>{t("tournaments.form.minTeams")}</span>
            <input
              type="number"
              min={0}
              max={128}
              value={draft.minTeams === 0 ? "" : String(draft.minTeams)}
              onChange={(changed) => set({ minTeams: Number(changed.target.value) || 0 })}
            />
          </label>
          <label className="tournament-field">
            <span>{t("tournaments.form.maxTeams")}</span>
            <input
              type="number"
              min={0}
              max={128}
              value={draft.maxTeams === 0 ? "" : String(draft.maxTeams)}
              onChange={(changed) => set({ maxTeams: Number(changed.target.value) || 0 })}
            />
          </label>
          <label className="tournament-field">
            <span>{t("tournaments.form.seeding")}</span>
            <select
              value={draft.seeding}
              onChange={(changed) =>
                set({ seeding: changed.target.value as TourneyDraft["seeding"] })
              }
            >
              <option value="rating">{t("tournaments.form.seedRating")}</option>
              <option value="random">{t("tournaments.form.seedRandom")}</option>
              <option value="manual">{t("tournaments.form.seedManual")}</option>
            </select>
          </label>
        </div>
        <p className="tournament-form-hint muted">{t("tournaments.form.teamsHint")}</p>

        {/* A series is a browsing label rather than a mechanism, and it can be
            set later from Manage, so it sits with the housekeeping. */}
        <label className="tournament-field">
          <span>{t("tournaments.form.series")}</span>
          <select
            value={draft.seriesId ?? ""}
            onChange={(changed) =>
              set({ seriesId: changed.target.value === "" ? null : changed.target.value })
            }
          >
            <option value="">{t("tournaments.form.seriesNone")}</option>
            {series.map((held) => (
              <option value={held.id} key={held.id}>
                {held.name}
              </option>
            ))}
          </select>
        </label>
      </fieldset>

      <fieldset className="tournament-field">
        <legend>{t("tournaments.form.dates")}</legend>
        <div className="tournament-form-row">
          <label className="tournament-field">
            <span>{t("tournaments.form.eventDate")}</span>
            <input
              type="datetime-local"
              value={localValue(draft.eventDate)}
              onChange={(changed) => {
                const eventDate = secondsOf(changed.target.value);
                // A new day starts the schedule again, as on the website; a new
                // time on the same day keeps it.
                const sameDay =
                  eventDate !== null &&
                  draft.eventDate !== null &&
                  utcDay(eventDate) === utcDay(draft.eventDate);
                set({ eventDate, eventDays: sameDay ? draft.eventDays : [] });
              }}
            />
          </label>
          <label className="tournament-field">
            <span>{t("tournaments.form.signupOpens")}</span>
            <input
              type="datetime-local"
              value={localValue(draft.signupOpensAt)}
              onChange={(changed) => set({ signupOpensAt: secondsOf(changed.target.value) })}
            />
          </label>
          <label className="tournament-field">
            <span>{t("tournaments.form.signupCloses")}</span>
            <input
              type="datetime-local"
              value={localValue(draft.signupClosesAt)}
              onChange={(changed) => set({ signupClosesAt: secondsOf(changed.target.value) })}
            />
          </label>
          <label className="tournament-field">
            <span>{t("tournaments.form.ratingDate")}</span>
            <input
              type="datetime-local"
              value={localValue(draft.ratingDate)}
              onChange={(changed) => set({ ratingDate: secondsOf(changed.target.value) })}
              disabled={draft.ratingKind === "none"}
            />
          </label>
        </div>
        {/* The third date is the one that is not about scheduling, so it says
            what it is for rather than relying on its label. */}
        <p className="tournament-form-hint muted">{t("tournaments.form.ratingDateHint")}</p>
        {draft.eventDate !== null && (
          <EventDays
            eventDate={draft.eventDate}
            days={draft.eventDays}
            onChange={(eventDays, eventDate) => set({ eventDays, eventDate })}
          />
        )}
        <label className="tournament-field">
          <span>{t("tournaments.form.checkInDeadline")}</span>
          <input
            type="datetime-local"
            value={localValue(draft.checkInDeadline)}
            onChange={(changed) => set({ checkInDeadline: secondsOf(changed.target.value) })}
          />
        </label>
        <p className="tournament-form-hint muted">{t("tournaments.form.checkInHint")}</p>
      </fieldset>

      <fieldset className="tournament-field">
        <legend>{t("tournaments.form.ratingLegend")}</legend>
        <label className="tournament-field">
          <span>{t("tournaments.form.ratingKind")}</span>
          {editing && <small className="muted">{t("tournaments.form.ratingKindEditHint")}</small>}
          <select
            value={draft.ratingKind}
            onChange={(changed) =>
              set({ ratingKind: changed.target.value as TourneyDraft["ratingKind"] })
            }
          >
            <option value="global">{t("tournaments.rating.global")}</option>
            <option value="ladder1v1">{t("tournaments.rating.ladder")}</option>
            <option value="team2v2">{t("tournaments.rating.team2v2")}</option>
            <option value="team3v3">{t("tournaments.rating.team3v3")}</option>
            <option value="team4v4">{t("tournaments.rating.team4v4")}</option>
            <option value="combined">{t("tournaments.rating.combined")}</option>
            <option value="none">{t("tournaments.rating.none")}</option>
          </select>
        </label>
        <div className="tournament-form-row">
        <label className="tournament-field">
          <span>{t("tournaments.form.minRating")}</span>
          <input
            type="number"
            value={bound(draft.rating.min)}
            onChange={(changed) => setGate({ min: asBound(changed.target.value) })}
          />
        </label>
        <label className="tournament-field">
          <span>{t("tournaments.form.maxRating")}</span>
          <input
            type="number"
            value={bound(draft.rating.max)}
            onChange={(changed) => setGate({ max: asBound(changed.target.value) })}
          />
        </label>
        </div>
        <div className="tournament-form-row">
          {/* The two limits that are not a range. A team cap refuses a *join*
              rather than a signup, and a clamp refuses nobody at all: it counts
              a stronger player as weaker, which is a different promise to make
              to the field and worth saying separately. */}
          <label className="tournament-field">
            <span>{t("tournaments.form.maxTeamRating")}</span>
            <input
              type="number"
              value={bound(draft.rating.maxTeam)}
              onChange={(changed) => setGate({ maxTeam: asBound(changed.target.value) })}
              disabled={draft.teamSize <= 1}
            />
          </label>
          <label className="tournament-field">
            <span>{t("tournaments.form.ratingCap")}</span>
            <input
              type="number"
              value={bound(draft.rating.cap)}
              onChange={(changed) => setGate({ cap: asBound(changed.target.value) })}
            />
          </label>
          <label className="tournament-field">
            <span>{t("tournaments.form.signupMode")}</span>
            <select
              value={draft.signupMode}
              onChange={(changed) =>
                set({ signupMode: changed.target.value as TourneyDraft["signupMode"] })
              }
            >
              <option value="open">{t("tournaments.form.signupOpen")}</option>
              <option value="request">{t("tournaments.form.signupRequest")}</option>
              <option value="invite">{t("tournaments.form.signupInvite")}</option>
            </select>
          </label>
        </div>
        <p className="tournament-form-hint muted">{t("tournaments.form.ratingGateHint")}</p>
        <label className="tournament-check">
          <input
            type="checkbox"
            checked={draft.playerReporting}
            onChange={(changed) => set({ playerReporting: changed.target.checked })}
          />
          <span>{t("tournaments.form.playerReporting")}</span>
        </label>
        <p className="tournament-form-hint muted">{t("tournaments.form.playerReportingHint")}</p>
      </fieldset>

      {/* The veto at creation. Once the event exists it has a panel of its own
          under Maps with its own save: sending it with every save of the
          settings would rebuild each veto not yet started. */}
      {!editing && (
        <fieldset className="tournament-field">
          <legend>{t("tournaments.form.vetoLegend")}</legend>
          <label className="tournament-check">
            <input
              type="checkbox"
              checked={draft.veto.enabled}
              onChange={(changed) =>
                set({ veto: { ...draft.veto, enabled: changed.target.checked } })
              }
            />
            <span>{t("tournaments.form.vetoEnabled")}</span>
          </label>
          {draft.veto.enabled && (
            <label className="tournament-field">
              <span>{t("tournaments.veto.teamARule")}</span>
              <select
                value={draft.veto.teamA}
                onChange={(changed) =>
                  set({
                    veto: {
                      ...draft.veto,
                      teamA: changed.target.value as TourneyDraft["veto"]["teamA"],
                    },
                  })
                }
              >
                <option value="lowerA">{t("tournaments.veto.teamALowerA")}</option>
                <option value="lowerB">{t("tournaments.veto.teamALowerB")}</option>
                <option value="random">{t("tournaments.veto.teamARandom")}</option>
                <option value="manual">{t("tournaments.veto.teamAManual")}</option>
              </select>
            </label>
          )}
          {draft.veto.enabled && (
            <label className="tournament-field">
              <span>{t("tournaments.form.vetoMode")}</span>
              <select
                value={draft.veto.mode}
                onChange={(changed) =>
                  set({
                    veto: { ...draft.veto, mode: changed.target.value as TourneyDraft["veto"]["mode"] },
                  })
                }
              >
                <option value="upfront">{t("tournaments.form.vetoUpfront")}</option>
                <option value="continuous">{t("tournaments.form.vetoContinuous")}</option>
              </select>
            </label>
          )}
          <p className="tournament-form-hint muted">{t("tournaments.form.vetoHint")}</p>
        </fieldset>
      )}

      {/* Said before the submit rather than after it: the organiser should not
          fill in a long form and then be told the name was missing. */}
      {rejection !== null && (
        <p className="tournament-form-hint muted">{t(REJECTION_LABELS[rejection])}</p>
      )}

      <div className="tournament-form-actions">
        {!inline && (
          <Button onClick={onClose} disabled={busy}>
            {t("common.cancel")}
          </Button>
        )}
        <Button
          variant="primary"
          disabled={busy || rejection !== null}
          onClick={() => onSubmit(draft)}
        >
          {t(
            busy
              ? "tournaments.form.saving"
              : editing
                ? "tournaments.form.save"
                : proposal
                  ? "tournaments.form.proposeCreate"
                  : "tournaments.form.create",
          )}
        </Button>
      </div>
    </FormFrame>
  );
}
