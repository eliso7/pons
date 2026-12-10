#!/bin/sh
# Build the engine and assemble the submission directory (manifest.json + bin/).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
CARGO_TARGET_DIR="$here/../target" cargo build --release --locked 2>/dev/null || CARGO_TARGET_DIR="$here/../target" cargo build --release
mkdir -p submission/bin
cp "$here/../target/release/pons-icbc" submission/bin/pons-icbc
echo "submission ready: $here/submission"
