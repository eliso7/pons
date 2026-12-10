//! ICBC protocol notation (PROTOCOL.md §4) to and from `contract-bridge` types.

use contract_bridge::auction::Call;
use contract_bridge::hand::{Holding, Rank};
use contract_bridge::{AbsoluteVulnerability, Bid, Card, Hand, Seat, Strain, Suit};
use serde_json::Value;

pub fn seat(s: &str) -> Option<Seat> {
    Some(match s {
        "N" => Seat::North,
        "E" => Seat::East,
        "S" => Seat::South,
        "W" => Seat::West,
        _ => return None,
    })
}

pub fn vul(s: &str) -> Option<AbsoluteVulnerability> {
    Some(match s {
        "None" => AbsoluteVulnerability::NONE,
        "NS" => AbsoluteVulnerability::NS,
        "EW" => AbsoluteVulnerability::EW,
        "All" => AbsoluteVulnerability::ALL,
        _ => return None,
    })
}

pub fn strain(s: &str) -> Option<Strain> {
    Some(match s {
        "C" => Strain::Clubs,
        "D" => Strain::Diamonds,
        "H" => Strain::Hearts,
        "S" => Strain::Spades,
        "NT" => Strain::Notrump,
        _ => return None,
    })
}

const fn strain_str(s: Strain) -> &'static str {
    match s {
        Strain::Clubs => "C",
        Strain::Diamonds => "D",
        Strain::Hearts => "H",
        Strain::Spades => "S",
        Strain::Notrump => "NT",
    }
}

fn suit(c: char) -> Option<Suit> {
    Some(match c {
        'S' => Suit::Spades,
        'H' => Suit::Hearts,
        'D' => Suit::Diamonds,
        'C' => Suit::Clubs,
        _ => return None,
    })
}

const fn suit_char(s: Suit) -> char {
    match s {
        Suit::Spades => 'S',
        Suit::Hearts => 'H',
        Suit::Diamonds => 'D',
        Suit::Clubs => 'C',
    }
}

const RANKS: &str = "23456789TJQKA";

fn rank(c: char) -> Option<Rank> {
    let i = RANKS.find(c)?;
    Some(Rank::new(u8::try_from(i).ok()? + 2))
}

fn rank_char(r: Rank) -> char {
    RANKS.as_bytes()[usize::from(r.get() - 2)] as char
}

pub fn call(s: &str) -> Option<Call> {
    Some(match s {
        "P" => Call::Pass,
        "X" => Call::Double,
        "XX" => Call::Redouble,
        _ => {
            let (level, rest) = s.split_at_checked(1)?;
            let level: u8 = level.parse().ok().filter(|l| (1..=7).contains(l))?;
            Call::Bid(Bid::new(level, strain(rest)?))
        }
    })
}

pub fn call_str(c: Call) -> String {
    match c {
        Call::Pass => "P".into(),
        Call::Double => "X".into(),
        Call::Redouble => "XX".into(),
        Call::Bid(b) => format!("{}{}", b.level.get(), strain_str(b.strain)),
    }
}

pub fn card(s: &str) -> Option<Card> {
    let mut it = s.chars();
    let (su, ra) = (it.next()?, it.next()?);
    if it.next().is_some() {
        return None;
    }
    Some(Card {
        suit: suit(su)?,
        rank: rank(ra)?,
    })
}

pub fn card_str(c: Card) -> String {
    format!("{}{}", suit_char(c.suit), rank_char(c.rank))
}

/// `{"S":"AKQ2","H":"KJ3","D":"Q32","C":"432"}`
pub fn hand(v: &Value) -> Option<Hand> {
    let mut h = Hand::EMPTY;
    for s in ['S', 'H', 'D', 'C'] {
        let ranks = v.get(s.to_string())?.as_str()?;
        let mut holding = Holding::EMPTY;
        for r in ranks.chars() {
            holding.insert(rank(r)?);
        }
        h[suit(s)?] = holding;
    }
    Some(h)
}

#[cfg(test)]
pub fn hand_value(h: Hand) -> Value {
    let mut m = serde_json::Map::new();
    for s in Suit::DESC {
        let ranks: String = (2..=14)
            .rev()
            .map(Rank::new)
            .filter(|&r| h[s].contains(r))
            .map(rank_char)
            .collect();
        m.insert(suit_char(s).to_string(), Value::String(ranks));
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests;
