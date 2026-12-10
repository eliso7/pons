//! The partnership's registered BDL card, for alerting and explaining (Standard)
//!
//! The director computes a call's meaning with BDL `disclose`: the rules whose
//! `when` matches the position, in priority order, the first definition of a
//! call winning; an exclusive rule (the default) ends the search. This module
//! does the same for the subset of BDL the exporter ([`crate::export`])
//! writes: literal auctions from the opening, with `seat`, `passedHand` and
//! `vul` conditions, and literal calls. A card using anything else (patterns,
//! `tail`, `state`, `theirs`, asks, transfers) is refused at load rather
//! than read differently from the director.

use crate::notation as nt;
use contract_bridge::auction::Call;
use contract_bridge::{AbsoluteVulnerability, Seat};
use serde_json::Value;

struct Rule {
    id: String,
    priority: f64,
    exclusive: bool,
    auction: Vec<Call>,
    seat: Option<Vec<u64>>,
    passed: (Option<bool>, Option<bool>),
    vul: (Option<bool>, Option<bool>),
    calls: Vec<(Call, Value)>,
}

/// A loaded card: its rules in the order BDL tries them
pub struct Card {
    rules: Vec<Rule>,
}

/// What the card says about one call
pub struct Meaning<'a> {
    pub rule: &'a str,
    pub meaning: &'a Value,
}

impl Meaning<'_> {
    /// The disclosure the call needs: `alert`, `announce`, or none
    pub fn disclosure(&self) -> Option<&'static str> {
        if self.meaning["alert"] == Value::Bool(true) {
            Some("alert")
        } else if !self.meaning["announce"].is_null() {
            Some("announce")
        } else {
            None
        }
    }
}

fn flag(v: &Value, key: &str) -> Result<Option<bool>, String> {
    match &v[key] {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(*b)),
        other => Err(format!("{key}: {other} is not a boolean")),
    }
}

fn literal(token: &Value) -> Result<Call, String> {
    token
        .as_str()
        .and_then(nt::call)
        .ok_or_else(|| format!("auction token {token} is not a literal call"))
}

fn rule(r: &Value) -> Result<Rule, String> {
    let id = r["id"].as_str().unwrap_or("").to_owned();
    let w = &r["when"];
    let supported = ["auction", "seat", "passedHand", "vul"];
    if let Some(k) = w
        .as_object()
        .and_then(|o| o.keys().find(|k| !supported.contains(&k.as_str())))
    {
        return Err(format!("rule {id}: condition {k} is not supported"));
    }
    let auction = match &w["auction"] {
        Value::Null => return Err(format!("rule {id}: no auction pattern")),
        a => a
            .as_array()
            .ok_or(format!("rule {id}: auction is not a list"))?
            .iter()
            .map(literal)
            .collect::<Result<_, _>>()
            .map_err(|e| format!("rule {id}: {e}"))?,
    };
    let seat = w["seat"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_u64).collect());
    let passed = (
        flag(&w["passedHand"], "self")?,
        flag(&w["passedHand"], "partner")?,
    );
    let vul = (flag(&w["vul"], "we")?, flag(&w["vul"], "they")?);
    let mut calls = Vec::new();
    for m in r["calls"].as_array().into_iter().flatten() {
        let call = m["call"]
            .as_str()
            .and_then(nt::call)
            .ok_or(format!("rule {id}: call {} is not literal", m["call"]))?;
        if !m["asks"].is_null() || !m["transfer"].is_null() {
            return Err(format!("rule {id}: asks and transfers are not supported"));
        }
        calls.push((call, m.clone()));
    }
    Ok(Rule {
        priority: r["priority"].as_f64().unwrap_or(0.0),
        exclusive: r["exclusive"] != Value::Bool(false),
        id,
        auction,
        seat,
        passed,
        vul,
        calls,
    })
}

fn side_vul(vul: AbsoluteVulnerability, seat: Seat) -> bool {
    let ns = matches!(seat, Seat::North | Seat::South);
    vul.contains(if ns {
        AbsoluteVulnerability::NS
    } else {
        AbsoluteVulnerability::EW
    })
}

impl Card {
    /// Load a card (modules already expanded, as `match.start` sends it)
    pub fn load(card: &Value) -> Result<Self, String> {
        let mut rules = card["rules"]
            .as_array()
            .ok_or("the card has no rules")?
            .iter()
            .map(rule)
            .collect::<Result<Vec<_>, _>>()?;
        // Priority first, then listing order (a stable sort keeps it).
        rules.sort_by(|a, b| b.priority.total_cmp(&a.priority));
        Ok(Self { rules })
    }

    /// The card's meaning of `call` made after `before` (dealer, vulnerability as dealt)
    pub fn meaning(
        &self,
        dealer: Seat,
        vul: AbsoluteVulnerability,
        before: &[Call],
        call: Call,
    ) -> Option<Meaning<'_>> {
        let seat_of = |i: usize| Seat::ALL[(dealer as usize + i) % 4];
        let actor = seat_of(before.len());
        let open = before.iter().position(|&c| c != Call::Pass);
        let from_open = open.map_or(&[][..], |i| &before[i..]);
        // A player has passed in hand when their first call was a pass before the opening.
        let passed_hand = |s: Seat| {
            (0..before.len())
                .find(|&i| seat_of(i) == s)
                .is_some_and(|i| before[i] == Call::Pass && open.is_none_or(|o| i < o))
        };
        let partner = seat_of(before.len() + 2);
        let lho = seat_of(before.len() + 1);
        let seat_number = (before.len() % 4) as u64 + 1;
        let ok = |want: Option<bool>, actual: bool| want.is_none_or(|w| w == actual);
        for r in &self.rules {
            let matches = r.auction == from_open
                && r.seat.as_ref().is_none_or(|s| s.contains(&seat_number))
                && ok(r.passed.0, passed_hand(actor))
                && ok(r.passed.1, passed_hand(partner))
                && ok(r.vul.0, side_vul(vul, actor))
                && ok(r.vul.1, side_vul(vul, lho));
            if !matches {
                continue;
            }
            if let Some((_, m)) = r.calls.iter().find(|(c, _)| *c == call) {
                return Some(Meaning {
                    rule: &r.id,
                    meaning: m,
                });
            }
            if r.exclusive {
                return None;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
