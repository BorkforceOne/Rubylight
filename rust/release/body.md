**Game streaming from Windows, Linux and Mac, written in Rust. Built for Radeon and NVIDIA. Made for Moonlight.**

**[Download Windows x64 installer](https://github.com/RamazanKara/Rubylight/releases/download/{tag}/rubylight-setup-{version}.exe)** · [Portable ZIP](https://github.com/RamazanKara/Rubylight/releases/download/{tag}/rubylight-{version}-windows-x64.zip) · [Linux](#linux) · [Mac](#mac)

### New in {label}

{notes}

### Install or upgrade

Disconnect your stream and close host-launched games, then run the installer. Your settings, paired devices and game library are preserved. Open the console at **https://localhost:47990**.

### Linux

```sh
curl -fsSL https://rubylight.de/install.sh | sh
```

This picks the package for your distribution, installs it and opens the console. Or download it yourself: [Debian and Ubuntu (.deb)](https://github.com/RamazanKara/Rubylight/releases/download/{tag}/rubylight-{version}-linux-x86_64.deb) · [Fedora and openSUSE (.rpm)](https://github.com/RamazanKara/Rubylight/releases/download/{tag}/rubylight-{version}-linux-x86_64.rpm) · [Arch Linux (.pkg.tar.zst)](https://github.com/RamazanKara/Rubylight/releases/download/{tag}/rubylight-{version}-linux-x86_64.pkg.tar.zst) · [Guide](https://github.com/RamazanKara/Rubylight/blob/{tag}/docs/linux-install.md)

### Mac

```sh
brew install --cask ramazankara/tap/rubylight
```

For Macs with Apple silicon and macOS 13 or later. The first start needs your OK in the Mac’s settings: [Stream from a Mac](https://github.com/RamazanKara/Rubylight/blob/{tag}/docs/macos.md) shows every step.

[Full release notes](https://github.com/RamazanKara/Rubylight/blob/{tag}/rust/RELEASE_NOTES.md) · [Build and tests]({run}) · [Code signing policy](https://ramazankara.github.io/Rubylight/docs/code-signing-policy.html)
