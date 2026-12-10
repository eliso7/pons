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
| reading the opponents | See [below](#reading-the-opponents). Their calls are read from their registered card where they have one, and from their own past hands where pons has been misreading them. |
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

## Reading the opponents

pons reads every call through its own system. Against opponents who play something else, that
reading of their hands is wrong, and the card play samples the wrong layouts. The opponent model
([`src/model.rs`](src/model.rs)) reads the opponents' calls from what is known of *their*
agreements. Where it has a reading of an opponent's calls, that reading replaces pons's own for
that player when hidden hands are sampled.

- **Their card (Standard).** `match.start` carries the opponents' registered card. Each of their
  calls is read as the card's meaning: any hand type's promise without its denials. If the card
  uses BDL that this engine's matcher does not read, the engine asks the director instead
  (`explain.request`, at most 3 per decision, during its own turn to call). BDL predicates are
  evaluated in three-valued logic. Anything not evaluated (losers, keycards, unresolved
  variables) is unknown, and an unknown result never rejects a hand.
- **Their past hands (both championships).** `board.record` shows every hand, so each call the
  opponents made in either room is remembered: the caller's HCP, suit lengths, and whether pons's
  own reading of that call admitted the hand. Where pons has been wrong about most of the hands
  in a situation (2 sightings of the exact auction, or 4 of the coarse situation), a later call
  there is read as a hand like those: HCP widened by 2 or 3, and only the long suits and
  shortnesses that every sighting shared. Elsewhere pons's reading stands.

The engine checks itself. After each board it scores its readings against the true hands and
logs a summary at `match.end`: how often each reading admitted the real hand, and how many random
hands it kept. On 16 Standard boards against the sample Acol card engine (weak notrump), the
model read 5 to 9 opponent hands per instance. It admitted the true hand every time and kept
about 20% of random hands. On the same hands, pons's own reading admitted the true hand 22–40%
of the time. Against the other pons system (Strawberry), pons already reads the calls well (85%
or more), so the learned reading never took over in 24 boards. The card reading there is about
as good as pons's own.

`--readings FILE` writes this out for demonstrations. After each board, each seat appends one
JSON line per opponent: how each of their calls was read (`pons`, `card`, `asked` or
`learned`), the spread of hands that pons's own reading and the reading used allowed (the share
of the possible hands kept, and the middle 90% of HCP and suit lengths), the hand held, and
whether each reading allowed it. The four seats of a team can share one file. Nothing in it
reaches the director. The ICBC demo shows it under each board.

## Limits

- **The bidding still reads the opponents through pons's own system.** The model informs the
  card play only. pons's bidding engine takes the opponents' system as a pons system, so it
  cannot use their card.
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
