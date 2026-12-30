#!/bin/sh
# Installs Rubylight on Linux, or updates it to the newest release:
#
#   curl -fsSL https://rubylight.de/install.sh | sh
#
# It downloads the package for this distribution from GitHub, checks it and hands it to the
# package manager, which asks for your password. On SteamOS, whose system is read-only, it goes to
# your home folder and needs no password.
set -eu

repository=https://github.com/RamazanKara/Rubylight

stop() {
	printf '\n%s\n' "$1" >&2
	exit 1
}
has() { command -v "$1" >/dev/null 2>&1; }

# A function, so that a download that breaks off half-way runs nothing.
main() {
	guide="See $repository/blob/main/docs/linux-install.md"
	[ "$(uname -s) $(uname -m)" = 'Linux x86_64' ] || stop "Rubylight's packages are for Linux on 64-bit Intel and AMD processors. $guide"
	has curl || stop 'Install curl first, then run this again.'
	glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | sed 's/^glibc //')
	[ "$(printf '%s\n' 2.39 "${glibc:-0}" | sort -V | head -n1)" = 2.39 ] ||
		stop "This distribution is too old for the package. It needs Ubuntu 24.04, Debian 13, Fedora 40 or newer. $guide"

	# By name, because apt, dnf and pacman can also be installed on the others.
	image=
	[ ! -e /run/ostree-booted ] || image=image
	case "$image $(. /etc/os-release && echo "${ID:-} ${ID_LIKE:-}") " in
	*' steamos '*) format=pkg.tar.zst manager=home ;;
	image*) format=rpm manager=rpm-ostree ;;
	*' debian '* | *' ubuntu '*) format=deb manager=apt ;;
	*' arch '*) format=pkg.tar.zst manager=pacman ;;
	*suse*) format=rpm manager=zypper ;;
	*' fedora '* | *' rhel '*) format=rpm manager=dnf ;;
	*) stop "There is no package for this distribution. $guide" ;;
	esac

	latest=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$repository/releases/latest") || stop 'GitHub did not answer. Try again later.'
	tag=${latest##*/}
	package=rubylight-${tag#v}-linux-x86_64.$format
	folder=$(mktemp -d)
	trap 'rm -rf "$folder"' EXIT
	# The package manager reads the file as another user.
	chmod 755 "$folder"
	cd "$folder"
	echo "Downloading Rubylight ${tag#v}"
	curl -fsSL -O "$repository/releases/download/$tag/SHA256SUMS-linux" ||
		stop "Release ${tag#v} has no Linux packages. $guide"
	curl -fL --progress-bar -O "$repository/releases/download/$tag/$package" || stop 'The download broke off. Try again.'
	grep " $package\$" SHA256SUMS-linux | sha256sum -c --quiet - || stop 'The download is damaged. Try again.'

	new=true start=rubylight-start
	[ ! -e /usr/lib/rubylight/package ] || new=false
	if [ $manager = home ]; then
		[ "$(id -u)" != 0 ] || stop 'Run this without sudo, as the user whose desktop you want to stream.'
		home=$HOME/.local/lib/rubylight
		[ ! -e "$home/app" ] || new=false
		start=$HOME/.local/bin/rubylight-start
	elif [ "$(id -u)" = 0 ]; then
		root=
	elif has sudo; then
		root=sudo
	else
		stop "Run this as root, or install sudo: $manager needs it."
	fi
	case $manager in
	home)
		bsdtar -xOf "$folder/$package" usr/lib/rubylight/rubylight-home >"$folder/rubylight-home"
		sh "$folder/rubylight-home" update "$folder/$package"
		[ -e /etc/udev/rules.d/60-rubylight-input.rules ] || printf '\nPlayStation and Nintendo controllers of your devices are Xbox controllers here until you run:\n  ~/.local/bin/rubylight-home controllers\nIt explains what it changes and asks for your password. Xbox controllers need nothing.\n'
		;;
	apt)
		$root apt-get update -q || true
		$root apt-get install -y "$folder/$package"
		;;
	pacman)
		$root pacman -U --noconfirm "$folder/$package" ||
			stop "pacman did not install it. If it couldn't find some files, update the system with sudo pacman -Syu and run this again."
		;;
	dnf) $root dnf install -y "$folder/$package" ;;
	zypper) $root zypper --non-interactive install --allow-unsigned-rpm "$folder/$package" ;;
	rpm-ostree)
		if rpm -q rubylight >/dev/null 2>&1; then
			$root rpm-ostree uninstall rubylight --install "$folder/$package"
		else
			$root rpm-ostree install --idempotent "$folder/$package"
		fi
		printf '\nRubylight %s is installed. Restart the PC and open Rubylight from the applications menu. If Steam starts in Game Mode, switch to Desktop Mode first.\n' "${tag#v}"
		exit 0
		;;
	esac

	# Also over a profile from before, for which the first launch leaves the start with the desktop alone.
	if $new && [ "$(id -u)" != 0 ]; then
		systemctl --user daemon-reload && systemctl --user enable --quiet rubylight.service || true
	fi
	if [ "$(id -u)" != 0 ] && systemctl --user is-active --quiet rubylight.service; then
		systemctl --user daemon-reload
		systemctl --user restart rubylight.service
		printf '\nRubylight %s is installed and running.\n' "${tag#v}"
	elif [ "$(id -u)" != 0 ] && [ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]; then
		printf '\nRubylight %s is installed. Opening the console in your browser.\n' "${tag#v}"
		$start
		if $new; then
			printf 'On this PC, open https://localhost:47990 and set a password. Choose Devices → Pair a device, then open Desktop on your client.\n'
		fi
	else
		printf '\nRubylight %s is installed. Open it from the applications menu.\n' "${tag#v}"
	fi
}
main
