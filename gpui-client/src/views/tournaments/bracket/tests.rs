use super::*;
use presentation::*;
use std::prelude::rust_2021::test;

fn entry(id: &str, side: BracketSide, round: i32, index: i32) -> TourneyMatch {
    TourneyMatch {
        id: id.into(),
        bracket: side,
        round,
        index,
        best_of: 3,
        handicap: 0,
        division: 0,
        team1: None,
        team2: None,
        score1: None,
        score2: None,
        status: MatchStatus::Ready,
        winner: None,
        loser: None,
        winner_to: None,
        loser_to: None,
        pending_report: None,
        veto: None,
        faction_veto: None,
        entrants: Vec::new(),
        winners: Vec::new(),
        points: Vec::new(),
        is_final: false,
        replay_ids: Vec::new(),
        draw_replay_ids: Vec::new(),
        forfeit: None,
    }
}

fn team(id: &str, seed: i32, division: i32, members: i32) -> TourneyTeam {
    TourneyTeam {
        id: id.into(),
        name: id.into(),
        seed,
        captain_id: None,
        player_ids: (0..members).map(|n| format!("{id}:{n}")).collect(),
        division,
        checked_in: false,
        eliminated: false,
        out: None,
        withdrawn_after: None,
        final_rank: None,
        captain_renamed: false,
        join_requests: Vec::new(),
        invites: Vec::new(),
    }
}

fn pool(id: &str) -> MapPool {
    MapPool {
        id: id.into(),
        name: id.into(),
        map_ids: Vec::new(),
        sequence: Vec::new(),
        best_of: None,
        published: true,
        publish_at: None,
    }
}

