#!/usr/bin/env bash
# Builds the container image of rubylight.de and names it after today and the commit: deploy/build.sh [name:tag]
#
# Who runs the site is read from owner.env beside this file, or from the environment (owner.env.example explains it).
# It stops when a version in the release notes has no date yet, and names the command that fetches it.
# SITE_RELEASE=0 builds without those details and dates, to try something out. Such an image must not go online.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.."

if [ -f "$here/owner.env" ]; then
  while IFS= read -r line || [ -n "$line" ]; do
    case $line in SITE_OWNER_*=*) export "${line%$'\r'}" ;; esac
  done < "$here/owner.env"
fi

changed=$(git status --porcelain)
image=${1:-rubylight-www:$(date +%F)-$(git rev-parse --short=7 HEAD)${changed:+-changed}}

# Docker is sent what git knows and nothing else: no key, no address, no old build. It also starts from nothing each
# time, so that a new image has the newest fixes for the web server.
git ls-files -z --cached --others --exclude-standard | tar --create --null --no-recursion --ignore-failed-read --files-from=- |
  docker build --no-cache --tag "$image" --file www/Dockerfile \
    --build-arg SITE_RELEASE --build-arg SITE_OWNER_NAME --build-arg SITE_OWNER_STREET --build-arg SITE_OWNER_CITY \
    --build-arg SITE_OWNER_COUNTRY --build-arg SITE_OWNER_MAIL --build-arg SITE_OWNER_PHONE --build-arg SITE_OWNER_CONTACT \
    --build-arg SITE_OWNER_TAX -
docker image prune --force --filter label=stage=rubylight-www-build > /dev/null
echo "Built $image"
