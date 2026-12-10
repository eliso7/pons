use super::*;
use serde_json::json;

fn c(s: &str) -> Call {
    nt::call(s).expect("a call")
}

fn calls(s: &str) -> Vec<Call> {
    s.split_whitespace().map(c).collect()
}

fn card() -> Card {
    Card::load(&json!({
        "rules": [
            {"id": "open1", "when": {"auction": [], "seat": [1, 2]},
             "calls": [{"call": "1NT", "class": "natural"}, {"call": "2C", "class": "artificial", "alert": true}]},
            {"id": "open3", "when": {"auction": [], "seat": [3]},
             "calls": [{"call": "1NT", "class": "natural", "x-note": "light"}]},
            {"id": "nt", "when": {"auction": ["1NT", "P"], "passedHand": {"self": false, "partner": false}},
             "calls": [{"call": "2C", "class": "artificial", "alert": true}, {"call": "2D", "class": "artificial", "announce": "transfer"}]},
            {"id": "ntv", "when": {"auction": ["1NT", "P"], "passedHand": {"self": true}, "vul": {"we": true}},
             "calls": [{"call": "2C", "class": "artificial"}]},
            {"id": "low", "priority": -1, "exclusive": false, "when": {"auction": ["1NT", "P"]},
             "calls": [{"call": "3NT", "class": "natural"}]}
        ]
    }))
    .expect("a supported card")
}

#[test]
fn seat_conditions_apply_before_the_opening() {
    let k = card();
    let none = AbsoluteVulnerability::NONE;
    let m = k.meaning(Seat::North, none, &[], c("1NT")).expect("seat 1");
    assert_eq!(m.rule, "open1");
    let m = k
        .meaning(Seat::North, none, &calls("P P"), c("1NT"))
        .expect("seat 3");
    assert_eq!(m.rule, "open3");
    // Seat 3's rule is exclusive and does not define 2♣: undiscussed.
    assert!(
        k.meaning(Seat::North, none, &calls("P P"), c("2C"))
            .is_none()
    );
    assert!(
        k.meaning(Seat::North, none, &calls("P P P"), c("1NT"))
            .is_none()
    );
}

#[test]
fn passed_hands_and_vulnerability() {
    let k = card();
    let m = k
        .meaning(
            Seat::East,
            AbsoluteVulnerability::NONE,
            &calls("1NT P"),
            c("2C"),
        )
        .expect("unpassed responder");
    assert_eq!((m.rule, m.disclosure()), ("nt", Some("alert")));
    let m = k
        .meaning(
            Seat::East,
            AbsoluteVulnerability::NONE,
            &calls("1NT P"),
            c("2D"),
        )
        .expect("transfer");
    assert_eq!(m.disclosure(), Some("announce"));
    // Dealer North: N P, E P, S 1NT, W P; North to act, a passed hand, partner South not.
    let before = calls("P P 1NT P");
    let m = k
        .meaning(Seat::North, AbsoluteVulnerability::NS, &before, c("2C"))
        .expect("passed responder, vulnerable");
    assert_eq!((m.rule, m.disclosure()), ("ntv", None));
    // Not vulnerable: ntv fails, nt needs an unpassed hand, low does not define 2♣.
    assert!(
        k.meaning(Seat::North, AbsoluteVulnerability::EW, &before, c("2C"))
            .is_none()
    );
    // The non-exclusive fallback still defines 3NT.
    let m = k
        .meaning(Seat::North, AbsoluteVulnerability::EW, &before, c("3NT"))
        .expect("fallback");
    assert_eq!(m.rule, "low");
}

#[test]
fn unsupported_features_are_refused() {
    for when in [
        json!({"auction": ["1$x"]}),
        json!({"auction": ["1NT"], "tail": ["P"]}),
        json!({"auction": [{"anyOf": ["1C", "1D"]}]}),
        json!({"seat": [1]}),
    ] {
        let card = json!({"rules": [{"id": "r", "when": when, "calls": []}]});
        assert!(Card::load(&card).is_err(), "{card}");
    }
    let asks = json!({"rules": [{"id": "r", "when": {"auction": []},
        "calls": [{"call": "4NT", "asks": {"kind": "keycards"}}]}]});
    assert!(Card::load(&asks).is_err());
}