fn elimination_layout() {
    let wb = BracketSide::Winners;
    let lb = BracketSide::Losers;
    let gf = BracketSide::GrandFinal;
    let link = |to: &str| {
        Some(MatchLink {
            match_id: to.into(),
            slot: 1,
        })
    };
    let mut a = entry("a", wb, 1, 0);
    let mut b = entry("b", wb, 1, 1);
    let mut c = entry("c", wb, 2, 0);
    a.winner_to = link("c");
    b.winner_to = link("c");
    c.winner_to = link("g");
    let mut l1 = entry("l1", lb, 1, 0);
    l1.winner_to = link("l2");
    let l2 = entry("l2", lb, 2, 0);
    let g = entry("g", gf, 1, 0);
    let input = [l2, b, g, a, l1, c];
    let sides = columns(&input);
    assert_eq!(sides.len(), 2);
    assert_eq!(
        sides[0][0]
            .matches
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(
        sides[0]
            .iter()
            .map(|col| (col.side, col.round))
            .collect::<Vec<_>>(),
        [(wb, 1), (wb, 2), (gf, 1)]
    );
    assert_eq!(pitches(&sides[0]), [1., 2., 2.]);
    assert_eq!(pitches(&sides[1]), [1., 1.]);
    assert!(feeds_forward(&sides[0]));
    let mut broken = input.clone();
    broken[3].winner_to = link("g");
    assert!(!feeds_forward(&columns(&broken)[0]));
    assert_eq!(pitches(&columns(&broken)[0]), [1., 1., 1.]);
    let swiss = [
        entry("s1", BracketSide::Swiss, 1, 0),
        entry("s2", BracketSide::Swiss, 2, 0),
    ];
    assert!(!feeds_forward(&columns(&swiss)[0]));
    assert!(columns(std::iter::empty()).is_empty());
    let event = Tourney::default();
    assert_eq!(deepest_round(&event, &sides[0], false), 3);
    assert_eq!(deepest_round(&event, &sides[0], true), 2);
    assert_eq!(column_key(&event, wb, 2, 3), "tournaments.bracket.colSemi");
    let event = Tourney {
        bracket_kind: BracketKind::Double,
        ..event
    };
    assert_eq!(deepest_round(&event, &sides[0], false), 2);
    assert_eq!(
        column_key(&event, wb, 2, 2),
        "tournaments.bracket.colWbFinal"
    );
    assert_eq!(
        column_key(&event, lb, 1, 2),
        "tournaments.bracket.colLbRound"
    );
    assert_eq!(
        column_key(&event, lb, 2, 2),
        "tournaments.bracket.colLbFinal"
    );
}

fn preview_and_early_finish() {
    let mut event = Tourney {
        status: TourneyStatus::Signup,
        competition: Competition::Team,
        max_teams: 2,
        team_size: 2,
        teams: vec![
            team("one", 1, 0, 2),
            team("two", 2, 0, 2),
            team("three", 3, 0, 2),
            team("forming", 4, 0, 1),
        ],
        ..Default::default()
    };
    assert_eq!(preview_count(&event), 2);
    event.max_teams = 0;
    assert_eq!(preview_count(&event), 3);
    event.teams.clear();
    assert_eq!(preview_count(&event), 0);
    event.max_teams = 8;
    assert_eq!(preview_count(&event), 8);
    assert_eq!(seed_order(8), [1, 8, 4, 5, 2, 7, 3, 6]);
    let (winners, losers) = preview::sample(&event, 6);
    assert!(losers.is_empty());
    assert_eq!(winners[0].iter().filter(|card| card.hidden).count(), 2);
    assert_eq!(
        winners[1][0].sides[0],
        numbered("tournaments.preview.seed", "seed", 1)
    );
    event.bracket_kind = BracketKind::Double;
    let (winners, losers) = preview::sample(&event, 6);
    assert_eq!(winners.len(), 4);
    assert_eq!(losers.len(), 4);
    assert!(losers[0].iter().all(|card| card.hidden));
    assert_eq!(losers[1].iter().filter(|card| !card.hidden).count(), 2);

    let mut m = entry("a", BracketSide::Winners, 1, 0);
    event.early_finish = Some(EarlyFinish {
        unplayed: Some(vec!["a".into()]),
        ..Default::default()
    });
    assert!(never_played(&event, &m));
    m.id = "b".into();
    assert!(!never_played(&event, &m));
    event.early_finish.as_mut().unwrap().unplayed = None;
    assert!(never_played(&event, &m));
    m.status = MatchStatus::Done;
    assert!(!never_played(&event, &m));
    m.team2 = Some(BYE.into());
    assert!(phantom(&m));
}

fn swiss_rounds_and_divisions() {
    let sw = BracketSide::Swiss;
    let mut one = entry("one", sw, 1, 0);
    one.status = MatchStatus::Done;
    one.winner = Some("a".into());
    one.loser = Some("b".into());
    let mut two = entry("two", sw, 1, 1);
    two.status = MatchStatus::Bye;
    two.team1 = Some("c".into());
    two.team2 = Some(BYE.into());
    let mut next = entry("next", sw, 2, 1);
    next.team1 = Some("a".into());
    next.team2 = Some("b".into());
    let mut top = entry("top", sw, 2, 0);
    top.team1 = Some("a".into());
    top.team2 = Some("c".into());
    let mut incomplete = entry("incomplete", sw, 1, 2);
    incomplete.winner = Some("d".into());
    let matches = [one, two, incomplete, next, top];
    let records = records_before(&matches, 2);
    assert_eq!(records["a"], Record(1, 0));
    assert_eq!(records["b"], Record(0, 1));
    assert_eq!(records["c"], Record(1, 0));
    assert!(!records.contains_key("d"));
    assert!(records_before(&matches, 1).is_empty());
    assert_eq!(
        record_pair(&records, &matches[3]),
        (Record(1, 0), Record(0, 1))
    );
    assert_eq!(swiss_group(&records, &matches[3]), Record(0, 1));
    let mut ordered = [&matches[3], &matches[4]];
    order_swiss(&mut ordered, &records);
    assert_eq!(ordered[0].id, "top");

    let mut event = Tourney {
        bracket_kind: BracketKind::Swiss,
        competition: Competition::Team,
        status: TourneyStatus::Finished,
        divisions: 2,
        teams: vec![team("c", 3, 2, 1), team("b", 2, 2, 1), team("a", 1, 1, 1)],
        ..Default::default()
    };
    assert_eq!(planned_swiss_rounds(&event), 2);
    event.swiss_rounds = 3;
    assert_eq!(planned_swiss_rounds(&event), 3);
    event.swiss_cuts = SwissCuts { wins: 3, losses: 3 };
    assert_eq!(planned_swiss_rounds(&event), 5);
    assert_eq!(swiss_divisions(&event), 2);
    let mut final_match = entry("final", BracketSide::GrandFinal, 1, 0);
    final_match.team1 = Some("b".into());
    final_match.team2 = Some("c".into());
    final_match.status = MatchStatus::Done;
    final_match.winner = Some("c".into());
    assert_eq!(division(&event, &final_match), 2);
    final_match.division = 1;
    assert_eq!(division(&event, &final_match), 1);
    final_match.division = 0;
    event.matches.push(final_match);
    let view = division_event(&event, 2);
    assert_eq!(view.teams.len(), 2);
    assert_eq!(view.matches.len(), 1);
    assert_eq!(view.champion_team_id.as_deref(), Some("c"));
    assert_eq!(opening_pairs(&event), vec![("a".into(), "b".into())]);
    event.planned_round_one = vec![("a".into(), "c".into())];
    assert_eq!(opening_pairs(&event), event.planned_round_one);
    let invalid = vec![("a".into(), "a".into())];
    assert_eq!(
        pairing_problems(&event, &invalid),
        (vec!["a"], vec!["c", "b"])
    );
    assert_eq!(
        pairing_problems(&event, &event.planned_round_one),
        (vec![], vec![])
    );
    assert!(!swiss_shows_bracket(&event));
}

fn pools_and_clock() {
    let mut event = Tourney {
        map_pools: vec![pool("default"), pool("round"), pool("match")],
        ..Default::default()
    };
    assert_eq!(
        round_pool(&event, BracketSide::Winners, 1, None).unwrap().1,
        PoolSource::Default
    );
    event.pool_assign = [("wb:2", "round"), ("match:m", "match")]
        .into_iter()
        .map(|(round, id)| PoolAssignment {
            round: round.into(),
            pool_id: id.into(),
        })
        .collect();
    assert_eq!(
        round_pool(&event, BracketSide::Winners, 2, Some("m")).map(|(p, s)| (p.id.as_str(), s)),
        Some(("match", PoolSource::Match))
    );
    assert_eq!(
        round_pool(&event, BracketSide::Winners, 2, None).unwrap().1,
        PoolSource::Round
    );
    assert_eq!(
        round_pool(&event, BracketSide::ThirdPlace, 3, None)
            .unwrap()
            .1,
        PoolSource::Semis
    );
    assert_eq!(clock(0), "0:00");
    assert_eq!(clock(65), "1:05");
    assert_eq!(elimination::replay_uid("faf://1234"), Some(1234));
    assert_eq!(elimination::replay_uid("unknown"), None);
}

#[test]
fn presentation() {
    elimination_layout();
    preview_and_early_finish();
    swiss_rounds_and_divisions();
    pools_and_clock();
}

#[test]
fn tournament_swiss_playoff_labels_distinguish_final_and_third_place() {
    let winners = BracketSide::Winners;
    let third = BracketSide::ThirdPlace;
    let mut event = Tourney {
        bracket_kind: BracketKind::Swiss,
        stage_two_plan: Some(faf_domain::state::tourney::StageTwoPlan::default()),
        matches: vec![
            entry("a", winners, 1, 0),
            entry("b", winners, 2, 0),
            entry("c", third, 2, 0),
        ],
        ..Default::default()
    };
    assert_eq!(
        matches::event_match_label(&event, &event.matches[1]),
        t("tournaments.playoffs.finalLabel")
    );
    assert_eq!(
        matches::event_match_label(&event, &event.matches[2]),
        t("tournaments.playoffs.thirdLabel")
    );
    event.stage_two_plan = None;
    assert_eq!(
        matches::event_match_label(&event, &event.matches[2]),
        matches::round_label(&event.matches[2])
    );
}

#[test]
fn match_labels_follow_the_web_short_codes() {
    use elimination::match_label;
    let (winners, losers) = (BracketSide::Winners, BracketSide::Losers);
    let single = Tourney {
        bracket_kind: BracketKind::Single,
        ..Default::default()
    };
    assert_eq!(match_label(&single, &entry("a", winners, 2, 0)), "R2 M1");
    let mut divided = entry("b", winners, 1, 0);
    divided.division = 2;
    assert_eq!(match_label(&single, &divided), "D2 R1 M1");
    assert_eq!(
        match_label(&single, &entry("c", BracketSide::ThirdPlace, 3, 0)),
        t("tournaments.bracket.thirdPlace")
    );

    let double = Tourney {
        bracket_kind: BracketKind::Double,
        ..Default::default()
    };
    assert_eq!(match_label(&double, &entry("d", winners, 1, 2)), "WB R1 M3");
    assert_eq!(match_label(&double, &entry("e", losers, 2, 0)), "LB R2 M1");
    assert_eq!(
        match_label(&double, &entry("f", BracketSide::GrandFinal, 4, 0)),
        t("tournaments.bracket.grandFinal")
    );
}

#[test]
fn swiss_playoff_match_labels_name_the_stage() {
    use elimination::match_label;
    let winners = BracketSide::Winners;
    let playoffs = t("tournaments.swiss.playoffs");
    let mut event = Tourney {
        bracket_kind: BracketKind::Swiss,
        stage_two_plan: Some(faf_domain::state::tourney::StageTwoPlan::default()),
        matches: vec![entry("a", winners, 1, 0), entry("b", winners, 2, 0)],
        ..Default::default()
    };
    assert_eq!(
        match_label(&event, &event.matches[0]),
        format!("{playoffs} R1 M1")
    );
    assert_eq!(
        match_label(&event, &event.matches[1]),
        t("tournaments.playoffs.finalLabel")
    );
    assert_eq!(
        match_label(&event, &entry("g", BracketSide::GrandFinal, 3, 0)),
        t("tournaments.swiss.final")
    );

    event.stage_two_plan = Some(faf_domain::state::tourney::StageTwoPlan {
        double: true,
        ..Default::default()
    });
    assert_eq!(
        match_label(&event, &event.matches[1]),
        format!("{playoffs} WB R2 M1")
    );
    assert_eq!(
        match_label(&event, &entry("h", BracketSide::Losers, 1, 1)),
        format!("{playoffs} LB R1 M2")
    );
    assert_eq!(
        match_label(&event, &entry("i", BracketSide::GrandFinal, 3, 0)),
        t("tournaments.bracket.grandFinal")
    );

    // A Swiss event with no playoffs names its last match the final.
    event.stage_two_plan = None;
    assert_eq!(
        match_label(&event, &entry("j", BracketSide::GrandFinal, 5, 0)),
        t("tournaments.swiss.final")
    );
}

#[test]
fn deciders_and_qualifying_brackets_are_named_as_the_web_names_them() {
    use elimination::match_label;
    let single = Tourney {
        bracket_kind: BracketKind::Single,
        ..Default::default()
    };
    let decider = t("tournaments.bracket.decider");
    assert_eq!(
        match_label(&single, &entry("a", BracketSide::Decider, 1, 1)),
        format!("{decider} 2")
    );
    assert_eq!(
        match_label(&single, &entry("b", BracketSide::QualifierWinners, 2, 0)),
        "Q R2 M1"
    );
    let mut losers = entry("c", BracketSide::QualifierLosers, 1, 2);
    losers.division = 1;
    assert_eq!(match_label(&single, &losers), "D1 Q LB R1 M3");
    // A qualifying bracket ends where the playoffs begin, not in a final.
    assert_eq!(
        presentation::column_key(&single, BracketSide::QualifierWinners, 3, 3),
        "tournaments.bracket.round"
    );
}

#[test]
fn qualifying_brackets_read_above_the_playoffs_and_deciders_apart() {
    let matches = [
        entry("w", BracketSide::Winners, 1, 0),
        entry("q", BracketSide::QualifierWinners, 1, 0),
        entry("d", BracketSide::Decider, 1, 0),
        entry("l", BracketSide::QualifierLosers, 1, 0),
    ];
    let sides: Vec<BracketSide> = presentation::columns(&matches)
        .iter()
        .map(|side| side[0].side)
        .collect();
    assert_eq!(
        sides,
        [
            BracketSide::QualifierWinners,
            BracketSide::QualifierLosers,
            BracketSide::Winners,
            BracketSide::Decider,
        ]
    );
}

#[test]
fn deciders_without_a_pool_play_the_last_swiss_rounds() {
    use faf_domain::state::tourney::PoolAssignment;
    let event = Tourney {
        matches: vec![
            entry("s1", BracketSide::Swiss, 1, 0),
            entry("s3", BracketSide::Swiss, 3, 0),
            entry("d", BracketSide::Decider, 1, 0),
        ],
        map_pools: vec![pool("first"), pool("late")],
        pool_assign: vec![PoolAssignment {
            round: "sw:3".into(),
            pool_id: "late".into(),
        }],
        ..Default::default()
    };
    let (found, _) = presentation::round_pool(&event, BracketSide::Decider, 1, None).unwrap();
    assert_eq!(found.id, "late");
}

#[test]
fn a_running_veto_is_read_again_as_often_as_the_reader_waits_on_it() {
    use crate::views::tournaments::event_frame::sections::matches::refresh_delay;
    use faf_domain::state::tourney::MatchVeto;
    use std::time::Duration;
    let mut running = entry("m", BracketSide::Winners, 1, 0);
    running.team1 = Some("t1".into());
    running.team2 = Some("t2".into());
    running.veto = Some(MatchVeto::default());
    let event = |viewer_team: Option<&str>, organiser: bool, m: TourneyMatch| {
        let mut event = Tourney {
            status: TourneyStatus::Running,
            matches: vec![m],
            ..Default::default()
        };
        event.veto.enabled = true;
        event.viewer.member_team_id = viewer_team.map(str::to_owned);
        event.viewer.organiser = organiser;
        event
    };
    let turn = Some(Duration::from_secs(5));
    let watch = Some(Duration::from_secs(30));
    assert_eq!(
        refresh_delay(&event(Some("t2"), false, running.clone())),
        turn
    );
    assert_eq!(refresh_delay(&event(None, true, running.clone())), turn);
    assert_eq!(
        refresh_delay(&event(Some("t3"), false, running.clone())),
        watch
    );
    assert_eq!(refresh_delay(&event(None, false, running.clone())), watch);

    let mut done = running.clone();
    done.veto = Some(MatchVeto {
        done: true,
        ..Default::default()
    });
    assert_eq!(refresh_delay(&event(Some("t1"), false, done)), None);
    let mut finished = running.clone();
    finished.status = MatchStatus::Done;
    assert_eq!(refresh_delay(&event(Some("t1"), false, finished)), None);
    let mut unknown = running.clone();
    unknown.team2 = None;
    assert_eq!(refresh_delay(&event(Some("t1"), false, unknown)), None);
    let mut off = event(Some("t1"), false, running);
    off.veto.enabled = false;
    assert_eq!(refresh_delay(&off), None);
    let draft = Tourney {
        status: TourneyStatus::Draft,
        ..Default::default()
    };
    assert_eq!(refresh_delay(&draft), turn);
    let signup = Tourney {
        status: TourneyStatus::Signup,
        ..Default::default()
    };
    assert_eq!(refresh_delay(&signup), None);
}
