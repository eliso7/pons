# pons-icbc

A bridge engine for the International Computer Bridge Championship (ICBC) engine protocol,
`icbc-engine/0.1-draft`, built on [pons](https://github.com/jdh8/pons) by Chen-Pang He. This
directory is an addition in the `icbc` branch of a fork. The pons library itself is unchanged, and
this crate depends on it by path.

pons is licensed under Apache-2.0, and so is this crate.

## What it does

The engine reads one JSON message per line on stdin and writes its answers on stdout. Logs go to
stderr. It handles every message of the protocol:

| Protocol | pons-icbc |
|---|---|
| `call.request` | pons's bidding system decides the call: by default `american()`, the 2/1 game-forcing system. `--system basic\|advanced\|bws\|strawberry` selects another. |
| `play.request` | Monte-Carlo double-dummy from the engine's own seat ([`src/play.rs`](src/play.rs)). It samples hidden layouts consistent with the cards played, the show-outs and pons's reading of the auction, solves each one with DDS (`Target::Legal`), and plays the card that reaches its side's target in the most worlds. That target is the contract for declarer and the setting trick for the defenders. Ties go to mean tricks. Declarer also plays dummy's cards. |
| clocks | The number of worlds (`--worlds-lead`, default 48; `--worlds-play`, default 32) is cut to fit a third of `decisionMs` and a fair share of `boardMs`. It is calibrated on the measured solve time per world. |
| `compute.window`, `checkpoint`, `shutdown` | Answered at once. The engine does not learn between boards and keeps no state. |
| `call` disclosures (Standard) | The engine alerts or announces exactly where its registered card says so, naming the card rule ([`src/card.rs`](src/card.rs)). |
| `explain.query` (Standard) | Answers with the card's meaning of partner's call, or `null` (no agreement) where the card is silent. It reads the same card the director reads, with the same rule matching, so answers never differ from the card. |
| unknown messages and fields | Ignored, as §3 of the protocol requires. |

Decisions are seeded from `--seed`, the instance id, the board and the trick, so a match with the
same ids replays the same way.

## The convention card (Standard)

The Standard Championship needs a registered BDL card. pons has no written card for BDL, so
`--export-bdl` derives one from pons's own **readings** ([`src/export.rs`](src/export.rs)): for
an auction and a call, `Partnership::infer` gives what the caller has shown once the call is
made, as a box of HCP, points, support points, suit lengths and suit HCP. It also says whether a
book rule made the call and whether that rule alerts it.

- **Which auctions.** The positions pons reaches most often in seeded self-play (`--bid-out`).
  At each position, every call that narrows pons's reading of the caller is exported, not just
  the call that was played.
- **Conditions.** BDL matches the auction from the opening, so each position becomes a rule keyed
  by `seat` (before the opening) or `passedHand`, and by `vul` only where the readings differ by
  vulnerability. Rules that differ only in one condition are merged.
- **Budget.** BDL allows 2,000 rules, 400 definitions and 2 MB. The most repeated hand boxes become
  named definitions (`h1`, `h2`, …). The exporter keeps the longest run of positions, most frequent
  first, that fits.
- **What BDL cannot say.** BDL has no name for points (HCP plus an upgrade of 0–2), support
  points or fifths. The card carries the HCP bounds they imply. pons's readings have no forcing
  status, so artificial calls are shown as forcing for one round and natural calls as
  non-forcing. The card's description says both.

`build-submission.sh` exports the card from 20,000 seeded boards, so the same build registers the
same card. Today that is 891 rules covering 58% of the corpus's calls; everywhere else calls are
undiscussed. Checked with `bdl/cli/check-engine.ts` (ICBC standards workspace) on 400 fresh
boards, 18 of 1,800 explained calls broke the card. Those are pons bidding outside its own
reading, for example 1♠–1NT with 18 HCP. The director does not police hands at the table, but
reviewers can see these cases.

## Limits

- **Opponents are read through the engine's own system.** In both championships, the engine
  reads the opponents' calls as if they played its own system, even when their card is in
  `match.start`. Against a different system, its inferences are therefore approximate.
- **The engine never asks for explanations.** It answers them but does not request any.
- **The defenders do not signal.** Each seat plays its own single-dummy view, and there are no
  carding agreements yet.
- **Slow opening leads.** Solving stops at a deadline set from the clock. A single double-dummy
  solve cannot be interrupted, though, and at some opening leads one costs several seconds, so a
  rare lead takes up to about 4 s. The manifest declares 5 s.

## Build and run

Rust 1.93 or later (`rustup toolchain install stable`):

```sh
icbc/build-submission.sh          # builds the binary into icbc/submission/bin/ and exports the card
```

`icbc/submission/` is then a complete ICBC submission for both championships:
[`manifest.json`](submission/manifest.json), the binary, and `cards/pons-american.json`. With the ICBC standards workspace (the reference director), run:

```sh
node protocol/cli/run-match.ts --championship unrestricted --manifest-a path/to/icbc/submission \
  --b "path/to/icbc/submission/bin/pons-icbc --system strawberry" --boards 8 --record record.json
```

Other systems' cards, for example to give an opponent a card:

```sh
pons-icbc --system strawberry --bid-out 20000 --seed export > corpus.ndjson
pons-icbc --system strawberry --export-bdl corpus.ndjson [--max-rules 1500] [--max-bytes 1900000] > strawberry.json
```

## Tests

```sh
cd icbc && cargo test --release
```
