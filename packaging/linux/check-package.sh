#!/usr/bin/env bash
# Install, start and remove the package in the folder $1 that fits this distribution. It changes the
# system it runs on, so only in a container that is thrown away:
#
#   docker run --rm -v "$PWD:/check:ro" debian:13 bash /check/packaging/linux/check-package.sh /check/<folder>
set -euo pipefail
packages=$1
# A mirror that is away for a moment must not hold up a release. The install itself runs once, so
# that a package that fails the first time counts.
again() {
	for pause in 10 30 60; do
		"$@" && return
		echo "trying again in $pause seconds: $*" >&2
		sleep "$pause"
	done
	"$@"
}
[[ -e /.dockerenv ]] || { echo "Only in a container: this installs and removes packages." >&2; exit 64; }
if command -v apt-get >/dev/null; then
	export DEBIAN_FRONTEND=noninteractive
	again apt-get update -q -o APT::Update::Error-Mode=any
	install=(apt-get install -y -q --no-install-recommends curl "$packages"/*.deb)
	again "${install[@]}" --download-only
	remove=(apt-get purge -y -q rubylight)
elif command -v pacman >/dev/null; then
	again pacman -Syuw --noconfirm --needed curl
	pacman -Su --noconfirm --needed curl
	install=(pacman -U --noconfirm "$packages"/*.pkg.tar.zst)
	again "${install[@]}" --downloadonly
	remove=(pacman -R --noconfirm rubylight)
elif command -v zypper >/dev/null; then
	again zypper --non-interactive refresh
	needed=(--no-recommends --allow-unsigned-rpm curl util-linux "$packages"/*.rpm)
	again zypper --non-interactive install --download-only "${needed[@]}"
	install=(zypper --non-interactive install "${needed[@]}")
	remove=(zypper --non-interactive remove rubylight)
else
	install=(dnf install -y --setopt=install_weak_deps=False curl util-linux "$packages"/*.rpm)
	again "${install[@]}" --downloadonly
	remove=(dnf remove -y rubylight)
fi
"${install[@]}"
if [[ ${RUBYLIGHT_NETWORK_SDKS:-0} == 1 ]]; then
  for lib in librltsnet.so libzt.so; do
    file=/usr/lib/rubylight/$lib
    [[ -s $file && -s $file.notices.txt ]]
    read -r name label digest < "$file.notices.txt"
    [[ $name == "$lib" && $label == SHA256 && $digest == "$(sha256sum "$file" | cut -d' ' -f1)" ]]
  done
fi
rubylight --version
[[ -s /usr/lib/rubylight/package && -s /usr/share/polkit-1/actions/io.github.ramazankara.rubylight.policy ]]
# The root half of an update refuses anybody it isn't started for.
useradd -m -U tester
tester=(setpriv --reuid=tester --regid=tester --clear-groups env HOME=/home/tester)
if [[ ${RUBYLIGHT_NETWORK_SDKS:-0} == 1 ]]; then
  "${tester[@]}" rubylight --check-private-networks
fi
refused=$("${tester[@]}" /usr/lib/rubylight/rubylight-update v99.0.0 2>&1 </dev/null) && exit 1
[[ $refused == *pkexec* ]]
"${tester[@]}" rubylight --config-dir /home/tester/profile --no-tray --bind 127.0.0.1 >/tmp/host.log 2>&1 &
for _ in $(seq 60); do
	page=$(curl -skL https://localhost:47990/ || true)
	[[ $page != *'<html'* ]] || break
	sleep 0.5
done
[[ $page == *'<html'* ]] || { tail -n 40 /tmp/host.log; echo "error: the console did not answer" >&2; exit 1; }
kill %1
wait %1 || true
"${remove[@]}"
[[ ! -e /usr/lib/rubylight && ! -e /usr/bin/rubylight ]]
echo "installed, started and removed on $(. /etc/os-release && echo "$PRETTY_NAME")"
