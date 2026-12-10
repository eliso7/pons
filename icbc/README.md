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
| `explain.query` (Standard) | Answers `null`, meaning no agreement. See the limits below. |
| unknown messages and fields | Ignored, as §3 of the protocol requires. |

Decisions are seeded from `--seed`, the instance id, the board and the trick, so a match with the
same ids replays the same way.

## Limits of this first version

- **Unrestricted only.** The Standard Championship needs a registered BDL convention card. pons
  can already generate a BBA card from its live agreements (`src/bidding/card.rs`). A BDL
  exporter on the same model is the natural next step. Until then the engine makes no alerts and
  answers no explanations.
- **Opponents are read through the engine's own system.** Without cards (the Unrestricted
  Championship), the engine reads the opponents' calls as if they played its own system. Against
  a different system, its inferences are therefore approximate.
- **The defenders do not signal.** Each seat plays its own single-dummy view, and there are no
  carding agreements yet.

## Build and run

Rust 1.93 or later (`rustup toolchain install stable`):

```sh
icbc/build-submission.sh          # builds and copies the binary to icbc/submission/bin/
```

`icbc/submission/` is then a complete ICBC submission: [`manifest.json`](submission/manifest.json)
plus the binary. With the ICBC standards workspace (the reference director), run:

```sh
node protocol/cli/run-match.ts --championship unrestricted --manifest-a path/to/icbc/submission \
  --b "path/to/icbc/submission/bin/pons-icbc --system strawberry" --boards 8 --record record.json
```

## Tests

```sh
cd icbc && cargo test --release
```
