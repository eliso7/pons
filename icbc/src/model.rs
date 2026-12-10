//! What the opponents' calls mean: a model kept beside pons's own reading
//!
//! pons reads every call through its own system, so against opponents who
//! play something else its reading of their hands is wrong. This module reads
//! the opponents' calls from what is known about *their* agreements:
//!
//! - **their registered card** (Standard): the BDL meaning of each call, from
//!   the card itself ([`crate::card`]) or, where that matcher does not support
//!   the card, from the director (`explain.request`);
//! - **what they held** (both championships): after each board,
//!   `board.record` shows every hand, so each call the opponents made, in
//!   either room, is remembered with the caller's HCP and suit lengths, and
//!   with whether pons's own reading of the call admitted that hand. Where pons
//!   has been wrong about most of the hands seen in a situation, a later call
//!   there is read as a hand like those, widened; elsewhere pons's reading stands.
//!
//! A meaning becomes a [`Pred`] on the caller's 13 cards. BDL predicates are
//! evaluated in three-valued logic: what this module cannot evaluate (losers,
//! keycards, unresolved variables) is *unknown*, and an unknown result never
//! rejects a hand. The reading is faint by design: it only removes the hands
//! the opponents' agreements or history clearly rule out.

use crate::card::Card;
use crate::notation as nt;
use contract_bridge::auction::Call;
use contract_bridge::hand::Rank;
use contract_bridge::{AbsoluteVulnerability, Hand, Seat, Suit};
use serde_json::{Map, Value};
use std::collections::HashMap;

const SUITS: [Suit; 4] = [Suit::Clubs, Suit::Diamonds, Suit::Hearts, Suit::Spades];

fn suit_letter(s: &str) -> Option<Suit> {
    match s {
        "C" => Some(Suit::Clubs),
        "D" => Some(Suit::Diamonds),
        "H" => Some(Suit::Hearts),
        "S" => Some(Suit::Spades),
        _ => None,
    }
}

/// Numeric terms
#[derive(Clone, Debug, PartialEq)]
pub enum Term {
    Num(i64),
    Hcp(Option<Suit>),
    Len(Suit),
    Controls(Option<Suit>),
    /// How many of these ranks are held (in one suit, or in all)
    Ranks(Option<Suit>, Vec<u8>),
    Longest,
    Shortest,
    Sum(Vec<Term>),
    Mul(i64, Box<Term>),
    Min(Vec<Term>),
    Max(Vec<Term>),
    Ind(Box<Pred>),
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Lt,
    Le,
    Eq,
    Ne,
    Ge,
    Gt,
}

/// Predicates on a 13-card hand
#[derive(Clone, Debug, PartialEq)]
pub enum Pred {
    Const(bool),
    Unknown,
    All(Vec<Pred>),
    Any(Vec<Pred>),
    Not(Box<Pred>),
    Count(Vec<Pred>, Option<i64>, Option<i64>),
    If(Box<Pred>, Box<Pred>, Box<Pred>),
    Cmp(Term, Op, Term),
    Range(Term, Option<i64>, Option<i64>),
    /// Suit lengths, ♣ ♦ ♥ ♠ (`None`: any); `sorted` compares longest first
    Shape {
        sorted: bool,
        lens: [Option<u8>; 4],
    },
}

/// Parsing context: the card's definitions and the bound suit variables
struct Ctx<'a> {
    defs: &'a Map<String, Value>,
    suits: HashMap<String, Suit>,
    numbers: HashMap<String, i64>,
    depth: u8,
}

