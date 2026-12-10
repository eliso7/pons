#!/bin/sh
# Build the engine and assemble the submission directory: manifest.json, bin/, and
# cards/pons-american.json, the BDL card exported from pons's own readings (Standard).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
CARGO_TARGET_DIR="$here/../target" cargo build --release --locked 2>/dev/null || CARGO_TARGET_DIR="$here/../target" cargo build --release
mkdir -p submission/bin submission/cards
cp "$here/../target/release/pons-icbc" submission/bin/pons-icbc
# The card covers the positions pons reaches most often in 20,000 seeded self-play
# boards, so the same build always registers the same card.
corpus=$(mktemp)
trap 'rm -f "$corpus"' EXIT
submission/bin/pons-icbc --bid-out 20000 --seed export > "$corpus"
submission/bin/pons-icbc --export-bdl "$corpus" > submission/cards/pons-american.json
echo "submission ready: $here/submission"
