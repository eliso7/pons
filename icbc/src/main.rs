//! pons-icbc: a pons bridge engine speaking the ICBC engine protocol
//! (`icbc-engine/0.1-draft`): NDJSON on stdin and stdout, logs on stderr.
//!
//! Bidding: a pons system (`--system`, default `american`, the 2/1 game-forcing
//! system). The engine reads the opponents' calls as if they played its own
//! system. In the Standard Championship it alerts and explains from its
//! registered card, sent in `match.start` ([`card`]); the card is exported from
//! pons's own readings (`--export-bdl`, [`export`]). Play: Monte-Carlo
//! double-dummy from the engine's own view ([`play`]).
//!
//! ```text
//! pons-icbc [--system american|basic|advanced|bws|strawberry]
//!           [--worlds-lead N] [--worlds-play N] [--seed S]
//! pons-icbc [--system …] --bid-out N [--seed S]          # a self-play corpus
//! pons-icbc [--system …] --export-bdl CORPUS [--max-rules N] [--max-bytes N]
//! ```

mod card;
mod export;
mod notation;
mod play;

use contract_bridge::auction::{Call, RelativeVulnerability};
use contract_bridge::{AbsoluteVulnerability, Hand, Seat};
use notation as nt;
use pons::bidding::agreements::Agreements;
use pons::bidding::context::relative;
use pons::bidding::{Inferences, Partnership, Table};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, Write};
use std::time::Instant;

const PROTOCOL: &str = "icbc-engine/0.1-draft";

struct Config {
    worlds_lead: usize,
    worlds_play: usize,
    seed: String,
}

struct Board {
    id: String,
    dealer: Seat,
    vul: AbsoluteVulnerability,
    hand: Hand,
    auction: Vec<Call>,
    view: Option<play::View>,
    /// pons's reading of the auction from our seat, computed once per board
    inferences: Option<Inferences>,
}

struct Engine {
    config: Config,
    partnership: Partnership,
    instance: String,
    seat: Option<Seat>,
    /// Standard: our partnership's registered card, from `match.start`
    card: Option<card::Card>,
    board: Option<Board>,
    /// Mean solve time per world, for fitting the world count to the clock
    ms_per_world: f64,
    /// The same at the opening lead
    ms_per_lead_world: f64,
    out: std::io::Stdout,
}

fn log(msg: &str) {
    eprintln!("pons-icbc: {msg}");
}

impl Engine {
    fn send(&mut self, v: &Value) {
        let mut out = self.out.lock();
        // One line per message, flushed at once (PROTOCOL.md §2).
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    }

    fn rng(&self, salt: &str) -> StdRng {
        let mut h = DefaultHasher::new();
        (&self.config.seed, &self.instance, salt).hash(&mut h);
        StdRng::seed_from_u64(h.finish())
    }