impl Ctx<'_> {
    fn suit(&self, v: &Value) -> Option<Suit> {
        let s = v.as_str()?;
        match s.strip_prefix('$') {
            Some(var) => self.suits.get(var).copied(),
            None => suit_letter(s),
        }
    }

    fn suit_set(&self, v: &Value) -> Option<Vec<Suit>> {
        use Suit::{Clubs as C, Diamonds as D, Hearts as H, Spades as S};
        match v {
            Value::String(s) => match s.as_str() {
                "all" => Some(vec![C, D, H, S]),
                "majors" => Some(vec![H, S]),
                "minors" => Some(vec![C, D]),
                "red" => Some(vec![D, H]),
                "black" => Some(vec![C, S]),
                _ => None,
            },
            Value::Array(a) => a.iter().map(|x| self.suit(x)).collect(),
            Value::Object(o) => {
                let of = self.suit_set(o.get("of")?)?;
                let except = self.suit_set(o.get("except")?)?;
                Some(of.into_iter().filter(|s| !except.contains(s)).collect())
            }
            _ => None,
        }
    }

    /// The context inside a definition, with its arguments bound
    fn enter(&self, args: &Value) -> Option<Ctx<'_>> {
        if self.depth >= 16 {
            return None;
        }
        let mut suits = HashMap::new();
        let mut numbers = HashMap::new();
        for (k, a) in args.as_object().into_iter().flatten() {
            if let Some(s) = self.suit(a) {
                suits.insert(k.clone(), s);
            } else if let Some(n) = a.as_i64() {
                numbers.insert(k.clone(), n);
            } else if let Some(p) = a["param"].as_str() {
                numbers.insert(k.clone(), *self.numbers.get(p)?);
            }
        }
        Some(Ctx {
            defs: self.defs,
            suits,
            numbers,
            depth: self.depth + 1,
        })
    }

    fn bound(&self, v: &Value) -> Option<i64> {
        v.as_i64().or_else(|| {
            v["param"]
                .as_str()
                .and_then(|p| self.numbers.get(p).copied())
        })
    }

    fn term(&self, v: &Value) -> Term {
        let feature = |name: &str| match name {
            "hcp" => Term::Hcp(None),
            "controls" => Term::Controls(None),
            "aces" => Term::Ranks(None, vec![14]),
            "kings" => Term::Ranks(None, vec![13]),
            "queens" => Term::Ranks(None, vec![12]),
            "jacks" => Term::Ranks(None, vec![11]),
            "tens" => Term::Ranks(None, vec![10]),
            "longest" => Term::Longest,
            "shortest" => Term::Shortest,
            _ => Term::Unknown,
        };
        let list = |v: &Value| -> Vec<Term> {
            v.as_array()
                .into_iter()
                .flatten()
                .map(|t| self.term(t))
                .collect()
        };
        match v {
            Value::Number(n) => n.as_i64().map_or(Term::Unknown, Term::Num),
            Value::String(s) => feature(s),
            Value::Object(o) => {
                let per_suit = |key: &str| o.get(key).map(|s| self.suit(s));
                if let Some(s) = per_suit("len") {
                    return s.map_or(Term::Unknown, Term::Len);
                }
                if let Some(s) = per_suit("hcp") {
                    return s.map_or(Term::Unknown, |s| Term::Hcp(Some(s)));
                }
                if let Some(s) = per_suit("controls") {
                    return s.map_or(Term::Unknown, |s| Term::Controls(Some(s)));
                }
                if let Some(s) = per_suit("honors") {
                    let ranks = o
                        .get("ranks")
                        .unwrap_or(&Value::Null)
                        .as_str()
                        .unwrap_or("");
                    let ranks: Option<Vec<u8>> = ranks.chars().map(rank_of).collect();
                    return match (s, ranks) {
                        (Some(s), Some(r)) => Term::Ranks(Some(s), r),
                        _ => Term::Unknown,
                    };
                }
                if let Some(a) = o.get("sum") {
                    return Term::Sum(list(a));
                }
                if let Some(a) = o.get("min") {
                    return Term::Min(list(a));
                }
                if let Some(a) = o.get("max") {
                    return Term::Max(list(a));
                }
                if let Some(Value::Array(a)) = o.get("mul") {
                    return match (a.first().and_then(Value::as_i64), a.get(1)) {
                        (Some(k), Some(t)) => Term::Mul(k, Box::new(self.term(t))),
                        _ => Term::Unknown,
                    };
                }
                if let Some(p) = o.get("ind") {
                    return Term::Ind(Box::new(self.pred(p)));
                }
                if let Some(p) = o.get("param").and_then(Value::as_str) {
                    return self.numbers.get(p).map_or(Term::Unknown, |&n| Term::Num(n));
                }
                if let Some(name) = o.get("def").and_then(Value::as_str) {
                    let d = &self.defs.get(name).map_or(&Value::Null, |d| &d["term"]);
                    return match self.enter(o.get("args").unwrap_or(&Value::Null)) {
                        Some(inner) if !d.is_null() => inner.term(d),
                        _ => Term::Unknown,
                    };
                }
                if let (Some(set), Some(var), Some(t)) = (
                    o.get("sumOver").and_then(|s| self.suit_set(s)),
                    o.get("as").and_then(Value::as_str),
                    o.get("term"),
                ) {
                    return Term::Sum(set.into_iter().map(|s| self.bind(var, s).term(t)).collect());
                }
                Term::Unknown
            }
            _ => Term::Unknown,
        }
    }

    fn bind(&self, var: &str, s: Suit) -> Ctx<'_> {
        let mut suits = self.suits.clone();
        suits.insert(var.to_owned(), s);
        Ctx {
            defs: self.defs,
            suits,
            numbers: self.numbers.clone(),
            depth: self.depth,
        }
    }

    fn pred(&self, v: &Value) -> Pred {
        let list = |v: &Value| -> Vec<Pred> {
            v.as_array()
                .into_iter()
                .flatten()
                .map(|p| self.pred(p))
                .collect()
        };
        let Value::Object(o) = v else {
            return v.as_bool().map_or(Pred::Unknown, Pred::Const);
        };
        if let Some(a) = o.get("all") {
            return Pred::All(list(a));
        }
        if let Some(a) = o.get("any") {
            return Pred::Any(list(a));
        }
        if let Some(p) = o.get("not") {
            return Pred::Not(Box::new(self.pred(p)));
        }
        if let Some(a) = o.get("count") {
            return Pred::Count(
                list(a),
                o.get("min").and_then(|b| self.bound(b)),
                o.get("max").and_then(|b| self.bound(b)),
            );
        }
        if let Some(c) = o.get("if") {
            let other = o.get("else").map_or(Pred::Const(true), |p| self.pred(p));
            return Pred::If(
                Box::new(self.pred(c)),
                Box::new(self.pred(o.get("then").unwrap_or(&Value::Null))),
                Box::new(other),
            );
        }
        if let Some(Value::Array(a)) = o.get("cmp") {
            let op = match a.get(1).and_then(Value::as_str) {
                Some("<") => Op::Lt,
                Some("<=") => Op::Le,
                Some("==") => Op::Eq,
                Some("!=") => Op::Ne,
                Some(">=") => Op::Ge,
                Some(">") => Op::Gt,
                _ => return Pred::Unknown,
            };
            return match (a.first(), a.get(2)) {
                (Some(l), Some(r)) => Pred::Cmp(self.term(l), op, self.term(r)),
                _ => Pred::Unknown,
            };
        }
        if let Some(t) = o.get("range") {
            let b = |k: &str| o.get(k).and_then(|b| self.bound(b));
            return Pred::Range(self.term(t), b("min"), b("max"));
        }
        if let Some(s) = o.get("has") {
            let rank = o
                .get("rank")
                .unwrap_or(&Value::Null)
                .as_str()
                .and_then(|r| r.chars().next())
                .and_then(rank_of);
            return match (self.suit(s), rank) {
                (Some(s), Some(r)) => Pred::Range(Term::Ranks(Some(s), vec![r]), Some(1), None),
                _ => Pred::Unknown,
            };
        }
        if let Some(sh) = o.get("shape") {
            let patterns: Vec<&str> = match sh {
                Value::String(s) => vec![s.as_str()],
                Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            let parsed: Option<Vec<Pred>> = patterns.into_iter().map(shape).collect();
            return parsed.map_or(Pred::Unknown, Pred::Any);
        }
        if let (Some(set), Some(var), Some(body)) = (
            o.get("suits").and_then(|s| self.suit_set(s)),
            o.get("as").and_then(Value::as_str),
            o.get("where"),
        ) {
            let each: Vec<Pred> = set.iter().map(|&s| self.bind(var, s).pred(body)).collect();
            let n = each.len() as i64;
            return match &o.get("need") {
                None => Pred::All(each),
                Some(Value::String(s)) if s == "all" => Pred::All(each),
                Some(Value::String(s)) if s == "any" => Pred::Any(each),
                Some(Value::Object(b)) => Pred::Count(
                    each,
                    b.get("min").and_then(Value::as_i64),
                    Some(b.get("max").and_then(Value::as_i64).unwrap_or(n)),
                ),
                _ => Pred::Unknown,
            };
        }
        if let Some(name) = o.get("def").and_then(Value::as_str) {
            let d = self.defs.get(name).map_or(&Value::Null, |d| &d["pred"]);
            return match self.enter(o.get("args").unwrap_or(&Value::Null)) {
                Some(inner) if !d.is_null() => inner.pred(d),
                _ => Pred::Unknown,
            };
        }
        Pred::Unknown
    }
}

