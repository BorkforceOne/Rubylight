<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/wordmark-dark.png">
    <img src="docs/media/readme/wordmark-light.png" width="308" alt="Rubylight 8.0">
  </picture>
</h1>
<p align="center">
  <strong>Stream your games. Share your PC without sharing your desktop.</strong><br>
  A free Windows host for Nightjar, Moonlight and compatible clients.
</p>
<p align="center">
  <a href="https://github.com/RamazanKara/Rubylight/releases/latest"><img src="docs/media/readme/download.svg" width="228" height="44" alt="Download Rubylight for Windows"></a>
  <a href="#requirements"><img src="docs/media/readme/badges.png" width="320" height="44" alt="Windows x64 · Moonlight host · GPL-3.0"></a>
</p>
<p align="center">
  <a href="#get-started-in-three-steps">Quick start</a> · <a href="#workstations">Workstation Mode</a> · <a href="#mcp-remote-computer-use">MCP Computer Use</a> · <a href="client/README.md">Get Nightjar</a> · <a href="docs/README.md">Guides</a> · <a href="rust/RELEASE_NOTES.md">Release notes</a>
</p>
<p align="center">
  <a href="https://ramazankara.github.io/Rubylight/"><img src="docs/media/readme/showcase.webp" width="940" alt="Rubylight shows Redline streaming to a handheld alongside an active Work session. Nightjar shows the game on a phone."></a><br>
  <sub>DEMO · Rubylight Console and Nightjar for Android · Sample library and simulated readings</sub>
</p>

## Workstations

**Workstation Mode in 8.0** lets one person play at the PC while another opens a code editor and terminal from a laptop. Approved apps run on an isolated background desktop. The game keeps focus, and the remote keyboard and pointer stay pinned to Work.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-workstations-dark.webp">
    <img src="docs/media/readme/console-workstations-light.webp" width="900" alt="Workstations shows guided setup and provisioning (port 55421, approved apps and shared folders), passed PC checks, and per-device Work access.">
  </picture>
</p>

1. **Prepare the PC.** Install the Windows service on **Pro or Enterprise**, sign in locally and follow the guided setup under **Workstations**. The host checks isolation before it accepts a connection.
2. **Choose who can do what.** Pairing grants no Work access. Use **Edit access** to allow viewing or control, then decide separately about clipboard, files and audio.
3. **Open Work.** Use multiple windows on Nightjar Desktop or Android, or grant access through the isolated **`/work/`** browser client. Detach and resume later. Use **Emergency disconnect** at the PC to cut off access immediately.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-access-dark.webp">
    <img src="docs/media/readme/console-access-light.webp" width="49%" alt="Edit access for a laptop, with separate switches for viewing, control and internet access.">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-active-dark.webp">
    <img src="docs/media/readme/console-active-light.webp" width="49%" alt="Active Work session with a laptop in control, a tablet viewing and Emergency disconnect.">
  </picture>
</p>

The ordinary **Desktop** entry shares the current Windows session. Native Work connections use a separate, mutually authenticated TLS 1.3 connection. The host keeps session-isolated security key forwarding off pending physical-key verification.

