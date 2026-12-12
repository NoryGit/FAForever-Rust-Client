# Audit: faf-tournaments changes since mid-November (#820)

Taken 2026-12-11 against `FAForever/faf-tournaments` at `f178982` (PR #39), compared with the
client on `develop` at `ac65cae4`. The client was last brought level with the service around its
PR #17 (divisions for a Swiss, King and Prince, 2026-11-16), so this covers the service's PRs
#18 to #39.

The client reads the service leniently (`serde_json::Value`, every field with a default), so no
change below stops a tournament from loading. What can go wrong is quieter: a value the client
does not know is read as a default, shown as something it is not, or written back over the
stored one.

## Fixed in the #820 batch

| Service change | What the client did | Now |
|---|---|---|
| Swiss deciders for a place in the final, bracket `dc` (decisions 80, 96, 97) | Read `dc` as the winners bracket and drew the deciders as a playoff tree | `BracketSide::Decider`; listed under their own tab beside the Swiss final; pool key `dc:1`, falling back to the last Swiss round's pool as the website does |
| Qualifying bracket before playoffs, brackets `qw` / `ql` (decision 84) | Merged the qualifying matches into the playoffs' winners side | `QualifierWinners` / `QualifierLosers`; drawn as their own sides above the playoffs with numbered rounds; standings rank a qualifying exit behind every playoff exit |
| Draft order "snake last" (decision 102) | `draftOrder` read as a yes/no "snakes": `snakelast` showed as linear, and saving the format from the client wrote `linear` over it | `DraftOrder` with all three orders, in the rules line, the hosting form and the Format panel |
| Bounty auction (decision 103) | The draft has an empty `order` during an auction, so the Teams section said the draft was finished | `Draft::auction`; the section says it is an auction run on the website, with a link; the teams fill as players are sold |
| Discord name required to sign up (decision 82) | The signup dialog offered Skip, and the handle was saved concurrently with the signup, so the service could refuse it | `Tourney::require_discord`; the handle is required (two characters or more), Skip is gone, and the signup waits for the handle to be saved |
| Global chat linked with a Discord channel (decision 104) | A message from Discord showed under its Discord name like any FAF player's, and that name opened a FAF player card | `ChatPost::from_discord`; shown as `name [Discord]`, no player card |
| Withdraw a team from a running Swiss (decision 94) | Nothing: the team stayed in the table as if still playing | `TourneyTeam::withdrawn_after`; the Swiss table says "Withdrawn after round N" |
| No push stream, captains vetoing (#821, not a service change) | Only the captains draft was ever re-read | The open event is re-read every 5 s while a veto the reader is in runs, 30 s for a spectator |

## Server-side only, nothing for the client

- Swiss pairing: no avoidable rematches (80, 88), byes to the lowest score and never two (89),
  fast pairing keeps its rounds (89), changing the latest round's matchups (81). The client draws
  whatever pairings the service sends.
- Correcting a Swiss result after later rounds (95): the client's report path is unchanged; the
  service no longer refuses it.
- The final after a Swiss gets its veto (98): a service fix.
- A chat message shown twice (91): the website's own polling; the client's chat reads by room
  revision and was not affected.
- The ban fix and re-pulling ratings (PR #18), the proposal "Taken over" box (PR #19, #38's audit
  log layout): website pages the client does not reproduce.

## Not in the client yet (follow-ups)

Each of these is a feature, not a compatibility fix: the client shows nothing wrong, it shows
less than the website.

1. **Bounty auction in the client.** Bidding, putting players up, the clock, the organiser's
   controls (`set_auction`, `auction_ctl`, `auction_money`, `auction_nominate`, `auction_bid`,
   `GET .../auction`). Today the client points to the website.
2. **Match times for leagues** (decision 83, `matchTimes`, `match_time_propose` /
   `match_time_accept`, the Schedule tab).
3. **Split double elimination playoffs and playoffs per division** (86, 87): the client draws them
   from the matches it is sent, but the hosting form and Format panel cannot set `s2Split` or
   per-division playoffs.
4. **Final standings after a Swiss with a final** (100): the client's Standings show the Swiss
   table; the website now adds champion, finalist and decider places above it.
5. **Player cards on the Standings tab** (101, `playerCards`).
6. **Discord chat link administration** (104, Admin, Info): who links which channel.
7. **Casters page and the caster role** (107, `/api/casters`, `caster_join`, `caster_leave`).
8. **Withdraw a team** as an organiser action (`swiss_withdraw`): the client shows the result but
   has no button for it.
9. **Preview a map in the pick and ban** (93): the client's veto cards have no preview yet, so a
   click still bans or picks.