fn rank_of(c: char) -> Option<u8> {
    match c {
        'A' => Some(14),
        'K' => Some(13),
        'Q' => Some(12),
        'J' => Some(11),
        'T' => Some(10),
        '2'..='9' => c.to_digit(10).and_then(|d| u8::try_from(d).ok()),
        _ => None,
    }
}

/// `4333`, `54xx` (longest first, any suits) or `5=x=x=x` (♠=♥=♦=♣)
fn shape(p: &str) -> Option<Pred> {
    let exact = p.contains('=');
    let parts: Vec<Option<u8>> = if exact {
        p.split('=')
            .map(|x| {
                if x == "x" {
                    Ok(None)
                } else {
                    x.parse().map(Some)
                }
            })
            .collect::<Result<_, _>>()
            .ok()?
    } else {
        p.chars()
            .map(|c| {
                if c == 'x' {
                    Ok(None)
                } else {
                    c.to_digit(10).map(|d| Some(d as u8)).ok_or(())
                }
            })
            .collect::<Result<_, _>>()
            .ok()?
    };
    let parts: [Option<u8>; 4] = parts.try_into().ok()?;
    // Exact shapes are written ♠ ♥ ♦ ♣; stored ♣ ♦ ♥ ♠.
    let lens = if exact {
        [parts[3], parts[2], parts[1], parts[0]]
    } else {
        parts
    };
    Some(Pred::Shape {
        sorted: !exact,
        lens,
    })
}