[Workstation Mode guide](docs/workstation-mode.md) · [Device permissions](docs/everyday-use.md#workstations) · [Games and Work in Nightjar](client/README.md#games-and-work)

## MCP Remote Computer Use

**“Find Redline. I'll take it from here.”** Connect an MCP assistant to Rubylight Host or Nightjar Desktop through the standalone **`rubylight-mcp`** server (`rust/mcp`) — opt-in, isolated, and always subordinate to local input.

<p align="center">
  <a href="client/docs/assets/readme/mcp-takeover.mp4"><picture>
    <source media="(prefers-reduced-motion: reduce) and (prefers-color-scheme: light)" srcset="client/docs/assets/readme/desktop-mcp-active-light.webp">
    <source media="(prefers-reduced-motion: reduce)" srcset="client/docs/assets/readme/desktop-mcp-active-dark.webp">
    <source media="(prefers-color-scheme: light)" srcset="client/docs/assets/readme/mcp-takeover-light.webp">
    <img src="client/docs/assets/readme/mcp-takeover.webp" width="900" alt="Demo of an MCP agent searching the Games library for Redline under a teal AI AGENT ACTIVE border, opening the 5-row action feed, and immediately yielding to an amber AI AGENT PAUSED border when the human moves the pointer.">
  </picture></a><br>
  <sub><b>DEMO</b> · <a href="client/docs/assets/readme/mcp-takeover.mp4">Watch the takeover demo in MP4</a> · Simulated agent lease over the sample library</sub>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-mcp-settings-dark.webp">
    <img src="docs/media/readme/console-mcp-settings-light.webp" width="49%" alt="Rubylight Console MCP computer use settings showing approval required, Ctrl+Alt+Esc panic hotkey, 5000 ms cooldown, 10 actions/s cap, and isolated Spectator virtual display.">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-mcp-active-dark.webp">
    <img src="docs/media/readme/console-mcp-active-light.webp" width="49%" alt="Rubylight Console Workstations active session panel showing AI Agent Active, Pause agent, Take over, and the expanded 5-row action feed.">
  </picture>
</p>
<p align="center">
  <sub><b>DEMO</b> · Console controls and live 5-row action feed (sample session data)</sub>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="client/docs/assets/readme/desktop-mcp-active-dark.webp">
    <img src="client/docs/assets/readme/desktop-mcp-active-light.webp" width="49%" alt="Nightjar Desktop HUD showing the teal AI AGENT ACTIVE perimeter border, Pause, Take over, and 5 recent actions.">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="client/docs/assets/readme/desktop-mcp-paused-dark.webp">
    <img src="client/docs/assets/readme/desktop-mcp-paused-light.webp" width="49%" alt="Nightjar Desktop HUD immediately after human pointer movement showing the amber AI AGENT PAUSED border and live 5.0s override countdown.">
  </picture>
</p>
<p align="center">
  <sub><b>DEMO</b> · Nightjar Desktop zero-blur HUD (active teal vs. immediate amber human override)</sub>
</p>

- **Off by default, explicit approval.** Agent control starts disabled in `Settings → Advanced → MCP computer use`. By default, every session requires explicit local **Approve session** / **Deny** confirmation before input is accepted (configurable in Settings).
- **Human always wins.** Moving the mouse or pressing a key immediately pauses the agent (default `5000 ms` cooldown), releases every held key and button, and flips the zero-blur perimeter border from teal to amber. Press **`Ctrl+Alt+Esc`** to trigger the panic kill switch (cleared only from the local UI).
- **Rate-limited, isolated, and redacted.** Actions default to `10/s`, prefer an isolated Spectator virtual display, and keep clipboard payloads redacted (`<redacted N bytes>`) in a bounded audit feed.
- **Two modes, zero `rmcp` bloat.** `rubylight-mcp` ships as a standalone package so neither the host nor Nightjar links `rmcp`. Default stdio serves 9 `computer-use` tools; pass **`--dev`** during isolated testing to add 8 diagnostic tools (`dev_process`, `dev_telemetry`, `dev_logs`, `dev_config`, `dev_fault_inject`, `dev_watchdogs`, `dev_wait_for_state`, `dev_assert_frame`).

Add it to an MCP client (T3 Code, Claude, Codex, Antigravity) using the repo's [`.mcp.json`](.mcp.json) or this config:

```json
{
  "mcpServers": {
    "rubylight": {
      "command": "python3",
      "args": ["tools/mcp.py", "run", "--target", "auto"]
    }
  }
}
```

[MCP Computer Use guide](docs/mcp-computer-use.md) · [`.mcp.json`](.mcp.json) · [Agent E2E skill](.agents/skills/mcp-e2e/SKILL.md)

## Get started in three steps

1. **[Download for Windows](https://github.com/RamazanKara/Rubylight/releases/latest) and run the installer.** It sets up the service and virtual display and gamepad drivers. Already using Sunshine, Apollo or Vibepollo? [Choose whether to replace it or install alongside it](docs/getting-started.md#coming-from-another-host).
2. **Pair on the same network.** On the PC, open [https://localhost:47990](https://localhost:47990) and create the console account. Select the PC in your client. In Rubylight, open **Devices** and enter the client's PIN or scan the QR code with Nightjar on Android.
3. **Start Desktop from the client.** Try 1080p at 60 fps with HDR off. Check the picture, sound and controls, then launch a game. **Home** shows how the stream is running.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-devices-dark.webp">
    <img src="docs/media/readme/console-devices-light.webp" width="49%" alt="Devices with a demonstration QR pattern and an empty PIN field for a phone.">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-home-dark.webp">
    <img src="docs/media/readme/console-home-light.webp" width="49%" alt="Home reports Ready to play and shows the games available on the PC.">
  </picture>
</p>

[Step-by-step setup](docs/getting-started.md) · [Pairing problems](docs/troubleshooting.md#moonlight-cannot-find-or-pair-with-the-pc) · [Black screen](docs/troubleshooting.md#black-picture-no-display-or-wgc-fails) · [Code signing policy](docs/code-signing-policy.md)

<details>
<summary>Installer and portable package names</summary>

Use the version number on the [latest download page](https://github.com/RamazanKara/Rubylight/releases/latest). The file names below show the version in this source tree. Its [release](https://github.com/RamazanKara/Rubylight/releases/tag/v8.0.0) page becomes available on publication.

- `rubylight-setup-8.0.0.exe` installs the Windows service and drivers.
- `rubylight-8.0.0-windows-x64.zip` runs without installation. Extract the complete archive and open **Start Rubylight.exe**. Use an active monitor for the first stream.

</details>

## What you get

The **Rubylight Console** puts Home, Games, Workstations, Devices and Settings in one sidebar. Press **Ctrl+K** to jump to a game, setting or action. The fluid studio layout adapts to your screen and respects reduced motion.

<p align="center">
  <a href="docs/media/readme/console-tour.mp4"><picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/media/readme/console-stream-dark.webp">
    <img src="docs/media/readme/console-tour.webp" width="900" alt="Tour of Home, game overrides, Blanket defaults, device pairing, Work grants and a live stream with sample readings.">
  </picture></a><br>
  <sub><b>DEMO</b> · <a href="docs/media/readme/console-tour.mp4">Watch the Console tour in MP4</a> · Sample library and simulated readings</sub>
</p>

### Every launcher, one library

Import games from Steam, Epic Games, Battle.net, EA, Ubisoft Connect, GOG, Xbox, Microsoft Store, Playnite or your own folders. Use **Add manually** for an app or command. Each row shows whether a title inherits your defaults. [Games and apps](docs/everyday-use.md#games-and-apps)

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-games-dark.webp">
    <img src="docs/media/readme/console-games-light.webp" width="49%" alt="Games lists titles by store and marks Ashen Crown with two custom overrides.">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-game-dark.webp">
    <img src="docs/media/readme/console-game-light.webp" width="49%" alt="Stream overrides for Ashen Crown, including a custom maximum bitrate.">
  </picture>
</p>

### Set up for each game and each device

**Blanket defaults in 8.0** give every stream a starting point. Set the display, resolution, quality and sound once, or pick the **`Workstation` stream preset** for balanced text clarity and pacing. Want a lower bitrate on the handheld but full quality on the TV? Change just that device. A game or ROM can have its own overrides. Choose **Reset to inherited** to follow the parent setting again.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-settings-dark.webp">
    <img src="docs/media/readme/console-settings-light.webp" width="900" alt="Blanket host defaults for the PC name, virtual display, stream resolution, monitors, quality and audio.">
  </picture>
</p>

Rubylight can apply a game configuration, frame limit or graphics driver profile at launch and restore the old settings on exit. [How overrides work](docs/configuration.md#settings-for-one-app-or-device)

### A console that explains itself

**Home** shows who's connected and which game is running. Expand **Stream details** to compare network round trip, bitrate and host frame time. The isolated **`/work/`** browser client includes its own **Diagnostics** drawer, and Android's **Keep Wi-Fi awake** option (default-on on Wi-Fi) coordinates bidirectionally with the host's Stream Doctor to reduce wireless power-save frame batching. If the picture stutters, choose **Copy diagnostics** while it happens. **Sessions** keeps a history and **Help** can prepare a support bundle.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-details-dark.webp">
    <img src="docs/media/readme/console-details-light.webp" width="900" alt="Stream details with demo network, bitrate and host frame time graphs for Redline.">
  </picture>
</p>

*DEMO · Simulated readings illustrate the controls. See the [performance guide](docs/performance.md) for measurements and test conditions.*

### Engineered for latency and smoothness

| Stage | What happens |
| --- | --- |
| Capture | **Direct Driver Push** takes frames straight from Rubylight’s virtual display. Physical displays use Windows Graphics Capture or Desktop Duplication. |
| Timing | **Display Phase Lock** times capture to a compatible client’s fixed refresh. [Real VRR](client/docs/real-vrr.md) follows the game’s timing on supported variable-refresh displays. |
| Encoding | Stream with AMD Radeon AMF or NVIDIA NVENC. Intel Quick Sync detects which codecs the GPU offers. [Hardware matrix](docs/hardware-matrix.md) |
| Presentation | [Frame Warp](docs/frame-warp.md) lets Nightjar respond to a camera turn between frames. [Trace an individual frame](docs/timing-record.md) |

### The picture and sound your setup can play

Choose H.264, HEVC or AV1 to match both devices. **PyroWave 4:4:4** keeps full colour detail for text and fine edges on a fast local network. On Apple Silicon, Nightjar uses CPU decoding by default and offers [Metal GPU decoding](client/docs/pyrowave-decode.md). Compatible setups support HDR10, HDR10+, HLG, Dolby Vision, surround up to 7.1.4 or receiver passthrough. [Stream formats](docs/getting-started.md#choose-your-stream-format)

### A display for every device

Stream a monitor, game window or virtual display matching the client’s size, refresh rate and HDR mode. Choose what other monitors do while streaming. Switch with **Ctrl+Alt+Shift+F1** through **F12** on a supported client. [Display setup](docs/getting-started.md#virtual-displays-and-updates)

## Nightjar, the client built alongside it

[Nightjar](client/README.md) brings your games to phones, TVs, handhelds, tablets and computers. Use **Controller Studio** to tune your gamepad. Open **Control Center** to adjust bitrate, save a clip or move a running game to another device with **Continue here**. On iPhone Duo, the iOS 27.1 build supports the full inner screen and half-open layouts.

<p align="center">
  <a href="client/README.md"><img src="client/docs/assets/readme/showcase.webp" width="900" alt="Demo of Nightjar Desktop, Android phone and in-stream Control Center."></a>
</p>

[Download Nightjar](https://github.com/RamazanKara/nightjar/releases/latest) · [Google Play](https://play.google.com/store/apps/details?id=com.butterpollo.client) · [Client guide](client/README.md) · [Video tour](client/docs/assets/readme/nightjar-tour.mp4) · [Website](https://ramazankara.github.io/nightjar/)

### Every controller

The signed virtual gamepad driver supports Xbox, DualSense, Switch Pro and wired Steam Controller (2026) profiles. Enable optional [USB forwarding](docs/usb-forwarding.md) for supported devices and [DualSense audio and haptics](docs/dualsense-haptics.md). Press **L3 + R3** together to open the host's [couch menu](docs/configuration.md#couch-menu), including on Moonlight.

### Pause, replay and record

**Disconnect** leaves the game running by default. **Quit game** closes it for everyone. [Quick Suspend](docs/configuration.md#quick-suspend) pauses a supported game and refuses to run while anti-cheat is active. Enable [Instant Replay](docs/configuration.md#stream-dvr-and-clips) to save the last 30–120 seconds as an MP4, or start a recording from **Clips**.

<p align="center">
  <img src="client/docs/assets/readme/desktop-controls.webp" width="49%" alt="Controller Studio with a stick response curve.">
  <img src="client/docs/assets/readme/desktop-center.webp" width="49%" alt="Nightjar Desktop Control Center over a demo stream.">
</p>

### Play together

Invite [another device](docs/multiclient.md#invite-a-friend-over-the-internet) or send a time-limited [browser guest link](docs/browser-guests.md) to share a game. To play separate instances of a supported game, [set up co-op](docs/nucleus-coop.md) for up to four players. Each player gets a separate picture, sound and virtual controller.

### Play anywhere &amp; run the PC from the couch

Test a local stream first. Then set up a private VPN or [direct internet play](docs/internet-play.md). To [wake a sleeping PC from away](docs/play-anywhere.md#wake-the-pc-from-away), enrol another computer that stays on at home as a Nightjar wake relay.

## Works with the client you already have

Keep your existing Moonlight client. Rubylight uses the standard protocol and enables [native extras](docs/native-api.md) only when a client requests a supported feature.

| Client | Platforms | What it adds |
| --- | --- | --- |
| [Moonlight](https://moonlight-stream.org) | Windows, macOS, Linux, Android, iOS, Apple TV, and community ports such as Xbox | H.264, HEVC and AV1 in SDR or HDR where the device supports them |
| [Artemis](https://github.com/ClassicOldSong/moonlight-android) | Android | Virtual displays matched to the device |
| [Nightjar](https://github.com/RamazanKara/nightjar) ([website](https://ramazankara.github.io/nightjar/)) | Android 7.1+, Android TV, Fire TV, Windows, Linux, macOS, iOS, iPadOS, Apple TV and webOS | Features vary by platform and include Workstation Mode, Blanket defaults, Frame Warp 2, Real VRR, locally drawn cursor, Host Hub Sync, Couch Party Audio, PyroWave and packed 4:4:4, QR pairing, full game library, Quick Suspend and Instant replay, Radeon &amp; NVIDIA driver toggles, device-chosen error correction and pacing |
| [Nonary's Moonlight](https://github.com/Nonary/moonlight-qt) | Desktop (a Moonlight-Qt fork) | PyroWave |
| Browsers and Samsung Tizen TVs | WebRTC | H.264, HEVC and AV1 with HDR, surround sound, gamepads, locally drawn cursor and adaptive bitrate, paired with a PIN ([WebRTC](docs/webrtc.md)) |

## Requirements

| | Requirement |
| --- | --- |
| **Operating system** | Windows 10 or Windows 11, x64. Virtual displays need Windows 11 23H2 or later. Workstation Mode needs Windows Pro or Enterprise. |
| **Graphics** | AMD Radeon with AMF and AMD Software, or NVIDIA with NVENC and its graphics driver ([NVENC](docs/nvenc.md)). AV1 on Radeon needs an RX 7000 or RX 9000 series GPU or a Radeon 780M or 890M. |
| **Intel** | [Quick Sync](docs/quick-sync.md) probes supported codecs on an Intel GPU with its Intel graphics driver (automatic selection keeps AMD or NVIDIA preferred on multi-GPU PCs). See the [hardware matrix](docs/hardware-matrix.md) for codec availability and verification status. |
| **Network** | Use a local network, a private VPN or [direct internet play](docs/internet-play.md). Ethernet is recommended for the host. PyroWave works best on Gigabit Ethernet or Wi-Fi 6E/7. |
| **Client** | Any [Moonlight-compatible client](#works-with-the-client-you-already-have). |

The [hardware matrix](docs/hardware-matrix.md) records what has been tested on each GPU generation, Windows version and client, with the evidence for each entry.

## Documentation

| Topic | Document |
| --- | --- |
| Installing, pairing and the first stream | [Getting started](docs/getting-started.md) |
| Streaming isolated Windows apps | [Workstation Mode](docs/workstation-mode.md) |
| Remote AI control, guardrails and standalone `rubylight-mcp` server | [MCP Computer Use](docs/mcp-computer-use.md) |
| Displays, HDR, codecs, audio, controllers, per-game settings and every configuration key | [Configuration](docs/configuration.md) |
| Pairing, picture, colour, smoothness and update problems | [Troubleshooting](docs/troubleshooting.md) |
| The complete feature set | [Features](docs/features.md) |
| Playing away from home | [Play over the internet](docs/internet-play.md) |
| Co-op, guests and browsers | [Co-op](docs/nucleus-coop.md) · [Guests in the browser](docs/browser-guests.md) · [Browser streaming](docs/webrtc.md) |
| Camera turns on the client's next refresh | [Frame Warp](docs/frame-warp.md) |
| Variable refresh rate | [Real VRR](client/docs/real-vrr.md) |
| Latency, smoothness, how timings work and how to measure your own setup | [Performance](docs/performance.md) · [Timing record](docs/timing-record.md) |
| Tested GPUs, Windows versions and clients | [Hardware matrix](docs/hardware-matrix.md) |
| How the host is built internally | [Architecture](docs/architecture.md) |
| What the host sends over the network | [Privacy](docs/privacy.md) |
| Integrations | [HTTP API](docs/api.md) · [Native API](docs/native-api.md) · [Webhooks](docs/webhooks.md) |

[Documentation index](docs/README.md) · [Rubylight website](https://ramazankara.github.io/Rubylight/)

## What players are saying

<details>
<summary>Read feedback from players</summary>

- *“The host latency on my RX 6900 XT is outstanding”* — **almosnagy**
- *“My Xbox Series X streaming at 4K120 HEVC HDR has been extremely stable.”* — **j-scrizz**
- *“Fantastic job! Host processing latency has never been this low 🎉.”* — **u/Short_Dimension7967**
- *“It's the lowest latency I got after testing a ton of hosts.”* — **u/LukasSTM**
- *“My encoding times are actually slashed in half which is incredible.”* — **u/astero-dax**
- *“Really liking this setup, thanks for giving AMD some love!”* — **duwial**
- *“Gameplay felt very smooth.”* — **j-scrizz**
- *“stream is running flawlessly.”* — **SirvanD**
- *“So far, I'm really enjoying my 9070 XT.”* — **RunAway189**
- *“You have been doing an awesome job putting time where it matters.”* — **mdahal**
- *“Runs amazing on my 6900XT. There is a noticable improvement in latency the host latency is now much better too.”* — **u/ChartFlashy6299**
- *“The difference was especially noticeable when streaming from work over Tailscale.”* — **u/Amaanx6191**
- *“I absolutely love what you have done here.”* — **u/AlphaLo**
- *“reWASD/joy.cpl are detecting the controller as an XBOX 360”* — **kagc**

</details>

## Building from source

The host builds with Rust 1.98.1 (GNU target) and MSYS2. The virtual display and virtual gamepad drivers also use Visual Studio with the Windows Driver Kit. Run these commands in a Visual Studio x64 developer PowerShell.

```powershell
git clone https://github.com/RamazanKara/Rubylight.git
cd Rubylight
git submodule update --init --recursive
.\rust\build.ps1 -FetchDependencies -Package
```

The [build guide](docs/building.md) lists the prerequisites, options and outputs. The [developer guide](rust/README.md) describes the crates and how to run the host from source. Nightjar is developed in this repository under [`client/`](client) and released from [RamazanKara/nightjar](https://github.com/RamazanKara/nightjar) with its own version numbers. [Building Nightjar](client/docs/building.md) covers its toolchains.

## Support

Report problems in [GitHub issues](https://github.com/RamazanKara/Rubylight/issues/new/choose) and attach the support bundle from the console's **Help** page. [Sponsorship](https://github.com/sponsors/RamazanKara) goes towards a code signing certificate for the installer and the virtual display driver ([#55](https://github.com/RamazanKara/Rubylight/issues/55)).

## Project status

- Rubylight is developed on `main` for AMD Radeon GPUs with AMF, NVIDIA GPUs with NVENC and Intel GPUs with Quick Sync codec detection. Nightjar is the matching client. Patch releases fix bugs and minor releases add features. The [release notes](rust/RELEASE_NOTES.md) list every change.
- Rubylight was called **Butterpollo** until October 2026. The executable (`butterpollo.exe`), the profile folder (`%ProgramData%\Butterpollo`) and the `BUTTERPOLLO_*` environment variables keep that name, so existing installations and scripts continue to work.

## Credits and license

Rubylight is licensed under **GPL-3.0**. Everyone who helped, with their GitHub names, is in [CONTRIBUTORS.md](CONTRIBUTORS.md).

**Pull request contributors** — thank you to everyone who contributed pull requests to Rubylight and Nightjar:
- **Wan Arif** ([@zerofltexx](https://github.com/zerofltexx)) for Apple TV (tvOS) support ([#284](https://github.com/RamazanKara/Rubylight/pull/284)), **Cliwen21** ([@cliwen21](https://github.com/cliwen21)) for iPhone Duo screens and fold-aware layouts ([#295](https://github.com/RamazanKara/Rubylight/pull/295)), **Karan Misra** ([@kidoman](https://github.com/kidoman)) for Apple CI runner retries and release verification ([#300](https://github.com/RamazanKara/Rubylight/pull/300)), and **harleybong** ([@harleybong](https://github.com/harleybong)) for webOS packaging, quit handling, build optimization, defaults, polling, and cover-blur memory improvements ([nightjar#388](https://github.com/RamazanKara/nightjar/pull/388)–[#393](https://github.com/RamazanKara/nightjar/pull/393)).
- Also thank you to [@justin-delano](https://github.com/justin-delano), [@umbertomarotta](https://github.com/umbertomarotta), [@griff12](https://github.com/griff12), [@kobimx](https://github.com/kobimx), [@fpanizza1](https://github.com/fpanizza1), [@MarcAlmirallBertran](https://github.com/MarcAlmirallBertran), [@chakib-belgaid](https://github.com/chakib-belgaid), [@madesho](https://github.com/madesho), and [@Sapd](https://github.com/Sapd) for their merged pull requests.

- It began as a fork of [Vibepollo](https://github.com/Nonary/Vibepollo), whose native AMF encoder came from the same author ([#342](https://github.com/Nonary/Vibepollo/pull/342)). Improvements made here are GPL-3.0 and available for Vibepollo to adopt.
- Thanks to **Nonary** for Vibepollo, **ClassicOldSong** for Apollo, and **LizardByte and the Sunshine contributors**.
- The AMD encoder's low-latency defaults, the statistical video FEC and the encoder/FEC budget split draw on **qiin2333's** and the contributors' work in AlkaidLab's Foundation Sunshine. The HDR10+ and HDR Vivid metadata writers, their GPU luminance statistics and the HLG encoding curve are ported in part from **the Foundation Sunshine authors'** code (GPL-3.0), as are the BT.2446 Method B conversion of HDR desktops for SDR streams, AMD Direct Capture's settings for capturing AMD Fluid Motion Frames, and per-app stream-menu commands and the settings backup and restore follow theirs. The per-app RTX HDR and RTX Video enhancement, and the HDR proxy RTX Video enhancement uses, follow their image enhancement design; the NVIDIA component and its adapter's NGX set-up follow their native sideload components and TrueHDR adapter. Forcing NVIDIA's Vertical sync on for virtual display streams follows theirs too.
- NVENC high refresh mode follows the automatic pass selection in **the Foundation Sunshine authors’** [frame budget code](https://github.com/AlkaidLab/foundation-sunshine/blob/9a4542b42084c325a37f0565f40cf4bdc80f88e0/src/nvenc/frame_budget.cpp) (GPL-3.0).
- The NVIDIA encoder's native YUV 4:4:4 input, its conversion layout and capability check are ported from **LizardByte and the Sunshine contributors'** Sunshine (GPL-3.0), compared against Foundation Sunshine's copy of the same path; the DSCP switch follows Sunshine's.
- KosmicKrisp, the driver bundled in optional Vulkan builds of Nightjar for macOS, is by **LunarG and the Mesa contributors** (MIT); the Vulkan loader and SPIRV-Tools are by **The Khronos Group** (Apache-2.0).
- PyroWave and Granite are by **Themaister** (MIT); the PyroWave Moonlight protocol and clients are **joemossjr16's** work.
- Composite DualSense haptics draw on **Nonary's** Vibepollo protocol and its DualSense rumble-stop fix, **Chase Payne's** libvirtualgamepad USB reports and **HIDMaestro contributors'** composite descriptors.
- PlayStation controller speakers for Nonary's Moonlight and Nightjar's speaker over Bluetooth follow **Nonary's** speaker PCM format and **Chase Payne's** Bluetooth audio reports in Nonary's moonlight-qt, built on **mrFunkill's** DualSense research.
- The virtual Steam Controller is **jlobue10's** profile in Nonary's libvirtualgamepad, and the host maps clients onto it as **Nonary's** Vibepollo does; Nightjar's Steam Controller (2026) Bluetooth LE support follows **jlobue10's** Moonlight Android and Qt drivers (GPL-3.0), Linux `hid-steam`, SDL's Triton driver (zlib), and `SteamController-Android` (MIT).
- The DualShock 4 on ViGEmBus follows **Nonary's** Vibepollo, built on **LizardByte and the Sunshine contributors'** DualShock 4 emulation.
- The virtual Switch 2 Pro Controller follows **Alia5's** libVIIPER, **Luiz Filipe Bandeira's and the contributors'** Solstice and **SDL's** Switch 2 driver by **Sam Lantinga and the SDL contributors** (zlib).
- The DSU motion server speaks the protocol of **Jays2Kings', Ryochan7's and schmaldeo's** DS4Windows, with the settings and port of **the Foundation Sunshine authors'** server.
- Clipboard sync uses the control message frame of **qiin2333's** Moonlight V+ (GPL-3.0), and Nightjar's controller button hints follow **qiin2333's** and the contributors' Moonlight V+ PC (GPL-3.0).
- Nightjar's Apple TV controller selection follows the extended-gamepad rule in [Moonlight iOS/tvOS](https://github.com/moonlight-stream/moonlight-ios) by **Cameron Gutman** and contributors (GPL-3.0).
- Nightjar's MediaTek decoder keys follow **ClassicOldSong's** [Artemis](https://github.com/ClassicOldSong/moonlight-android) and **derflacco's** [fork of it](https://github.com/derflacco/moonlight-android), [source branch and revisions](rust/THIRD_PARTY.md#nightjars-mediatek-decoder-keys-from-artemis-and-the-derflacco-fork) (GPL-3.0). The Android decoder CPU warm-up profiles also draw on **derflacco's** work.
- Nightjar desktop predicts the display mode of Windows' Fullscreen by the rule of **SDL's** `SDL_GetClosestFullscreenDisplayMode`, by **Sam Lantinga and the SDL contributors** (zlib).
- Nightjar's SGSR 1 upscaler is **Qualcomm's** [Snapdragon Game Super Resolution 1](https://github.com/SnapdragonGameStudios/snapdragon-gsr) (BSD-3-Clause).
- Nightjar's per-controller gyroscope mapping and motion readings are ported from **jvanderv42's** [Nightjar fork](https://github.com/jvanderv42/nightjar) (GPL-3.0).
- Nightjar's automatic mouse mode switches between captured and desktop pointer input with **jtsorlinis's** state machine from [Nonary's moonlight-qt](https://github.com/Nonary/moonlight-qt/pull/30) (GPL-3.0).
- The virtual mouse and its Automatic / Virtual mouse / Injection choice follow **the Foundation Sunshine authors'** virtual mouse, and device touchpads use their touchpad packets; the virtual precision touchpad's reports follow **Bingxing Wang's (imbushuo)** [mac-precision-touchpad](https://github.com/imbushuo/mac-precision-touchpad) (MIT).
- Rubylight's virtual display driver, zero-copy in-driver virtual display encoding pool, AU ring consumer, GF(2^16) video FEC, lossless Hi-Res PCM and loss-gated audio redundancy, certificate-bound SPAKE2 pairing, ChaCha20-Poly1305/AEAD media crypto, deterministic ABR simulator, acknowledged long-term reference repairs and Nightjar's post-loss reanchor gate adapt parts of **Enrico Bühler's (unom)** [punktfunk](https://git.unom.io/unom/punktfunk) (MIT OR Apache-2.0, used under MIT).
- Rubylight's virtual gamepad driver is adapted from **Chase Payne's** [Nonary/libvirtualgamepad](https://github.com/Nonary/libvirtualgamepad) (MIT), including **jlobue10's** Steam Controller (2026) profile.
- The bundled usbip-win2 installer is **Vadym Hrynchyshyn's** (BSD-2-Clause); the control connection's ENet transport is **Lee Salzman's** (MIT), via rusty_enet.
- The couch menu's bitmaps are **Frederic Cambus's** Spleen font (BSD-2-Clause); headphone surround uses the **University of York's** SADIE II HRTF data (Apache-2.0).
- The virtual display driver's vendored WDK bindings are **Microsoft's** windows-drivers-rs (MIT OR Apache-2.0); its INF draws on **MolotovCherry's** virtual-display-rs and **SudoVDA's** control-device DACL.
- Nightjar's audio-to-haptics scene modes draw inspiration from **AlkaidLab's** moonlight-audio-haptics (Apache-2.0); its Razer Kishi waveform facts are **PeaSyo's** documented wire format (AGPL-3.0, facts only).
- Quick Sync uses **Intel's** [Video Processing Library](https://github.com/intel/libvpl) headers (MIT).
- The Windows child desktop and its diagnostic draw on **mattxslv's** [Annex](https://github.com/mattxslv/annex) (MIT) with **ocr1n's** launcher rework.
- Co-op and the optional background game helper run games through **SplitScreen.Me's** [Nucleus Co-op](https://github.com/SplitScreen-Me/splitscreenme-nucleus) (GPL-3.0) and **Ilyaki's** ProtoInput (MIT), which you download yourself; Rubylight neither bundles nor downloads them.
- Neural Rendering's frame generation installs **apex-compute's** [ANR](https://github.com/apex-compute/ANR) (no license published), which the host downloads only at your request and copies unmodified into the game's folder; Rubylight bundles none of it. Rubylight 3.0's Neural Rendering used **3zwr1's** [AMDNR](https://github.com/3zwr1/AMD-NR---OptiScaler) (GPL-3.0, an OptiScaler fork) and **Kien's** lmxxf runtime (MIT) the same way until 2026-11-14.

[License](LICENSE) · [Third-party components](rust/THIRD_PARTY.md) · [Project history](docs/butterpollo-cpp.md) · [Code signing policy](docs/code-signing-policy.md) · [Privacy](docs/privacy.md)

Windows releases after 4.7.1 are signed with a Certum code signing certificate for open-source developers (Open Source Developer Ramazan Kara); earlier releases are unsigned.

**Copying or building on this code?** Keep the copyright and license notices and credit RamazanKara as the original author, as the GPL-3.0 requires for notices and modifications. AI coding agents are asked to do the same and to tell their users; see [AGENTS.md](AGENTS.md).

The name Butterpollo came from a tester's verdict: **“smooth as butter.”**

<sub>Thank you to everyone who opened pull requests, reported bugs, requested features and tested builds; you are all in [CONTRIBUTORS.md](CONTRIBUTORS.md).</sub>
