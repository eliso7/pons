//! Card play by Monte-Carlo double-dummy, from the engine's own view of the table
//!
//! The engine sees its own hand and, after the opening lead, dummy. For every
//! decision it samples layouts of the hidden cards that are consistent with:
//!
//! - every card already played, and the show-outs they revealed (hard);
//! - pons's reading of the auction, from the engine's own seat (soft: when the
//!   reading is too tight to sample, worlds are topped up from the hard
//!   constraints alone).
//!
//! Each world is solved double-dummy with one `Target::Legal` solve, which
//! prices every candidate card at once. The engine then plays the candidate
//! that makes its side's target (the contract for declarer, the setting trick
//! for the defenders) in the most worlds, breaking ties by mean tricks. This is
//! the GIB-style "sample and solve" player that pons's single-dummy module
//! describes; unlike that module's playout, *both* sides play single-dummy
//! here, because each engine only ever knows what its own seat may know.

use crate::model::Pred;
use contract_bridge::deck::fill_deals;
use contract_bridge::hand::{Holding, Rank};
use contract_bridge::{Builder, Card, Hand, Seat, Strain, Suit};
use ddss::{Board, CurrentTrick, FoundPlays, Objective, Play, Target};
use pons::bidding::{Inferences, Relative, sample_layouts_with_stats};
use rand::Rng;
use rand::seq::SliceRandom;
use std::time::Instant;

/// Everything one engine knows about the play so far
#[derive(Clone, Debug)]
pub struct View {
    /// The engine's own seat
    pub me: Seat,
    pub strain: Strain,
    pub level: u8,
    pub declarer: Seat,
    /// Unplayed cards of each seat whose hand is known (own seat; dummy once shown)
    pub known: [Option<Hand>; 4],
    /// Cards each seat has played, the current trick included
    pub played: [Hand; 4],
    /// Cards each seat may still hold, given its show-outs
    pub may: [Hand; 4],
    /// Leader of the current trick, and its cards so far in playing order
    pub leader: Seat,
    pub trick: Vec<Card>,
    /// Tricks won so far by the declaring side and by the defenders
    pub declarer_tricks: u8,
    pub defence_tricks: u8,
}

/// Worlds in the first solver call, and at most in any: the granularity of the deadline
const FIRST_CHUNK: usize = 2;
const MAX_CHUNK: usize = 8;

const fn ix(s: Seat) -> usize {
    s as usize
}

/// `s` relative to `me`, as pons's readings index seats
fn relative(me: Seat, s: Seat) -> Relative {
    match (ix(s) + 4 - ix(me)) % 4 {
        0 => Relative::Me,
        1 => Relative::Lho,
        2 => Relative::Partner,
        _ => Relative::Rho,
    }
}

impl View {
    pub fn new(me: Seat, own: Hand, strain: Strain, level: u8, declarer: Seat) -> Self {
        let mut known = [None; 4];
        known[ix(me)] = Some(own);
        let mut may = [Hand::ALL; 4];
        for s in Seat::ALL {
            if s != me {
                may[ix(s)] -= own;
            }
        }
        Self {
            me,
            strain,
            level,
            declarer,
            known,
            played: [Hand::EMPTY; 4],
            may,
            leader: declarer.lho(),
            trick: Vec::new(),
            declarer_tricks: 0,
            defence_tricks: 0,
        }
    }

    /// Dummy's hand was shown (after the opening lead, so the lead is excluded)
    pub fn show_dummy(&mut self, seat: Seat, hand: Hand) {
        let remaining = hand - self.played[ix(seat)];
        self.known[ix(seat)] = Some(remaining);
        for s in Seat::ALL {
            if s != seat {
                self.may[ix(s)] -= hand;
            }
        }
    }

    /// The seat to play next
    pub fn mover(&self) -> Seat {
        self.trick.iter().fold(self.leader, |s, _| s.lho())
    }