fn hcp_of(h: Hand, s: Suit) -> i64 {
    let holding = h[s];
    [(14, 4), (13, 3), (12, 2), (11, 1)]
        .into_iter()
        .filter(|&(r, _)| holding.contains(Rank::new(r)))
        .map(|(_, p)| p)
        .sum()
}

fn controls_of(h: Hand, s: Suit) -> i64 {
    let holding = h[s];
    i64::from(holding.contains(Rank::new(14))) * 2 + i64::from(holding.contains(Rank::new(13)))
}

impl Term {
    pub fn eval(&self, h: Hand) -> Option<i64> {
        let all = |f: &dyn Fn(Suit) -> i64| SUITS.into_iter().map(f).sum::<i64>();
        let len = |s: Suit| h[s].len() as i64;
        Some(match self {
            Self::Num(n) => *n,
            Self::Hcp(Some(s)) => hcp_of(h, *s),
            Self::Hcp(None) => all(&|s| hcp_of(h, s)),
            Self::Len(s) => len(*s),
            Self::Controls(Some(s)) => controls_of(h, *s),
            Self::Controls(None) => all(&|s| controls_of(h, s)),
            Self::Ranks(suit, ranks) => {
                let count = |s: Suit| {
                    ranks
                        .iter()
                        .filter(|&&r| h[s].contains(Rank::new(r)))
                        .count() as i64
                };
                suit.map_or_else(|| all(&count), count)
            }
            Self::Longest => SUITS.into_iter().map(len).max().unwrap_or(0),
            Self::Shortest => SUITS.into_iter().map(len).min().unwrap_or(0),
            Self::Sum(ts) => ts.iter().map(|t| t.eval(h)).sum::<Option<i64>>()?,
            Self::Mul(k, t) => k * t.eval(h)?,
            Self::Min(ts) => ts
                .iter()
                .map(|t| t.eval(h))
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .min()?,
            Self::Max(ts) => ts
                .iter()
                .map(|t| t.eval(h))
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .max()?,
            Self::Ind(p) => i64::from(p.eval(h)?),
            Self::Unknown => return None,
        })
    }
}

