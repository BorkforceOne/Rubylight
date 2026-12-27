#!/usr/bin/env bash
# Build the native host, launcher, MCP server, SDK and Linux console for stage.sh.
set -euo pipefail
umask 022
build=$(realpath -e "${1:?expected a build directory}")
cd "$(dirname "$0")/../.."

# dev.py picks an available shared target directory. Collect this build's
# outputs as Cargo reports them, without guessing or scanning other slots.
python3 tools/dev.py cargo -- build --release --locked -p butterpollo \
  -p rubylight-mcp -p rubylight-linux-limiter -p rubylight-linux-encode --message-format=json-render-diagnostics |
  jq -r 'select(.reason=="compiler-artifact") | .filenames[] |
         select(test("/(butterpollo(-start)?|rubylight-(mcp|update|encode-worker)|librubylight_linux_limiter[.]so)$"))' |
  while IFS= read -r file; do install -Dm755 -t "$build/bin" "$file"; done
python3 tools/dev.py cargo -- metadata --format-version 1 --locked --filter-platform "$(rustc -vV | sed -n 's/^host: //p')" |
  jq '[.packages[] | {name,version,license,repository,source}]' >"$build/rust-dependencies.json"
PYROWAVE_WORKDIR="$build/pyrowave-work" rust/tools/build_pyrowave_linux.sh "$build/pyrowave"

# npm ci replaces node_modules. Keep both that and dist out of the checkout.
export RUBYLIGHT_RUST_SOURCES="$PWD/rust"
mkdir -p "$build/web"
bsdtar -C rust/web --exclude=node_modules --exclude=dist -cf - . | bsdtar -C "$build/web" -xf -
cd "$build/web"
npm ci --no-audit --no-fund
RUBYLIGHT_TARGET=linux npm run build
