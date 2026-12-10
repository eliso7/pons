use super::*;
use rand::SeedableRng;
use rand::rngs::StdRng;

fn hand(s: &str) -> Hand {
    s.parse().expect("a valid hand")
}

#[test]
fn sequences_collapse_to_their_top_card() {
    let h = hand("AKQ.T98.5432.");
    let plays = distinct_plays(h, None, Hand::EMPTY);
    let shown: Vec<String> = plays
        .iter()
        .map(|&c| crate::notation::card_str(c))
        .collect();
    assert_eq!(shown, ["SA", "HT", "D5"]);
    // Following suit only.
    let plays = distinct_plays(h, Some(Suit::Hearts), Hand::EMPTY);
    assert_eq!(plays.len(), 1);
}

#[test]
fn show_outs_are_remembered() {
    let mut v = View::new(
        Seat::West,
        hand("AKQJT98765432..."),
        Strain::Notrump,
        3,
        Seat::South,
    );
    v.apply(Seat::West, crate::notation::card("SA").expect("a card"));
    v.apply(
        Seat::North,
        Card {
            suit: Suit::Hearts,
            rank: Rank::new(2),
        },
    );
    assert!(v.may[ix(Seat::North)][Suit::Spades].is_empty());
    assert_eq!(v.mover(), Seat::East);
}

#[test]
fn a_cashing_lead_is_found() {
    // West holds every spade against 7NT: any spade sets it in every world.
    let v = View::new(
        Seat::West,
        hand("AKQJT98765432..."),
        Strain::Notrump,
        7,
        Seat::South,
    );
    let inferences = pons::american(&pons::bidding::agreements::Agreements::default())
        .bind()
        .infer(contract_bridge::auction::RelativeVulnerability::NONE, &[]);
    let mut rng = StdRng::seed_from_u64(1);
    let (card, _) = choose(&v, &Beliefs::new(inferences), &mut rng, 4, None);
    assert_eq!(card.suit, Suit::Spades);
}