impl Pred {
    /// `Some(true)` holds, `Some(false)` fails, `None` unknown
    pub fn eval(&self, h: Hand) -> Option<bool> {
        match self {
            Self::Const(b) => Some(*b),
            Self::Unknown => None,
            Self::All(ps) => {
                let mut unknown = false;
                for p in ps {
                    match p.eval(h) {
                        Some(false) => return Some(false),
                        None => unknown = true,
                        Some(true) => {}
                    }
                }
                (!unknown).then_some(true)
            }
            Self::Any(ps) => {
                let mut unknown = false;
                for p in ps {
                    match p.eval(h) {
                        Some(true) => return Some(true),
                        None => unknown = true,
                        Some(false) => {}
                    }
                }
                (!unknown).then_some(false)
            }
            Self::Not(p) => p.eval(h).map(|b| !b),
            Self::Count(ps, min, max) => {
                let vals: Vec<Option<bool>> = ps.iter().map(|p| p.eval(h)).collect();
                let sure = vals.iter().filter(|v| **v == Some(true)).count() as i64;
                let maybe = sure + vals.iter().filter(|v| v.is_none()).count() as i64;
                let (lo, hi) = (min.unwrap_or(0), max.unwrap_or(i64::MAX));
                if sure >= lo && maybe <= hi {
                    Some(true)
                } else if maybe < lo || sure > hi {
                    Some(false)
                } else {
                    None
                }
            }
            Self::If(c, t, e) => match c.eval(h) {
                Some(true) => t.eval(h),
                Some(false) => e.eval(h),
                None => match (t.eval(h), e.eval(h)) {
                    (Some(a), Some(b)) if a == b => Some(a),
                    _ => None,
                },
            },
            Self::Cmp(l, op, r) => {
                let (a, b) = (l.eval(h)?, r.eval(h)?);
                Some(match op {
                    Op::Lt => a < b,
                    Op::Le => a <= b,
                    Op::Eq => a == b,
                    Op::Ne => a != b,
                    Op::Ge => a >= b,
                    Op::Gt => a > b,
                })
            }
            Self::Range(t, min, max) => {
                let v = t.eval(h)?;
                Some(min.is_none_or(|m| v >= m) && max.is_none_or(|m| v <= m))
            }
            Self::Shape { sorted, lens } => {
                let mut actual: Vec<u8> = SUITS.into_iter().map(|s| h[s].len() as u8).collect();
                let mut want: Vec<Option<u8>> = lens.to_vec();
                if *sorted {
                    // Longest first: the listed lengths must be the longest suits, in order.
                    actual.sort_unstable_by(|a, b| b.cmp(a));
                    want.sort_by(|a, b| b.cmp(a));
                }
                Some(
                    actual
                        .iter()
                        .zip(&want)
                        .all(|(a, w)| w.is_none_or(|w| w == *a)),
                )
            }
        }
    }
}

