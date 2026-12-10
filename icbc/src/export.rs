//! Export a pons system as a BDL convention card (`bdl` 0.1-draft)
//!
//! The card is built from pons's own **readings** of its calls: for an auction
//! and a call, [`Partnership::infer`] gives what the caller has shown once the
//! call is made (a box over HCP, points, support points, suit lengths and suit
//! HCP), whether a live book rule with an effect made it, and whether that
//! rule alerts it (artificial). A call is exported when it narrows what the
//! caller had shown, or is an authored artificial call; its promise is the
//! whole box, so it repeats what the caller's earlier calls showed. That is
//! redundant, not wrong: a promise is a necessary condition on the hand.
//!
//! Which auctions: the positions pons actually reaches in self-play (a
//! `--bid-out` corpus), most frequent first, until the rule budget is spent.
//! At each position every authored call is exported, not just the one played.
//!
//! BDL matches an auction from the opening (leading passes are not part of the
//! pattern), so each position becomes one rule per distinct reading, keyed by:
//!
//! - `seat` while no one has opened;
//! - `passedHand` (self, partner) afterwards;
//! - `vul` (we, they), only where the readings differ by vulnerability.
//!
//! What a BDL promise says and pons's readings do not: points, support
//! points and fifths have no BDL name, so they are carried as the HCP bounds
//! they imply (points are HCP plus an upgrade of 0–2, so `p..q` points gives
//! `p-2..q` HCP; support points are never below HCP, so only their maximum is
//! used). Forcing status is not part of pons's readings: artificial calls are
//! marked forcing for one round and natural ones non-forcing, and the card's
//! description says so.

use crate::notation as nt;
use contract_bridge::auction::{Auction, Call};
use contract_bridge::{AbsoluteVulnerability, Seat, Suit};
use pons::bidding::context::relative;
use pons::bidding::{Envelope, Partnership, Relative};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// The condition a position is read under, besides the auction from the opening
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    /// No one has opened: the caller's seat counted from the dealer (1–4)
    Seat(u8),
    /// After the opening: has the caller passed, has partner passed
    Passed(bool, bool),
}

/// One position: the auction from the opening, and its class
type Key = (Vec<Call>, Class);

const SUITS: [(Suit, &str); 4] = [
    (Suit::Clubs, "C"),
    (Suit::Diamonds, "D"),
    (Suit::Hearts, "H"),
    (Suit::Spades, "S"),
];

/// The class of the call at `index` of an auction whose first `lead` calls are passes
fn class_of(index: usize, lead: usize) -> Class {
    if index <= lead {
        return Class::Seat(u8::try_from(index + 1).unwrap_or(4).min(4));
    }
    let passed = |offset: usize| (0..lead).any(|i| i % 4 == (index + offset) % 4);
    Class::Passed(passed(0), passed(2))
}

/// A full auction (dealer North) realising a position: leading passes, then the auction
fn realise(key: &Key) -> Option<Vec<Call>> {
    let (from_open, class) = key;
    let lead = match *class {
        Class::Seat(s) => usize::from(s) - 1,
        Class::Passed(me, partner) => {
            // The fewest leading passes giving the caller and partner these passed states.
            (0..4).find(|&lead| {
                class_of(lead + from_open.len(), lead) == Class::Passed(me, partner)
            })?
        }
    };
    let mut calls = vec![Call::Pass; lead];
    calls.extend_from_slice(from_open);
    Some(calls)
}

/// The absolute vulnerability that makes the caller at `index` (dealer North)
/// vulnerable as `we` and its opponents as `they`
fn absolute(index: usize, we: bool, they: bool) -> AbsoluteVulnerability {
    let ns_caller = index.is_multiple_of(2);
    let (ns, ew) = if ns_caller { (we, they) } else { (they, we) };
    match (ns, ew) {
        (false, false) => AbsoluteVulnerability::NONE,
        (true, false) => AbsoluteVulnerability::NS,
        (false, true) => AbsoluteVulnerability::EW,
        (true, true) => AbsoluteVulnerability::ALL,
    }
}

fn range(term: Value, min: u8, max: u8, cap: u8) -> Option<Value> {
    let mut r = serde_json::Map::new();
    r.insert("range".into(), term);
    if min > 0 {
        r.insert("min".into(), json!(min));
    }
    if max < cap {
        r.insert("max".into(), json!(max));
    }
    (r.len() > 1).then_some(Value::Object(r))
}