    /// Record a card played by `seat`
    pub fn apply(&mut self, seat: Seat, card: Card) {
        if let Some(led) = self.trick.first().map(|c| c.suit)
            && card.suit != led
        {
            let mut suit = Hand::EMPTY;
            suit[led] = Holding::ALL;
            self.may[ix(seat)] -= suit;
        }
        if let Some(h) = &mut self.known[ix(seat)] {
            h.remove(card);
        }
        self.played[ix(seat)].insert(card);
        for s in Seat::ALL {
            self.may[ix(s)].remove(card);
        }
        self.trick.push(card);
        if self.trick.len() == 4 {
            let winner = trick_winner(self.leader, &self.trick, self.strain.suit());
            if winner == self.declarer || winner == self.declarer.partner() {
                self.declarer_tricks += 1;
            } else {
                self.defence_tricks += 1;
            }
            self.leader = winner;
            self.trick.clear();
        }
    }

    /// All cards played, the current trick included
    fn seen(&self) -> Hand {
        self.played.iter().fold(Hand::EMPTY, |a, &h| a | h)
    }
}

/// Winner of a completed trick led by `leader`
fn trick_winner(leader: Seat, trick: &[Card], trump: Option<Suit>) -> Seat {
    let (mut winner, mut best, mut seat) = (leader, trick[0], leader);
    for &card in &trick[1..] {
        seat = seat.lho();
        let beats = if card.suit == best.suit {
            card.rank > best.rank
        } else {
            Some(card.suit) == trump
        };
        if beats {
            winner = seat;
            best = card;
        }
    }
    winner
}

/// Legal plays collapsed to one representative (the highest) per sequence,
/// where ranks gone in completed tricks join a sequence (DDS's equals rule)
fn distinct_plays(hand: Hand, led: Option<Suit>, gone: Hand) -> Vec<Card> {
    let mut out = Vec::new();
    let mut push_suit = |suit: Suit| {
        let own = hand[suit];
        let covered = own | gone[suit];
        let mut in_sequence = false;
        for rank in (2..=14).rev().map(Rank::new) {
            if own.contains(rank) {
                if !in_sequence {
                    out.push(Card { suit, rank });
                }
                in_sequence = true;
            } else if !covered.contains(rank) {
                in_sequence = false;
            }
        }
    };
    match led.filter(|&suit| !hand[suit].is_empty()) {
        Some(suit) => push_suit(suit),
        None => Suit::DESC.into_iter().for_each(push_suit),
    }
    out
}

/// Tricks a solve gives `card`, matching its sequence equals
fn score_of(plays: &[Play], card: Card) -> u64 {
    plays
        .iter()
        .find(|p| {
            card.suit == p.card.suit && (card.rank == p.card.rank || p.equals.contains(card.rank))
        })
        .map_or(0, |p| u64::from(u8::from(p.score)))
}

/// What the engine believes of the hidden hands: pons's reading of the auction,
/// overridden for a seat by a reading of its own calls ([`crate::model`])
pub struct Beliefs {
    pub inferences: Inferences,
    /// Per seat (N E S W): the model's reading, replacing pons's for that seat
    pub seats: [Option<Pred>; 4],
}

impl Beliefs {
    /// pons's reading alone
    pub const fn new(inferences: Inferences) -> Self {
        Self {
            inferences,
            seats: [None, None, None, None],
        }
    }

    /// Could `seat` hold `hand` (all 13 cards)? Unknown readings admit.
    fn admits(&self, me: Seat, seat: Seat, hand: Hand) -> bool {
        match &self.seats[ix(seat)] {
            Some(p) => p.eval(hand) != Some(false),
            None => self.inferences.admits(relative(me, seat), hand),
        }
    }