/// A BDL call meaning as a predicate: any hand type's promise without its denials
pub fn envelope(meaning: &Value, defs: &Map<String, Value>) -> Pred {
    let ctx = Ctx {
        defs,
        suits: HashMap::new(),
        numbers: HashMap::new(),
        depth: 0,
    };
    let types: Vec<Pred> = meaning["hand"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let mut parts = vec![ctx.pred(&t["promise"])];
            for d in t["denies"].as_array().into_iter().flatten() {
                parts.push(Pred::Not(Box::new(ctx.pred(d))));
            }
            Pred::All(parts)
        })
        .collect();
    if types.is_empty() {
        Pred::Const(true)
    } else {
        Pred::Any(types)
    }
}

/// What the opponents held for one kind of call
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    n: u32,
    /// Sightings where pons's own reading after the call admitted the caller's hand
    pons_ok: u32,
    hcp: (i64, i64),
    len: [(i64, i64); 4],
}

impl Seen {
    fn add(&mut self, h: Hand, pons_ok: bool) {
        self.pons_ok += u32::from(pons_ok);
        let hcp = Term::Hcp(None).eval(h).unwrap_or(0);
        let len = SUITS.map(|s| h[s].len() as i64);
        if self.n == 0 {
            self.hcp = (hcp, hcp);
            self.len = len.map(|l| (l, l));
        } else {
            self.hcp = (self.hcp.0.min(hcp), self.hcp.1.max(hcp));
            for (r, l) in self.len.iter_mut().zip(len) {
                *r = (r.0.min(l), r.1.max(l));
            }
        }
        self.n += 1;
    }

    /// Hands like the ones seen, faintly: HCP widened by 2 to 3, a suit at least
    /// one shorter than its shortest sighting when every sighting held 4 or more, and
    /// at most one longer than its longest when every sighting held 0 or 1
    fn pred(&self) -> Pred {
        let w = if self.n >= 4 { 2 } else { 3 };
        let mut parts = vec![Pred::Range(
            Term::Hcp(None),
            Some(self.hcp.0 - w),
            Some(self.hcp.1 + w),
        )];
        for (s, (lo, hi)) in SUITS.into_iter().zip(self.len) {
            if lo >= 4 {
                parts.push(Pred::Range(Term::Len(s), Some(lo - 1), None));
            } else if hi <= 1 {
                parts.push(Pred::Range(Term::Len(s), None, Some(hi + 1)));
            }
        }
        Pred::All(parts)
    }
}

/// Sightings needed before a situation is read: the exact auction, the coarse situation
const EXACT: u32 = 2;
const COARSE: u32 = 4;

impl Seen {
    /// pons's own reading has been wrong about most hands seen here
    const fn misread(&self, needed: u32) -> bool {
        self.n >= needed && self.pons_ok * 2 < self.n
    }
}

/// Keys for a call: the exact auction from the opening (with the leading passes
/// counted), and a coarse situation: the last non-pass call and who made it,
/// from the caller's side (`S` self, `P` partner, `T` them)
fn keys(dealer: Seat, before: &[Call], call: Call) -> (String, String) {
    let seat_of = |i: usize| Seat::ALL[(dealer as usize + i) % 4];
    let caller = seat_of(before.len());
    let lead = before.iter().take_while(|&&c| c == Call::Pass).count();
    let text = |cs: &[Call]| {
        cs.iter()
            .map(|&c| nt::call_str(c))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let exact = format!(
        "{}|{}|{}",
        lead.min(3),
        text(&before[lead..]),
        nt::call_str(call)
    );
    // Coarse: the last bid or double and who made it, whether the caller has bid, the call.
    let relation = |i: usize| {
        let s = seat_of(i);
        if s == caller {
            'S'
        } else if s == caller.partner() {
            'P'
        } else {
            'T'
        }
    };
    let last = before
        .iter()
        .rposition(|&c| c != Call::Pass)
        .map_or_else(String::new, |i| {
            format!("{}{}", relation(i), nt::call_str(before[i]))
        });
    let bid_before = (0..before.len()).any(|i| relation(i) == 'S' && before[i] != Call::Pass);
    let coarse = format!("{last}|{}|{}", u8::from(bid_before), nt::call_str(call));
    (exact, coarse)
}

/// Where the reading of an opponent's call came from
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// pons's reading through its own system
    Pons,
    /// Their registered card, read by this engine
    Card,
    /// Their card, as the director explained it (`explain.request`)
    Asked,
    /// What they held for such calls on earlier boards
    Learned,
}

