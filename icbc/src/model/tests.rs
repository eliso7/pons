use super::*;
use serde_json::json;

fn hand(s: &str) -> Hand {
    // ♠.♥.♦.♣
    let parts: Vec<&str> = s.split('.').collect();
    nt::hand(&json!({"S": parts[0], "H": parts[1], "D": parts[2], "C": parts[3]})).expect("a hand")
}

fn pred(v: Value) -> Pred {
    envelope(&json!({"hand": [{"id": "t", "promise": v}]}), &Map::new())
}

#[test]
fn features_and_ranges() {
    // 13 HCP, 4=3=3=3.
    let h = hand("AK32.Q32.K32.J32");
    assert_eq!(
        pred(json!({"range": "hcp", "min": 12, "max": 14})).eval(h),
        Some(true)
    );
    assert_eq!(
        pred(json!({"range": "hcp", "min": 14})).eval(h),
        Some(false)
    );
    assert_eq!(
        pred(json!({"range": {"len": "S"}, "min": 4})).eval(h),
        Some(true)
    );
    assert_eq!(
        pred(json!({"range": {"hcp": "S"}, "min": 7, "max": 7})).eval(h),
        Some(true)
    );
    assert_eq!(
        pred(json!({"range": "controls", "min": 4, "max": 4})).eval(h),
        Some(true)
    );
    assert_eq!(pred(json!({"has": "S", "rank": "K"})).eval(h), Some(true));
    assert_eq!(pred(json!({"has": "H", "rank": "A"})).eval(h), Some(false));
    assert_eq!(
        pred(json!({"cmp": [{"len": "S"}, ">", {"len": "H"}]})).eval(h),
        Some(true)
    );
    assert_eq!(pred(json!({"shape": "4333"})).eval(h), Some(true));
    assert_eq!(
        pred(json!({"shape": ["5332", "4=3=3=3"]})).eval(h),
        Some(true)
    );
    assert_eq!(pred(json!({"shape": "3=4=3=3"})).eval(h), Some(false));
    assert_eq!(pred(json!({"shape": "4xxx"})).eval(h), Some(true));
}

#[test]
fn unknown_never_rejects() {
    let h = hand("AK32.Q32.K32.J32");
    let losers = json!({"range": "losers", "max": 7});
    assert_eq!(pred(losers.clone()).eval(h), None);
    // Unknown ∧ false = false; unknown ∨ true = true; ¬unknown = unknown.
    assert_eq!(
        pred(json!({"all": [losers, {"range": "hcp", "min": 20}]})).eval(h),
        Some(false)
    );
    assert_eq!(
        pred(json!({"any": [{"range": "losers"}, true]})).eval(h),
        Some(true)
    );
    assert_eq!(pred(json!({"not": {"range": "losers"}})).eval(h), None);
    assert_eq!(
        pred(json!({"range": {"len": "@agreed"}, "min": 3})).eval(h),
        None
    );
}

#[test]
fn definitions_quantifiers_and_denials() {
    let defs = json!({
        "major5": {"params": {"s": "suit"}, "pred": {"range": {"len": {"param": "s"}}, "min": 5}},
        "long": {"pred": {"suits": "majors", "as": "m", "where": {"range": {"len": "$m"}, "min": 5}, "need": "any"}},
        "strong": {"pred": {"range": "hcp", "min": 16}}
    });
    let defs = defs.as_object().unwrap();
    let h = hand("AKJ32.Q32.K3.J32");
    let m =
        json!({"hand": [{"id": "t", "promise": {"def": "long"}, "denies": [{"def": "strong"}]}]});
    assert_eq!(envelope(&m, defs).eval(h), Some(true));
    let strong = hand("AKJ32.AQ2.K3.J32");
    assert_eq!(envelope(&m, defs).eval(strong), Some(false));
    // A parameter that is not a suit variable is unknown, not an error.
    let m = json!({"hand": [{"id": "t", "promise": {"def": "major5", "args": {"s": "S"}}}]});
    assert_eq!(envelope(&m, defs).eval(h), None);
    // Several hand types: any of them.
    let m = json!({"hand": [
        {"id": "a", "promise": {"range": "hcp", "min": 20}},
        {"id": "b", "promise": {"range": {"len": "S"}, "min": 5}}
    ]});
    assert_eq!(envelope(&m, defs).eval(h), Some(true));
}

#[test]
fn the_opponents_are_learned_from_the_record() {
    let mut o = Opponents::default();
    o.start("t-them", &Value::Null);
    // N deals; the opponents sit E-W at the first table and N-S at the second.
    let mut hands = Map::new();
    for (seat, h) in [
        ("N", "AK32.Q32.K32.J32"),
        ("E", "QJT98.AK4.A4.432"),
        ("S", "7654.J765.765.76"),
        ("W", ".T98.QJT9.AKQT98"),
    ] {
        let p: Vec<&str> = h.split('.').collect();
        hands.insert(
            seat.into(),
            json!({"S": p[0], "H": p[1], "D": p[2], "C": p[3]}),
        );
    }
    let record = json!({
        "dealer": "N",
        "vul": "None",
        "hands": hands,
        "tables": [
            {"teams": {"NS": "t-us", "EW": "t-them"}, "calls": [{"call": "1NT"}, {"call": "2S"}]},
            {"teams": {"NS": "t-them", "EW": "t-us"}, "calls": [{"call": "1C"}, {"call": "1S"}]}
        ]
    });
    let after_2s = |o: &Opponents| {
        o.reading(
            Seat::North,
            AbsoluteVulnerability::NONE,
            &[nt::call("1NT").unwrap()],
            nt::call("2S").unwrap(),
        )
    };
    o.learn(&record, |_, _, _, _| false);
    // One sighting is not enough to read a situation.
    assert!(after_2s(&o).is_none());
    o.learn(&record, |_, _, _, _| false);
    // E's 2♠ over 1NT, at the same position: read as a hand like E's, faintly.
    let (read, source) = o
        .reading(
            Seat::North,
            AbsoluteVulnerability::NONE,
            &[nt::call("1NT").unwrap()],
            nt::call("2S").unwrap(),
        )
        .expect("seen twice");
    assert_eq!(source, Source::Learned);
    assert_eq!(read.eval(hand("KQJ98.AK4.A4.432")), Some(true));
    // E held five spades: four or more are required, and 11 to 17 HCP.
    assert_eq!(read.eval(hand("K9.AK4.A432.5432")), Some(false));
    assert_eq!(read.eval(hand("QJ98.4.432.65432")), Some(false));
    assert_eq!(read.eval(hand("QJ98.AK4.Q432.32")), Some(true));
    // Our own side's calls (N's 1♣ at the second table is theirs, E's 1♠ ours) are kept apart.
    let first = |c: &str| {
        o.reading(
            Seat::North,
            AbsoluteVulnerability::NONE,
            &[],
            nt::call(c).unwrap(),
        )
    };
    assert!(first("1C").is_some());
    assert!(first("1NT").is_none());
    // Where pons's own reading admitted the hands, it stands: no reading of the model.
    let mut right = Opponents::default();
    right.start("t-them", &Value::Null);
    right.learn(&record, |_, _, _, _| true);
    right.learn(&record, |_, _, _, _| true);
    assert!(after_2s(&right).is_none());
    // A coarse situation needs four sightings.
    assert!(
        o.reading(
            Seat::North,
            AbsoluteVulnerability::NONE,
            &[nt::call("1D").unwrap()],
            nt::call("2S").unwrap()
        )
        .is_none()
    );
}