    /// For auditing after the board: does pons's reading admit `hand` at `seat`,
    /// and does the model's (if it has one)?
    pub fn check(&self, me: Seat, seat: Seat, hand: Hand) -> (bool, Option<bool>) {
        let pons = self.inferences.admits(relative(me, seat), hand);
        let model = self.seats[ix(seat)]
            .as_ref()
            .map(|p| p.eval(hand) != Some(false));
        (pons, model)
    }

    fn overridden(&self) -> bool {
        self.seats.iter().any(Option::is_some)
    }
}

/// Split `pool` between seats `a` and `b`, respecting show-outs (hard) and the
/// auction reading (soft), `n` times
#[allow(clippy::too_many_arguments)]
fn sample_two(
    view: &View,
    pool: Hand,
    a: Seat,
    b: Seat,
    beliefs: &Beliefs,
    rng: &mut impl Rng,
    n: usize,
) -> Vec<(Hand, Hand)> {
    let len_a = 13 - view.played[ix(a)].len();
    let forced_a = pool - view.may[ix(b)];
    let forced_b = pool - view.may[ix(a)];
    let consistent = (forced_a & forced_b).is_empty()
        && forced_a.len() <= len_a
        && forced_b.len() <= pool.len() - len_a;
    let (forced_a, forced_b) = if consistent {
        (forced_a, forced_b)
    } else {
        (Hand::EMPTY, Hand::EMPTY)
    };
    let mut free: Vec<Card> = (pool - forced_a - forced_b).into_iter().collect();
    let need = len_a - forced_a.len();
    let mut split = |rng: &mut _| {
        let (drawn, _) = free.partial_shuffle(rng, need);
        let ha = forced_a | drawn.iter().copied().collect();
        (ha, pool - ha)
    };
    let mut out = Vec::with_capacity(n);
    for _ in 0..n.saturating_mul(40) {
        if out.len() == n {
            break;
        }
        let (ha, hb) = split(rng);
        if beliefs.admits(view.me, a, ha | view.played[ix(a)])
            && beliefs.admits(view.me, b, hb | view.played[ix(b)])
        {
            out.push((ha, hb));
        }
    }
    while out.len() < n {
        out.push(split(rng));
    }
    out
}

/// Opening-lead layouts that every belief admits, by rejection from random deals
fn lead_layouts(
    me: Seat,
    own: Hand,
    beliefs: &Beliefs,
    rng: &mut impl Rng,
    n: usize,
) -> Vec<contract_bridge::FullDeal> {
    const TRIES: usize = 40_000;
    let mut b = Builder::new();
    b[me] = own;
    let partial = b.build_partial().expect("one hand is a valid partial deal");
    let others = [me.lho(), me.partner(), me.rho()];
    fill_deals(rng, partial)
        .take(TRIES)
        .filter(|d| others.iter().all(|&s| beliefs.admits(me, s, d[s])))
        .take(n)
        .collect()
}

/// Sampled worlds: the remaining cards of every seat
fn worlds(view: &View, beliefs: &Beliefs, rng: &mut impl Rng, n: usize) -> Vec<Builder> {
    let hidden: Vec<Seat> = Seat::ALL
        .into_iter()
        .filter(|&s| view.known[ix(s)].is_none())
        .collect();
    let mut base = Builder::new();
    for s in Seat::ALL {
        if let Some(h) = view.known[ix(s)] {
            base[s] = h;
        }
    }
    match hidden[..] {
        // The opening lead: only the leader's own hand is known.
        [_, _, _] => {
            let own = view.known[ix(view.me)].expect("own hand is known");
            let mut deals = if beliefs.overridden() {
                lead_layouts(view.me, own, beliefs, rng, n)
            } else {
                Vec::new()
            };
            if deals.len() < n {
                let (more, _) = sample_layouts_with_stats(
                    own,
                    view.me,
                    &beliefs.inferences,
                    rng,
                    n - deals.len(),
                );
                deals.extend(more);
            }
            if deals.len() < n {
                let mut b = Builder::new();
                b[view.me] = own;
                let partial = b.build_partial().expect("one hand is a valid partial deal");
                let missing = n - deals.len();
                deals.extend(fill_deals(rng, partial).take(missing));
            }
            deals.into_iter().map(Builder::from).collect()
        }
        [a, b] => {
            let known =
                base[view.me] | base[view.me.partner()] | base[view.me.lho()] | base[view.me.rho()];
            let pool = Hand::ALL - view.seen() - known;
            sample_two(view, pool, a, b, beliefs, rng, n)
                .into_iter()
                .map(|(ha, hb)| {
                    let mut w = base;
                    w[a] = ha;
                    w[b] = hb;
                    w
                })
                .collect()
        }
        _ => vec![base],
    }
}