impl Source {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pons => "pons",
            Self::Card => "card",
            Self::Asked => "asked",
            Self::Learned => "learned",
        }
    }
}

/// What the engine knows of the opponents' agreements, across the match
#[derive(Default)]
pub struct Opponents {
    /// Their team id (from `match.start`)
    pub team: String,
    /// Their registered card, when this engine's matcher supports it
    pub card: Option<Card>,
    /// Their card's definitions (for meanings the director sends)
    pub defs: Map<String, Value>,
    /// They registered a card that only the director can read
    pub ask: bool,
    seen: HashMap<String, Seen>,
}

impl Opponents {
    /// Set up for a match: their card, if any (`match.start`'s `cards` entry for their side)
    pub fn start(&mut self, team: &str, registered: &Value) {
        self.team = team.to_owned();
        self.card = None;
        self.ask = false;
        self.defs = registered["definitions"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        if !registered.is_null() {
            match Card::load(registered) {
                Ok(c) => self.card = Some(c),
                Err(_) => self.ask = true,
            }
        }
    }

    /// The reading of an opponent's call: from their card, else from what they held before
    pub fn reading(
        &self,
        dealer: Seat,
        vul: AbsoluteVulnerability,
        before: &[Call],
        call: Call,
    ) -> Option<(Pred, Source)> {
        if let Some(m) = self
            .card
            .as_ref()
            .and_then(|c| c.meaning(dealer, vul, before, call))
        {
            return Some((envelope(m.meaning, &self.defs), Source::Card));
        }
        let (exact, coarse) = keys(dealer, before, call);
        // Only where pons reads these opponents wrongly: elsewhere its reading is kept.
        let learned = if let Some(s) = self.seen.get(&exact).filter(|s| s.n >= EXACT) {
            s.misread(EXACT).then(|| s.pred())
        } else {
            self.seen
                .get(&coarse)
                .filter(|s| s.misread(COARSE))
                .map(Seen::pred)
        };
        learned.map(|p| (p, Source::Learned))
    }

    /// Learn from a `board.record`: every call the opponents made, at every table.
    /// `pons_admits(dealer, vul, calls, hand)`: does pons's own reading, after the
    /// last of `calls`, admit `hand` for the player who made it?
    pub fn learn(
        &mut self,
        record: &Value,
        pons_admits: impl Fn(Seat, AbsoluteVulnerability, &[Call], Hand) -> bool,
    ) {
        let (Some(dealer), Some(vul)) = (
            record["dealer"].as_str().and_then(nt::seat),
            record["vul"].as_str().and_then(nt::vul),
        ) else {
            return;
        };
        for table in record["tables"].as_array().into_iter().flatten() {
            let calls: Vec<Call> = table["calls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["call"].as_str().and_then(nt::call))
                .collect();
            for (i, &call) in calls.iter().enumerate() {
                let seat = Seat::ALL[(dealer as usize + i) % 4];
                let side = if matches!(seat, Seat::North | Seat::South) {
                    "NS"
                } else {
                    "EW"
                };
                if table["teams"][side] != self.team.as_str() {
                    continue;
                }
                let Some(hand) = nt::hand(&record["hands"][seat.letter().to_string()]) else {
                    continue;
                };
                let (exact, coarse) = keys(dealer, &calls[..i], call);
                let ok = pons_admits(dealer, vul, &calls[..=i], hand);
                self.seen.entry(exact).or_default().add(hand, ok);
                self.seen.entry(coarse).or_default().add(hand, ok);
            }
        }
    }

    /// How many kinds of call have been seen (for logs)
    pub fn situations(&self) -> usize {
        self.seen.len()
    }
}

#[cfg(test)]
mod tests;