    fn handle(&mut self, m: &Value) -> bool {
        let ty = m["type"].as_str().unwrap_or("");
        let id = m["id"].as_str().unwrap_or("").to_owned();
        match ty {
            "hello" => {
                let offered = m["protocol"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v == PROTOCOL));
                if !offered {
                    log("no supported protocol version offered");
                    std::process::exit(1);
                }
                self.instance = m["instance"].as_str().unwrap_or("").to_owned();
                self.send(&json!({"type": "hello.ok", "re": id, "protocol": PROTOCOL}));
            }
            "match.start" => {
                self.seat = m["seat"].as_str().and_then(nt::seat);
                self.card = None;
                if let Some(seat) = self.seat {
                    let side = if matches!(seat, Seat::North | Seat::South) {
                        "NS"
                    } else {
                        "EW"
                    };
                    let registered = &m["cards"][side]["card"];
                    if !registered.is_null() {
                        match card::Card::load(registered) {
                            Ok(c) => self.card = Some(c),
                            Err(e) => {
                                log(&format!("card not usable, no alerts or explanations: {e}"))
                            }
                        }
                    }
                }
                self.send(&json!({"type": "ready", "re": id}));
            }
            "board.start" => self.board_start(m),
            "call.request" => {
                let call = self.choose_call(m);
                let mut reply = json!({"type": "call", "re": id, "call": call});
                // Self-alerting (PROTOCOL.md §6.1): as the registered card requires.
                if let Some((kind, rule)) = self.disclosure(&call) {
                    reply["disclosure"] = json!({"kind": kind, "rule": rule});
                }
                self.send(&reply);
            }
            "auction.call" => {
                if let (Some(b), Some(c)) = (&mut self.board, m["call"].as_str().and_then(nt::call))
                {
                    b.auction.push(c);
                }
            }
            "auction.end" => self.auction_end(m),
            "dummy" => {
                if let (Some(view), Some(seat), Some(hand)) = (
                    self.board.as_mut().and_then(|b| b.view.as_mut()),
                    m["seat"].as_str().and_then(nt::seat),
                    nt::hand(&m["hand"]),
                ) {
                    view.show_dummy(seat, hand);
                }
            }
            "play.request" => {
                let card = self.choose_card(m);
                self.send(&json!({"type": "play", "re": id, "card": card}));
            }
            "play.card" => {
                if let (Some(view), Some(seat), Some(card)) = (
                    self.board.as_mut().and_then(|b| b.view.as_mut()),
                    m["seat"].as_str().and_then(nt::seat),
                    m["card"].as_str().and_then(nt::card),
                ) {
                    view.apply(seat, card);
                }
            }
            "board.end" => self.board = None,
            // Standard only: partner's call as the registered card explains it.
            "explain.query" => {
                let meaning = self.explain(m);
                self.send(&json!({"type": "explain.answer", "re": id, "meaning": meaning}))
            }
            // Nothing to learn between boards yet: close windows at once.
            "compute.window" => self.send(&json!({"type": "compute.done", "re": id})),
            "checkpoint" => self.send(&json!({"type": "checkpoint.done", "re": id})),
            "shutdown" => {
                self.send(&json!({"type": "bye", "re": id}));
                return false;
            }
            "error" => log(&format!("director error: {m}")),
            // board.record, match.end, compute.stop, explain.response, challenge.*,
            // and any type a later draft adds: nothing to do (PROTOCOL.md §3 rule 4).
            _ => {}
        }
        true
    }

    /// The disclosure our card requires for our next call, with the rule it comes from
    fn disclosure(&self, call: &str) -> Option<(&'static str, String)> {
        let (card, b) = (self.card.as_ref()?, self.board.as_ref()?);
        let m = card.meaning(b.dealer, b.vul, &b.auction, nt::call(call)?)?;
        Some((m.disclosure()?, m.rule.to_owned()))
    }

    /// Our card's meaning of partner's call at `index` (`null`: no agreement)
    fn explain(&self, m: &Value) -> Value {
        let (Some(card), Some(b)) = (&self.card, &self.board) else {
            return Value::Null;
        };
        let index = m["index"].as_u64().and_then(|i| usize::try_from(i).ok());
        let call = m["call"].as_str().and_then(nt::call);
        let (Some(index), Some(call)) = (index, call) else {
            return Value::Null;
        };
        if index >= b.auction.len() || b.auction[index] != call {
            log("explain.query about a call we have not seen");
            return Value::Null;
        }
        card.meaning(b.dealer, b.vul, &b.auction[..index], call)
            .map_or(Value::Null, |found| found.meaning.clone())
    }

    fn board_start(&mut self, m: &Value) {
        let (Some(dealer), Some(vul), Some(hand)) = (
            m["dealer"].as_str().and_then(nt::seat),
            m["vul"].as_str().and_then(nt::vul),
            nt::hand(&m["hand"]),
        ) else {
            log("unreadable board.start");
            return;
        };
        self.board = Some(Board {
            id: m["board"].as_str().unwrap_or("").to_owned(),
            dealer,
            vul,
            hand,
            auction: Vec::new(),
            view: None,
            inferences: None,
        });
    }

    fn choose_call(&self, m: &Value) -> String {
        let legal: Vec<&str> = m["legal"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let Some(b) = &self.board else {
            return "P".into();
        };
        let table = Table::new(&self.partnership, &self.partnership, b.dealer, b.vul);
        let mut auction = contract_bridge::auction::Auction::new();
        for &c in &b.auction {
            if auction.try_push(c).is_err() {
                log("auction out of step; passing");
                return "P".into();
            }
        }
        let call = nt::call_str(table.next_call(b.hand, &auction));
        if legal.contains(&call.as_str()) {
            call
        } else {
            "P".into()
        }
    }

    fn auction_end(&mut self, m: &Value) {
        let Some(me) = self.seat else { return };
        let c = &m["contract"];
        let Some(b) = &mut self.board else { return };
        if c.is_null() {
            return;
        }
        let (Some(level), Some(strain), Some(declarer)) = (
            c["level"].as_u64().and_then(|l| u8::try_from(l).ok()),
            c["strain"].as_str().and_then(nt::strain),
            c["declarer"].as_str().and_then(nt::seat),
        ) else {
            log("unreadable contract");
            return;
        };
        b.view = Some(play::View::new(me, b.hand, strain, level, declarer));
        // Read the auction as the player to act would: drop only trailing passes
        // until our seat is on turn (the last non-pass call is within the final four).
        let len = b.auction.len();
        let cut = (len.saturating_sub(3)..=len)
            .find(|&k| Seat::ALL[(b.dealer as usize + k) % 4] == me)
            .unwrap_or(len);
        let vul: RelativeVulnerability = relative(b.vul, me);
        b.inferences = Some(self.partnership.infer(vul, &b.auction[..cut]));
    }

    fn choose_card(&mut self, m: &Value) -> String {
        let legal: Vec<String> = m["legal"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let fallback = legal.last().cloned().unwrap_or_default();
        let decision_ms = m["clock"]["decisionMs"].as_f64().unwrap_or(10_000.0);
        let board_ms = m["clock"]["boardMs"].as_f64().unwrap_or(120_000.0);
        let trick = m["trick"].as_u64().unwrap_or(1);
        let salt = format!(
            "{}:{}:{}",
            self.board.as_ref().map_or("", |b| b.id.as_str()),
            trick,
            m["seat"]
        );
        let mut rng = self.rng(&salt);
        let Some(b) = &self.board else {
            return fallback;
        };
        let (Some(view), Some(inferences)) = (&b.view, &b.inferences) else {
            return fallback;
        };
        if m["seat"].as_str().and_then(nt::seat) != Some(view.mover()) {
            log("play.request for an unexpected seat; playing the director's fallback");
            return fallback;
        }
        // Fit the worlds to the clock: a third of the decision, and a fair share
        // of what is left of the board allowance (up to 26 more decisions). The
        // opening lead is far dearer per world, so it keeps its own estimate, and
        // the deadline stops the solving if the estimate is wrong.
        let lead = view.trick.is_empty() && trick == 1;
        let wanted = if lead {
            self.config.worlds_lead
        } else {
            self.config.worlds_play
        };
        let remaining = (14 - trick) as f64 * 2.0;
        let budget = (decision_ms / 3.0).min(board_ms / remaining.max(1.0));
        let estimate = if lead {
            self.ms_per_lead_world
        } else {
            self.ms_per_world
        };
        let n = ((budget / estimate.max(0.1)) as usize).clamp(4, wanted.max(4));
        let started = Instant::now();
        let deadline = started + std::time::Duration::from_secs_f64(budget / 1000.0);
        let (card, solved) = play::choose(view, inferences, &mut rng, n, Some(deadline));
        if solved > 0 {
            let per = started.elapsed().as_secs_f64() * 1000.0 / solved as f64;
            let e = if lead {
                &mut self.ms_per_lead_world
            } else {
                &mut self.ms_per_world
            };
            *e = 0.7 * *e + 0.3 * per;
        }
        let card = nt::card_str(card);
        if legal.contains(&card) {
            card
        } else {
            fallback
        }
    }
}

/// `--bid-out N`: bid `N` random boards with the selected system at all four
/// seats and print each as one JSON line (`{"board","dealer","vul","hands","calls"}`),
/// for checking a convention card against what the engine actually bids.
fn bid_out(partnership: &Partnership, n: usize, seed: &str) {
    const VUL: [&str; 16] = [
        "None", "NS", "EW", "All", "NS", "EW", "All", "None", "EW", "All", "None", "NS", "All",
        "None", "NS", "EW",
    ];
    let mut h = DefaultHasher::new();
    ("bid-out", seed).hash(&mut h);
    let mut rng = StdRng::seed_from_u64(h.finish());
    let mut out = std::io::stdout().lock();
    for k in 0..n {
        let dealer = Seat::ALL[k % 4];
        let vul_name = VUL[k % 16];
        let vul = nt::vul(vul_name).expect("a valid vulnerability");
        let deal = contract_bridge::deck::full_deal(&mut rng);
        let table = Table::new(partnership, partnership, dealer, vul);
        let auction = table.bid_out(&deal);
        let hands: serde_json::Map<String, Value> = Seat::ALL
            .iter()
            .map(|&s| (s.letter().to_string(), nt::hand_value(deal[s])))
            .collect();
        let calls: Vec<String> = auction.iter().map(|&c| nt::call_str(c)).collect();
        let line = json!({"board": k + 1, "dealer": dealer.letter().to_string(), "vul": vul_name, "hands": hands, "calls": calls});
        let _ = writeln!(out, "{line}");
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let config = Config {
        worlds_lead: arg(&args, "--worlds-lead")
            .and_then(|v| v.parse().ok())
            .unwrap_or(48),
        worlds_play: arg(&args, "--worlds-play")
            .and_then(|v| v.parse().ok())
            .unwrap_or(32),
        seed: arg(&args, "--seed").unwrap_or_default(),
    };
    let system = arg(&args, "--system").unwrap_or_else(|| "american".into());
    let partnership = match system.as_str() {
        "american" => pons::american(&Agreements::default()),
        "basic" => pons::american_basic(),
        "advanced" => pons::american_advanced(),
        "bws" => pons::american_bws(),
        "strawberry" => pons::strawberry(&Agreements::default()),
        other => {
            log(&format!("unknown system {other}"));
            std::process::exit(2);
        }
    }
    .bind();
    if let Some(corpus) = arg(&args, "--export-bdl") {
        let text = std::fs::read_to_string(&corpus).unwrap_or_else(|e| {
            log(&format!("{corpus}: {e}"));
            std::process::exit(2);
        });
        let max_rules = arg(&args, "--max-rules")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1500);
        let max_bytes = arg(&args, "--max-bytes")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1_900_000);
        let id = format!("pons.{system}");
        let title = format!("pons {system} (exported from pons's readings)");
        let card = export::export(&partnership, &text, &id, &title, max_rules, max_bytes);
        println!("{card}");
        return;
    }
    if let Some(n) = arg(&args, "--bid-out").and_then(|v| v.parse::<usize>().ok()) {
        bid_out(&partnership, n, &config.seed);
        return;
    }
    let mut engine = Engine {
        config,
        partnership,
        instance: String::new(),
        seat: None,
        card: None,
        board: None,
        ms_per_world: 20.0,
        ms_per_lead_world: 100.0,
        out: std::io::stdout(),
    };
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(m) => {
                if !engine.handle(&m) {
                    break;
                }
            }
            Err(e) => log(&format!("unparseable line: {e}")),
        }
    }
}
