use super::*;
use pons::bidding::agreements::Agreements;

fn calls(s: &str) -> Vec<Call> {
    s.split_whitespace()
        .map(|c| nt::call(c).expect("a call"))
        .collect()
}

#[test]
fn classes_and_realisations_agree() {
    // Two leading passes (N, E), then S opens: N and E are passed hands, S and W not.
    assert_eq!(class_of(0, 2), Class::Seat(1));
    assert_eq!(class_of(2, 2), Class::Seat(3));
    assert_eq!(class_of(4, 2), Class::Passed(true, false));
    assert_eq!(class_of(5, 2), Class::Passed(true, false));
    assert_eq!(class_of(3, 2), Class::Passed(false, true));
    for key in [
        (calls("1H P"), Class::Passed(true, false)),
        (calls("1H P"), Class::Passed(false, false)),
        (calls(""), Class::Seat(4)),
        (calls("1NT"), Class::Passed(false, true)),
    ] {
        let full = realise(&key).expect("realisable");
        let lead = full.iter().take_while(|&&c| c == Call::Pass).count();
        let lead = lead.min(full.len() - key.0.len());
        assert_eq!(class_of(full.len(), lead), key.1, "{key:?}");
        assert_eq!(&full[lead..], &key.0[..]);
    }
}

#[test]
fn artificial_openings_are_alerted() {
    let p = pons::american(&Agreements::default()).bind();
    let ms = meanings(&p, &[], AbsoluteVulnerability::NONE);
    let find = |c: &str| ms.iter().find(|m| m["call"] == c);
    let two_clubs = find("2C").expect("2♣ is read");
    assert_eq!(two_clubs["class"], "artificial");
    assert_eq!(two_clubs["alert"], true);
    let one_nt = find("1NT").expect("1NT is read");
    assert_eq!(one_nt["class"], "natural");
    assert!(one_nt["alert"].is_null());
    // 1NT promises a range of HCP.
    let promise = &one_nt["hand"][0]["promise"];
    let hcp = promise["all"]
        .as_array()
        .and_then(|a| a.iter().find(|p| p["range"] == "hcp"))
        .expect("an HCP range");
    assert!(hcp["min"].as_u64() >= Some(14) && hcp["max"].as_u64() <= Some(18));
}

#[test]
fn merging_keeps_conditions_exact() {
    let rule = |when: Value| json!({"when": when, "calls": [{"call": "1NT"}]});
    let a = rule(json!({"auction": [], "seat": [1]}));
    let b = rule(json!({"auction": [], "seat": [2]}));
    let c = rule(json!({"auction": ["1H", "P"], "passedHand": {"self": true, "partner": false}}));
    let d = rule(json!({"auction": ["1H", "P"], "passedHand": {"self": false, "partner": false}}));
    let e = rule(json!({"auction": ["1H", "P"], "passedHand": {"self": true, "partner": true}}));
    let merged = merge_all(vec![a, b, c, d, e]);
    assert_eq!(merged.len(), 3, "{merged:#?}");
    assert_eq!(merged[0]["when"]["seat"], json!([1, 2]));
    // (T,F) ∪ (F,F) = partner unpassed; adding (T,T) is not a product: it stays apart.
    assert_eq!(merged[1]["when"]["passedHand"], json!({"partner": false}));
    // Different calls never merge.
    let x = json!({"when": {"auction": [], "seat": [1]}, "calls": [{"call": "1C"}]});
    let y = json!({"when": {"auction": [], "seat": [2]}, "calls": [{"call": "1D"}]});
    assert_eq!(merge_all(vec![x, y]).len(), 2);
}

#[test]
fn definitions_replace_repeated_promises() {
    let promise =
        json!({"all": [{"range": "hcp", "min": 15, "max": 17}, {"range": {"len": "S"}, "max": 4}]});
    let m = json!({"call": "1NT", "hand": [{"id": "shown", "promise": promise}]});
    let rules: Vec<Value> = (0..5)
        .map(|i| json!({"when": {"auction": [], "seat": [i % 4 + 1]}, "calls": [m]}))
        .collect();
    let (rules, defs) = define(rules, 400);
    assert_eq!(defs.len(), 1);
    assert_eq!(defs["h1"]["pred"], promise);
    assert_eq!(defs["h1"]["render"], "15–17 HCP, ≤4♠");
    assert!(
        rules
            .iter()
            .all(|r| r["calls"][0]["hand"][0]["promise"] == json!({"def": "h1"}))
    );
    // No room for definitions: promises stay inline.
    let (rules, defs) = define(rules_of(&m), 0);
    assert!(defs.is_empty());
    assert_eq!(rules[0]["calls"][0]["hand"][0]["promise"], promise);
}

fn rules_of(m: &Value) -> Vec<Value> {
    vec![json!({"when": {"auction": []}, "calls": [m]}); 5]
}
