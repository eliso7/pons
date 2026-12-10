use super::*;

#[test]
fn calls_round_trip() {
    for s in ["P", "X", "XX", "1C", "1NT", "3H", "7NT", "7S"] {
        assert_eq!(call_str(call(s).unwrap()), s);
    }
    for s in ["", "0C", "8C", "1N", "1", "PASS", "1NTX"] {
        assert!(call(s).is_none(), "{s}");
    }
}

#[test]
fn cards_round_trip() {
    for s in ["SA", "HT", "D7", "C2", "SK"] {
        assert_eq!(card_str(card(s).unwrap()), s);
    }
    for s in ["S1", "XA", "SAK", "", "s2"] {
        assert!(card(s).is_none(), "{s}");
    }
}

#[test]
fn hands_round_trip() {
    let v: Value = serde_json::from_str(r#"{"S":"AKQ2","H":"KJ3","D":"","C":"765432"}"#).unwrap();
    let h = hand(&v).unwrap();
    assert_eq!(h.len(), 13);
    assert_eq!(hand_value(h), v);
}