/// One reading box as a BDL predicate (`None`: nothing shown)
fn box_pred(e: &Envelope) -> Option<Value> {
    let s = &e.strength;
    // HCP bounds implied by every strength gauge.
    let mut lo = s.hcp.min.max(s.points.min.saturating_sub(2));
    let mut hi = s.hcp.max.min(s.points.max);
    for sp in s.support_points {
        hi = hi.min(sp.max);
    }
    if lo > hi {
        // Gauges that disagree: keep the crisp HCP reading alone.
        (lo, hi) = (s.hcp.min, s.hcp.max);
    }
    let mut parts: Vec<Value> = Vec::new();
    parts.extend(range(json!("hcp"), lo, hi, 37));
    for (suit, name) in SUITS {
        let l = e.lengths[suit as usize];
        parts.extend(range(json!({"len": name}), l.min, l.max, 13));
    }
    for (suit, name) in SUITS {
        let h = s.suit_hcp[suit as usize];
        parts.extend(range(json!({"hcp": name}), h.min, h.max, 10));
    }
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(json!({"all": parts})),
    }
}

/// A reading as one BDL hand type (a catch-all when nothing is shown)
fn hand_types(shown: &Envelope) -> Value {
    let promise = box_pred(shown).unwrap_or_else(|| json!({"range": "hcp", "min": 0}));
    json!([{"id": "shown", "promise": promise}])
}

/// Every authored call at a position, under one vulnerability, as BDL call meanings
fn meanings(p: &Partnership, calls: &[Call], vul: AbsoluteVulnerability) -> Vec<Value> {
    let mut auction = Auction::new();
    for &c in calls {
        if auction.try_push(c).is_err() {
            return Vec::new();
        }
    }
    let index = calls.len();
    let caller = Seat::ALL[index % 4];
    let before = *p.infer(relative(vul, caller), calls).me();
    let mut out = Vec::new();
    for call in all_calls() {
        if auction.can_push(call).is_err() {
            continue;
        }
        let mut next = calls.to_vec();
        next.push(call);
        // Readings are relative to the side to act: before the call that is the
        // caller (`me`), after it the caller's left-hand opponent, to whom the
        // caller is the right-hand opponent.
        let to_act = Seat::ALL[next.len() % 4];
        let inf = p.infer(relative(vul, to_act), &next);
        let shown = *inf.get(Relative::Rho);
        let authored = inf.call_authored(index);
        if !authored && shown == before {
            // The call shows nothing pons's book does not already know: a floor call.
            continue;
        }
        let artificial = authored && inf.call_artificial(index);
        let mut m = json!({
            "call": nt::call_str(call),
            "class": if artificial { "artificial" } else { "natural" },
            "forcing": {"kind": if artificial { "oneRound" } else { "none" }},
            "hand": hand_types(&shown),
        });
        if artificial {
            m["alert"] = json!(true);
        }
        out.push(m);
    }
    out
}

fn all_calls() -> Vec<Call> {
    let mut v = vec![Call::Pass, Call::Double, Call::Redouble];
    for level in 1..=7 {
        for s in ["C", "D", "H", "S", "NT"] {
            v.extend(nt::call(&format!("{level}{s}")));
        }
    }
    v
}

fn when(key: &Key, vul: Option<(bool, bool)>) -> Value {
    let (from_open, class) = key;
    let mut w = json!({"auction": from_open.iter().map(|&c| nt::call_str(c)).collect::<Vec<_>>()});
    match *class {
        Class::Seat(s) => w["seat"] = json!([s]),
        Class::Passed(me, partner) => w["passedHand"] = json!({"self": me, "partner": partner}),
    }
    if let Some((we, they)) = vul {
        w["vul"] = json!({"we": we, "they": they});
    }
    w
}

/// Count the positions of a `--bid-out` corpus
fn positions(corpus: &str) -> HashMap<Key, usize> {
    let mut count = HashMap::new();
    for line in corpus.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let calls: Vec<Call> = v["calls"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.as_str().and_then(nt::call))
                    .collect()
            })
            .unwrap_or_default();
        let lead = calls.iter().take_while(|&&c| c == Call::Pass).count();
        // Every position where someone called (the auction's final passes included).
        for index in 0..calls.len() {
            let from_open = calls[lead.min(index)..index].to_vec();
            *count.entry((from_open, class_of(index, lead))).or_insert(0) += 1;
        }
    }
    count
}

/// The card's rules at one position, with how often the corpus reaches it
struct Group {
    n: usize,
    rules: Vec<Value>,
}