/// Choose the card for the seat to move (own hand, or dummy when declarer)
///
/// Returns the card and the number of worlds solved (0 when forced).
pub fn choose(
    view: &View,
    beliefs: &Beliefs,
    rng: &mut impl Rng,
    n: usize,
    deadline: Option<Instant>,
) -> (Card, usize) {
    let mover = view.mover();
    let hand = view.known[ix(mover)].expect("the engine plays only known hands");
    let led = view.trick.first().map(|c| c.suit);
    let mut gone = view.seen();
    for &c in &view.trick {
        gone.remove(c);
    }
    let candidates = distinct_plays(hand, led, gone);
    if let [only] = candidates[..] {
        return (only, 0);
    }
    let trick = CurrentTrick::from_slice(view.strain, view.leader, &view.trick)
        .expect("a tracked trick is valid");
    let objectives: Vec<Objective> = worlds(view, beliefs, rng, n.max(1))
        .into_iter()
        .filter_map(|w| w.build_partial().ok())
        .filter_map(|deal| Board::try_new(deal, trick.clone()).ok())
        .map(|board| Objective {
            board,
            target: Target::Legal,
        })
        .collect();
    if objectives.is_empty() {
        return (*candidates.last().expect("a hand to play from"), 0);
    }
    // Solve in chunks, so that the deadline holds: one world of an opening lead can
    // cost from a tenth of a second to a second. Chunks grow only while they are
    // cheap, and another is started only if it should end before the deadline.
    let started = Instant::now();
    let mut solved: Vec<FoundPlays> = Vec::with_capacity(objectives.len());
    let mut chunk = FIRST_CHUNK;
    while solved.len() < objectives.len() {
        let end = (solved.len() + chunk).min(objectives.len());
        let t = Instant::now();
        solved.extend(pons::dd::solver().solve_boards(&objectives[solved.len()..end]));
        let Some(deadline) = deadline else { continue };
        let took = t.elapsed();
        let budget = deadline.saturating_duration_since(started);
        let next = if took < budget / 10 {
            (chunk * 2).min(MAX_CHUNK)
        } else {
            FIRST_CHUNK
        };
        let expected = took.mul_f64(1.5 * next as f64 / chunk as f64);
        if Instant::now() + expected >= deadline {
            break;
        }
        chunk = next;
    }

    let declaring = mover == view.declarer || mover == view.declarer.partner();
    let (won, need) = if declaring {
        (view.declarer_tricks, 6 + view.level)
    } else {
        (view.defence_tricks, 8 - view.level)
    };
    // (worlds where our side reaches its target, total tricks); the last maximum
    // in candidate order wins ties, which prefers lower cards and lower suits.
    let mut best = (candidates[0], (0u64, 0u64));
    for (k, &card) in candidates.iter().enumerate() {
        let mut tally = (0u64, 0u64);
        for world in &solved {
            let t = score_of(&world.plays, card);
            tally.0 += u64::from(u64::from(won) + t >= u64::from(need));
            tally.1 += t;
        }
        if k == 0 || tally >= best.1 {
            best = (card, tally);
        }
    }
    (best.0, solved.len())
}

#[cfg(test)]
mod tests;
