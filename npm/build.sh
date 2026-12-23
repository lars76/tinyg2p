#!/bin/sh
# Build the npm package here: pkg/, models/, models.js, models.d.ts, README.md and LICENSE. Needs the
# wasm32-unknown-unknown target and the wasm-bindgen CLI.
set -eu
cd "$(dirname "$0")"
want=$(sed -n 's/^wasm-bindgen = "=\(.*\)"$/\1/p' Cargo.toml)
have=$(wasm-bindgen --version | cut -d' ' -f2)
if [ "$want" != "$have" ]; then
  echo "wasm-bindgen $have is installed, Cargo.toml needs $want" >&2
  exit 1
fi
# The panic messages in the wasm name source files: keep the folders of this machine out of them.
root=$(cd .. && pwd)
RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$root=tinyg2p --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo" \
  cargo build --release --locked --target wasm32-unknown-unknown
rm -rf pkg models models.js models.d.ts
wasm-bindgen --target web --no-typescript --remove-name-section --out-dir pkg \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/tinyg2p_wasm.wasm"
mkdir models
cp ../tinyg2p/models/*.model.gz models/
cp ../README.md ../LICENSE .
# The languages are the model files. Each URL is written out, so bundlers find the models and emit them as assets.
tags=$(for f in models/*.model.gz; do f=${f#models/}; echo "${f%.model.gz}"; done)
{
  echo "// Made by build.sh from the model files."
  echo "export default {"
  for t in $tags; do echo "  \"$t\": () => new URL(\"./models/$t.model.gz\", import.meta.url),"; done
  echo "};"
} > models.js
echo "/** The language tags of the shipped models. */
export type Language = $(printf '"%s" | ' $tags | sed 's/ | $//');" > models.d.ts