/// The readings at one position as rules: one without a `vul` condition when
/// every vulnerability reads alike, else one per vulnerability
fn group(p: &Partnership, key: &Key) -> Vec<Value> {
    let Some(calls) = realise(key) else {
        return Vec::new();
    };
    let index = calls.len();
    let by_vul: BTreeMap<(bool, bool), Vec<Value>> =
        [(false, false), (false, true), (true, false), (true, true)]
            .into_iter()
            .map(|(we, they)| ((we, they), meanings(p, &calls, absolute(index, we, they))))
            .collect();
    let first = by_vul.values().next().cloned().unwrap_or_default();
    if by_vul.values().all(|m| *m == first) {
        if first.is_empty() {
            return Vec::new();
        }
        return vec![json!({"when": when(key, None), "calls": first})];
    }
    by_vul
        .into_iter()
        .filter(|(_, ms)| !ms.is_empty())
        .map(|(vul, ms)| json!({"when": when(key, Some(vul)), "calls": ms}))
        .collect()
}

/// The boolean conditions of a rule (`passedHand` and `vul` fields)
const FLAGS: [(&str, &str); 4] = [
    ("passedHand", "self"),
    ("passedHand", "partner"),
    ("vul", "we"),
    ("vul", "they"),
];

/// Merge `b` into `a` when together they cover exactly one simpler condition:
/// the same seats and one flag of opposite values (the flag is dropped), or the
/// same flags and other seats (the seats are joined). Rules at one auction have
/// disjoint conditions, so a merge changes no meaning.
fn merge(a: &mut Value, b: &Value) -> bool {
    let (wa, wb) = (&a["when"], &b["when"]);
    if wa["auction"] != wb["auction"] || a["calls"] != b["calls"] {
        return false;
    }
    let differ: Vec<_> = FLAGS.iter().filter(|(o, k)| wa[o][k] != wb[o][k]).collect();
    let seats_equal = wa["seat"] == wb["seat"];
    match (differ.as_slice(), seats_equal) {
        ([(o, k)], true) if wa[o][k].is_boolean() && wb[o][k].is_boolean() => {
            let w = a["when"].as_object_mut().expect("a condition");
            let obj = w.get_mut(*o).and_then(Value::as_object_mut).expect("flags");
            obj.remove(*k);
            if obj.is_empty() {
                w.remove(*o);
            }
            true
        }
        ([], false) if wa["seat"].is_array() && wb["seat"].is_array() => {
            let mut seats: Vec<u64> = wa["seat"]
                .as_array()
                .into_iter()
                .chain(wb["seat"].as_array())
                .flatten()
                .filter_map(Value::as_u64)
                .collect();
            seats.sort_unstable();
            seats.dedup();
            a["when"]["seat"] = json!(seats);
            true
        }
        _ => false,
    }
}

/// Merge rules until no two can be merged
fn merge_all(mut rules: Vec<Value>) -> Vec<Value> {
    loop {
        let mut merged = false;
        let mut out: Vec<Value> = Vec::with_capacity(rules.len());
        for r in rules {
            if !out.iter_mut().any(|a| merge(a, &r)) {
                out.push(r);
            } else {
                merged = true;
            }
        }
        rules = out;
        if !merged {
            return rules;
        }
    }
}

