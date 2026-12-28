#!/usr/bin/env bash
# Inspect exactly the files the host opens. Promotion must not execute downloaded code.
set -euo pipefail
out=${1:?expected a folder with all three host packages}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for format in deb rpm pkg.tar.zst; do
  files=("$out"/*-linux-x86_64."$format")
  [[ ${#files[@]} == 1 && -s ${files[0]} ]] || { echo "Expected one $format package" >&2; exit 1; }
  for name in librltsnet.so libzt.so; do
    for file in "$name" "$name.notices.txt"; do
      path=usr/lib/rubylight/$file
      if [[ $format == deb ]]; then
        bsdtar -xOf "${files[0]}" 'data.tar.*' | bsdtar -xOf - "$path" > "$work/$file"
      else
        bsdtar -xOf "${files[0]}" "$path" > "$work/$file"
      fi
    done
  done
  python3 client/protocol/traverse/verify_networks.py linux "$work" --linux-arch amd64
done
