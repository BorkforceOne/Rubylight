#!/usr/bin/env bash
# ./build.sh [output directory] [makepkg options]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work="$here/work"
if [[ $# -gt 0 && $1 != -* ]]; then
  work=$1
  shift
fi
mkdir -p "$work"
PKGDEST=$(cd "$work" && pwd)
export PKGDEST BUILDDIR="$PKGDEST"
cd "$here"
exec makepkg "$@"