/// Plain-text rendering of a promise the exporter wrote (a `range` or an `all` of ranges)
fn render(pred: &Value) -> String {
    let parts: Vec<&Value> = match pred["all"].as_array() {
        Some(a) => a.iter().collect(),
        None => vec![pred],
    };
    let symbol = |s: &str| match s {
        "S" => "♠",
        "H" => "♥",
        "D" => "♦",
        _ => "♣",
    };
    let bounds = |p: &Value| match (p["min"].as_u64(), p["max"].as_u64()) {
        (Some(a), Some(b)) if a == b => format!("{a}"),
        (Some(a), Some(b)) => format!("{a}–{b}"),
        (Some(a), None) => format!("{a}+"),
        (None, Some(b)) => format!("≤{b}"),
        (None, None) => "any".into(),
    };
    parts
        .iter()
        .map(|p| {
            let r = &p["range"];
            if let Some(s) = r["len"].as_str() {
                format!("{}{}", bounds(p), symbol(s))
            } else if let Some(s) = r["hcp"].as_str() {
                format!("{} HCP in {}", bounds(p), symbol(s))
            } else {
                format!("{} HCP", bounds(p))
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Move the most repeated promises into `definitions` (BDL allows 400) and
/// refer to them by name. Returns the rules and the definitions.
fn define(mut rules: Vec<Value>, max_defs: usize) -> (Vec<Value>, serde_json::Map<String, Value>) {
    let mut uses: HashMap<String, usize> = HashMap::new();
    for r in &rules {
        for m in r["calls"].as_array().into_iter().flatten() {
            for h in m["hand"].as_array().into_iter().flatten() {
                *uses.entry(h["promise"].to_string()).or_insert(0) += 1;
            }
        }
    }
    // Bytes saved: each use shrinks to a reference; the definition costs the text once more.
    const REF: usize = r#"{"def":"h000"}"#.len();
    let mut ranked: Vec<(String, isize)> = uses
        .into_iter()
        .map(|(text, n)| {
            let saved =
                n as isize * (text.len() as isize - REF as isize) - (text.len() as isize * 2 + 30);
            (text, saved)
        })
        .filter(|(_, saved)| *saved > 0)
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked.truncate(max_defs);
    let names: HashMap<String, String> = ranked
        .iter()
        .enumerate()
        .map(|(i, (text, _))| (text.clone(), format!("h{}", i + 1)))
        .collect();
    let mut defs = serde_json::Map::new();
    for r in &mut rules {
        for m in r["calls"].as_array_mut().into_iter().flatten() {
            for h in m["hand"].as_array_mut().into_iter().flatten() {
                let text = h["promise"].to_string();
                if let Some(name) = names.get(&text) {
                    if !defs.contains_key(name) {
                        let pred = h["promise"].clone();
                        defs.insert(name.clone(), json!({"pred": pred, "render": render(&pred)}));
                    }
                    h["promise"] = json!({"def": name});
                }
            }
        }
    }
    (rules, defs)
}

/// The card's rules and definitions from the first groups, with ids
fn assemble(groups: &[Group], max_defs: usize) -> (Vec<Value>, serde_json::Map<String, Value>) {
    let rules = merge_all(
        groups
            .iter()
            .flat_map(|g| g.rules.iter().cloned())
            .collect(),
    );
    let (mut rules, defs) = define(rules, max_defs);
    for (i, r) in rules.iter_mut().enumerate() {
        let calls = r["calls"].take();
        let when = r["when"].take();
        *r = json!({"id": format!("r{}", i + 1), "when": when, "calls": calls});
    }
    (rules, defs)
}

fn size(rules: &[Value], defs: &serde_json::Map<String, Value>) -> usize {
    rules.iter().map(|r| r.to_string().len() + 1).sum::<usize>()
        + Value::Object(defs.clone()).to_string().len()
        + 2000
}

/// Build the card. `max_rules` bounds the rules (BDL allows 2000), `max_bytes` the document.
pub fn export(
    p: &Partnership,
    corpus: &str,
    id: &str,
    title: &str,
    max_rules: usize,
    max_bytes: usize,
) -> Value {
    const MAX_DEFS: usize = 400;
    let counted = positions(corpus);
    let total: usize = counted.values().sum();
    let mut order: Vec<(Key, usize)> = counted.into_iter().collect();
    // Most frequent first; ties in a fixed order, so the card is reproducible.
    let text = |k: &Key| {
        (
            k.0.iter()
                .map(|&c| nt::call_str(c))
                .collect::<Vec<_>>()
                .join(" "),
            k.1,
        )
    };
    order.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| text(&a.0).cmp(&text(&b.0))));

    // Read positions until more rules than could ever fit (merging only lowers the count).
    let mut groups: Vec<Group> = Vec::new();
    let mut raw = 0usize;
    for (key, n) in &order {
        if raw >= 2 * max_rules {
            break;
        }
        let rules = group(p, key);
        if rules.is_empty() {
            continue;
        }
        raw += rules.len();
        groups.push(Group { n: *n, rules });
    }
    // The longest prefix of groups that fits both budgets.
    let fits = |k: usize| {
        let (rules, defs) = assemble(&groups[..k], MAX_DEFS);
        rules.len() <= max_rules && size(&rules, &defs) <= max_bytes
    };
    let (mut lo, mut hi) = (0usize, groups.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let kept = &groups[..lo];
    let (rules, defs) = assemble(kept, MAX_DEFS);
    let covered: usize = kept.iter().map(|g| g.n).sum();
    let share = if total == 0 {
        0.0
    } else {
        100.0 * covered as f64 / total as f64
    };
    let mut card = json!({
        "bdl": "0.1-draft",
        "kind": "card",
        "id": id,
        "version": env!("CARGO_PKG_VERSION"),
        "title": title,
        "description": format!(
            "Exported from pons's own readings of its calls (pons-icbc --export-bdl). {} auction positions, \
             the most frequent in a self-play corpus, covering {share:.1}% of the corpus's calls; elsewhere calls are undiscussed. \
             Each hand type is one box of pons's reading; the most repeated boxes are named definitions (h1, h2, …). \
             Points, support points and fifths are given as the HCP bounds they imply. \
             Forcing status is not part of pons's readings: artificial calls are shown as forcing for one round, natural calls as non-forcing.",
            kept.len()
        ),
        "rules": rules,
    });
    if !defs.is_empty() {
        card["definitions"] = Value::Object(defs);
    }
    card
}

#[cfg(test)]
mod tests;
