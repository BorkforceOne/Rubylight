<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/wordmark-dark.png">
    <img src="docs/media/readme/wordmark-light.png" width="320" alt="Rubylight 8.3">
  </picture>
</h1>
<p align="center">
  <strong>Game streaming from your PC or Mac, engineered for low latency and smooth motion.</strong><br>
  Play on your TV, phone, handheld or in a browser. Free and open source, for Windows, <a href="docs/macos.md">Mac</a> and <a href="docs/linux.md">Linux</a>.<br>
  Works with Moonlight. <strong>Coming from Sunshine, Apollo or Vibepollo?</strong> <a href="docs/getting-started.md#coming-from-another-host">Your devices stay paired.</a>
</p>
<p align="center">
  <a href="https://github.com/RamazanKara/Rubylight/releases/latest"><img src="docs/media/readme/button-windows.svg" width="267" height="48" alt="Download for Windows"></a>
  <a href="docs/macos.md#install-and-start"><img src="docs/media/readme/button-mac.svg" width="187" height="48" alt="Install on Mac"></a>
  <a href="docs/linux-install.md"><img src="docs/media/readme/button-linux.svg" width="197" height="48" alt="Install on Linux"></a><br>
  <a href="client/README.md#download"><img src="docs/media/readme/button-nightjar.svg" width="245" height="48" alt="Get the Nightjar app"></a>
</p>
<p align="center">
  <a href="#engineered-for-low-latency">Why it is fast</a> ·
  <a href="#get-started-in-three-steps">Get started</a> ·
  <a href="#play-on-any-screen">Devices</a> ·
  <a href="#away-from-home">Away from home</a> ·
  <a href="#friends-join-with-a-link">Friends</a> ·
  <a href="#from-the-couch">Couch</a> ·
  <a href="#the-console">Console</a><br>
  <a href="#mac">Mac</a> ·
  <a href="#linux-and-steam-deck">Linux and Steam Deck</a> ·
  <a href="#work">Work</a> ·
  <a href="#ai-assistants">AI assistants</a> ·
  <a href="docs/README.md">Guides</a> ·
  <a href="https://rubylight.de/">Website</a>
</p>
<p align="center">
  <a href="https://rubylight.de/"><img src="docs/media/readme/showcase.webp" width="900" alt="The game Redline on a monitor and on a phone. In front, Rubylight’s Home says it is playing on the phone in 2400 × 1080 at 120 fps with HDR, and that the stream is healthy."></a><br>
  <sub><b>DEMO</b> · Every picture on this page shows a sample library with original art, and simulated readings</sub>
</p>

- **Low latency, smooth motion.** Each picture goes straight to your graphics card's own encoder. In Nightjar, **Display phase lock** and **Real VRR** keep game and screen in step, and **Frame Warp** shows a turn of the camera on your next refresh. [How it works](#engineered-for-low-latency)
- **A display made for each device.** On Windows 11, your phone, TV or ultrawide gets a virtual display in its own shape and refresh rate, with HDR. A Mac makes one in standard color. Your monitors come back afterwards.
- **Play away from home.** Directly, or over Tailscale and ZeroTier, which are built in. There is no VPN app to install. [How it finds your PC](#away-from-home)
- **Friends join with a link.** They watch or play along in their browser, without an app or an account. [Invite a friend](#friends-join-with-a-link)
- **Keep the moment.** Instant replay has the last 30 to 120 seconds ready to save. [From the couch](#from-the-couch)
- **A console in your browser.** Games, displays, devices and live stream details, on the PC or on your phone, in 15 languages. [Take the tour](#the-console)
- **Your Mac streams, too.** Steam, Epic, GOG and Heroic games, or the whole desktop, from any Mac with Apple silicon. [How it works on a Mac](#mac)
- **Linux and Steam Deck too.** One command installs the host on Linux. On a Steam Deck, an optional panel puts it into Quick Access. [How it runs there](#linux-and-steam-deck)
- **A second desktop for work.** Your editor, terminal and folders from a laptop, a tablet or a browser, while the game at the desk keeps its focus. [Work](#work)
- **AI assistants, on your terms.** Claude, Codex or Cursor can use the PC once you approve, and moving your own mouse ends it. [What limits them](#ai-assistants)

> *“It's the lowest latency I got after testing a ton of hosts.”* — **u/LukasSTM** ([more from players](#what-players-are-saying))

## Engineered for low latency

A stream feels like sitting at the PC when each picture arrives soon, and when they all arrive evenly. Rubylight works on both, for every frame.

<p align="center">
  <picture>
    <source media="(min-width: 601px) and (prefers-color-scheme: dark)" srcset="docs/media/readme/pipeline-dark.svg">
    <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/media/readme/pipeline-phone-dark.svg">
    <source media="(max-width: 600px)" srcset="docs/media/readme/pipeline-phone-light.svg">
    <img src="docs/media/readme/pipeline-light.svg" width="900" alt="The way of a frame. On the graphics card, the game draws it, capture picks it up, it is converted beside the game and encoded in the card’s video chip. Then it is sent over your network, paced and with repair data, and your device shows it just before the refresh.">
  </picture>
</p>

- **The graphics card does the work.** With AMD, NVIDIA and Intel on Windows, each picture is captured, converted and encoded there. With AMD and NVIDIA, the first parts of a 4K frame can leave while the encoder finishes the rest. On Linux, DMA-BUF keeps the picture on the card wherever the desktop hands it over that way.
- **The bitrate follows your connection.** It steps down when Wi-Fi can't carry it and climbs back when it can. AMF, NVENC, Quick Sync and VA-API all change it while the stream runs.
- **Lost packets are rebuilt.** With Leopard-RS error correction, Nightjar repairs a frame on arrival instead of asking for it again.
- **PyroWave for fast home networks.** Up to 8 Gbps, with full 4:4:4 color in 10-bit HDR. Every picture stands alone, so a loss never smears into the next one.
- **Color that holds up.** HDR10, HDR10+, HLG and Dolby Vision, in 10 bits and up to 8K, or 4K at 120 fps, as far as your hardware goes.

Then the timing. Nightjar has three ways to make the picture move the way the game does:

<p align="center">
  <a href="docs/configuration.md#picture"><picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/phase-lock-dark.svg">
    <img src="docs/media/readme/phase-lock-light.svg" width="270" alt="Display phase lock: each picture arrives just before the screen refreshes."></picture></a>
  <a href="client/docs/real-vrr.md"><picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/real-vrr-dark.svg">
    <img src="docs/media/readme/real-vrr-light.svg" width="270" alt="Real VRR: the screen refreshes in step with the game, even when its speed varies."></picture></a>
  <a href="docs/frame-warp.md"><picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/frame-warp-dark.svg">
    <img src="docs/media/readme/frame-warp-light.svg" width="270" alt="Frame Warp: a turn of the camera shows on the next refresh, while the HUD stays still."></picture></a>
</p>

**See where every millisecond goes.** Open **Stream details** while you play. Rubylight times each step on the PC, from the game's picture to the packet on its way, and shows what held a frame up.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-details-dark.webp">
    <img src="docs/media/readme/console-details-light.webp" width="900" alt="Stream details for Redline on a phone: charts of the network round trip, the bitrate and the host processing, a bar that splits the time on the PC into capture, convert, encode, and pace and send, and the frame rate at each stage.">
  </picture>
</p>

[Latency and smoothness](docs/performance.md) · [Frame Warp](docs/frame-warp.md) · [Real VRR](client/docs/real-vrr.md) · [PyroWave](client/docs/pyrowave-decode.md) · [Follow a single frame](docs/timing-record.md)

## Get started in three steps

1. **Install Rubylight on your gaming PC.** On Windows, [download the installer](https://github.com/RamazanKara/Rubylight/releases/latest) and run it. It sets up the service and the signed drivers for virtual displays and controllers. Already using Sunshine, Apollo or Vibepollo? Replace it and keep your settings and paired devices, or [install alongside it](docs/getting-started.md#coming-from-another-host). On Linux, one command [installs the package for your distribution](docs/linux-install.md) and opens the console:

   ```sh
   curl -fsSL https://rubylight.de/install.sh | sh
   ```

   On a Mac with Apple silicon, use Homebrew, or [drag the app to Applications](docs/macos.md#install-and-start). The guide also shows how to allow it the first time:

   ```sh
   brew install --cask ramazankara/tap/rubylight
   ```

2. **Pair on your home network.** Open [https://localhost:47990](https://localhost:47990) on the PC and choose a password. Under **Devices**, select **Pair a device** and scan the QR code with [Nightjar](client/README.md#download). With Moonlight, enter the PIN it shows.
3. **Start Desktop or a game.** Begin with 1080p60 without HDR to check picture, sound and controls, then go up. **Home** shows how the stream is doing.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-devices-dark.webp">
    <img src="docs/media/readme/console-devices-light.webp" width="900" alt="The Devices page with Pair a device open: a sample QR code to scan with Nightjar, what the new device may do, and a button to use a PIN.">
  </picture>
</p>

[Step-by-step setup](docs/getting-started.md) · [Pairing problems](docs/troubleshooting.md#moonlight-cannot-find-or-pair-with-the-pc) · [Black screen](docs/troubleshooting.md#black-picture-no-display-or-wgc-fails) · [Code signing policy](docs/code-signing-policy.md)

<details>
<summary>Installer and portable package names</summary>

Use the version number on the [latest download page](https://github.com/RamazanKara/Rubylight/releases/latest). The file names below show the version in this source tree. Its [release](https://github.com/RamazanKara/Rubylight/releases/tag/v8.3.0) page becomes available on publication.

- `rubylight-setup-8.3.0.exe` installs the Windows service and virtual display / gamepad drivers.
- `rubylight-8.3.0-windows-x64.zip` runs without installation. Extract the complete archive and open **Start Rubylight.exe**. Use an active monitor for the first stream.

</details>

<a id="every-device-you-have"></a>

## Play on any screen

[Nightjar](client/README.md) is the app made alongside Rubylight, for **Android, Android TV, Fire TV, Windows, Linux, Steam Deck, macOS, iPhone, iPad, Apple TV and LG TVs**. Moonlight works too, so you can keep the app you have.

<p align="center">
  <a href="client/README.md"><img src="client/docs/assets/readme/showcase.webp" width="900" alt="Nightjar streaming on a computer and a phone, with the Control Center row along the bottom of the screen."></a>
</p>

[Download Nightjar](https://github.com/RamazanKara/nightjar/releases/latest) · [Google Play](https://play.google.com/store/apps/details?id=com.butterpollo.client) · [Guide](client/README.md) · [Video tour](client/docs/assets/readme/nightjar-tour.mp4) · [Website](https://rubylight.de/nightjar/)

<details>
<summary>Easy to miss: clipboard, voice chat, gyro aiming, shortcuts and more</summary>

- **Copy on one side, paste on the other.** Turn on **Clipboard sync** in Nightjar's settings. The PC must allow the clipboard for that device.
- **Aim with your phone.** Turn on **Use device motion sensors** in Nightjar on Android, iPhone and iPad, for a controller without a gyro.
- **Talk in voice chat.** Turn on **Microphone forwarding** in Nightjar's audio settings. On Windows, the PC needs Steam or Rubylight's [USB audio support](docs/microphone.md).
- **Use the device as a controller only.** On the PC, turn on **Remote Input app entry** (**Settings → Sound & controls → Input devices**), then choose **Remote Input** in Nightjar's library.
- **Start a game from your home screen.** Choose **Create shortcut** on a game to put it on the Android home screen, the Windows desktop or in the Linux app menu.
- **Less banding in skies and gradients.** Turn on **10-bit SDR color** in Nightjar's video settings, for streams without HDR.
- **Everyone with their own Steam account.** Choose an account for a device, and its Steam games start signed in with it. [How it works](docs/configuration.md#steam-account-per-device)

</details>

### Works with the client you already have

Rubylight speaks the Moonlight protocol. [Extras](docs/native-api.md) switch on only when an app says it supports them.

| Client | Platforms | What you get |
| --- | --- | --- |
| [Nightjar](https://github.com/RamazanKara/nightjar) ([website](https://rubylight.de/nightjar/)) | Android 7.1+, Android TV, Fire TV, Windows, Linux, Steam Deck, macOS, iOS, iPadOS, Apple TV, webOS | Everything on this page, as far as the device allows |
| [Moonlight](https://moonlight-stream.org) | Windows, macOS, Linux, Android, iOS, Apple TV, Xbox &amp; community ports | H.264, HEVC and AV1 in SDR or HDR, plus the Couch menu (`L3 + R3`) |
| [Artemis](https://github.com/ClassicOldSong/moonlight-android) | Android | Virtual displays matched to the device |
| [Nonary’s Moonlight](https://github.com/Nonary/moonlight-qt) | Desktop (Moonlight-Qt fork) | PyroWave 4:4:4 &amp; DualSense controller speakers |
| Browsers &amp; Samsung TVs | WebRTC (`/play`, `/guest`, `/work`) | H.264, HEVC and AV1 with HDR, surround sound, controllers and on-screen controls ([WebRTC](docs/webrtc.md)) |

<a id="in-a-browser-and-with-friends"></a>

### In any browser

On a borrowed laptop or in a TV browser, open **`/play`** on your PC's address and pick a game. The player has sound, controllers, HDR and on-screen controls, and a menu for everything else.

<p align="center">
  <img src="docs/media/readme/browser-play.webp" width="900" alt="The stream menu in the browser player over the game Redline: full screen, mouse lock, sound, figures and typing, with volume, special keys, resolution, frame rate and codec below.">
</p>

Turn on **WebRTC server** under **Settings → Network → WebRTC** and restart Rubylight once. [Browser streaming](docs/webrtc.md)

## Away from home

Your device and your PC find each other. Nightjar tries a direct connection and your private networks at the same time, and the first to answer carries the stream.

<p align="center">
  <picture>
    <source media="(min-width: 601px) and (prefers-color-scheme: dark)" srcset="docs/media/readme/away-dark.svg">
    <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/media/readme/away-phone-dark.svg">
    <source media="(max-width: 600px)" srcset="docs/media/readme/away-phone-light.svg">
    <img src="docs/media/readme/away-light.svg" width="900" alt="Three ways from your device to your PC at home: direct, found through the open directory OpenDHT; Tailscale, built into both apps without a system VPN; and ZeroTier, built into both apps, several networks at once. All are tried at once, and no Rubylight server is in between.">
  </picture>
</p>

- **Direct.** Both sides open a path through their routers. They find each other through OpenDHT, a public directory, with notes only the two of them can read.
- **Tailscale and ZeroTier, built in.** Join up to eight networks at the same time. Rubylight and Nightjar bring their own connection, so your system needs no VPN.
- **Pair from anywhere.** With Tailscale, add the PC by its name, even if your device has never been on your home network.
- **Wake the PC from afar.** A computer that stays on at home [wakes it for you](docs/play-anywhere.md#wake-the-pc-from-away).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-networks-dark.webp">
    <img src="docs/media/readme/console-networks-light.webp" width="900" alt="Private networks in the console with three sample networks connected at once: one Tailscale network and two ZeroTier networks, one of them accepting subnet routes. Below them is the form that adds one more.">
  </picture>
</p>

Turn on **Play over the internet** in both apps. You add your networks under **Settings → Network → Private networks** in the console on the PC, and under **Streaming → Private networks** in Nightjar.

[Play over the internet](docs/internet-play.md) · [Private networks](docs/internet-play.md#private-networks) · [Hotels, trains and offices](docs/play-anywhere.md)

## Friends join with a link

Send a link that expires on its own. Up to four friends watch your game or play along, each in their own browser, once **WebRTC server** is on.

<p align="center">
  <img src="docs/media/readme/browser-guest.webp" width="900" alt="A guest named Sam playing Redline in a browser with a controller, keyboard and mouse. The controls and the stream’s figures are at the top.">
</p>

You can also invite another paired device into a running game, move the game to another device with **Continue here**, or [set up co-op](docs/nucleus-coop.md) for up to four players, each with their own picture, sound and controller.

[Guest links](docs/browser-guests.md) · [Play together](docs/play-together.md) · [Co-op](docs/nucleus-coop.md)

## From the couch

Hold `L3 + R3` in any Moonlight app, or press `Ctrl+Alt+Backspace`, and the Couch menu opens over your game. The PC draws it into the picture, so it works on every device.

<p align="center">
  <img src="docs/media/readme/couch-menu.webp" width="900" alt="The Couch menu over the game Redline: back to game, Radeon settings, stream preset, night mode, headphone surround, privacy curtain, save a clip of the last 30 seconds, encoder focus, sleep when idle, leave, leave and restore PC, and quit game.">
</p>

- **Save what just happened.** Turn on **Instant replay & clips** under **Settings → Picture → Stream DVR and clips**, and the last 30 to 120 seconds stay ready. Choose **Save clip** in the Couch menu, **More → Clips** in Nightjar, or the console's **Clips** page. Nothing is encoded again.
- **Pause a game that has no pause.** Set **Settings → Games → App behavior → Pause games** to **Allow from devices**, then choose **Pause** under **More → Power** in Nightjar or on the console's **Home**. It works with supported single-player games when anti-cheat is off, and **Pause and play** starts a second game meanwhile.
- **The game's cover instead of the desktop, in Nightjar.** Turn on **Settings → Games → Launch curtain**, and it stays until the game is there.
- **Wake, restart or shut down the PC** from the device.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-clips-dark.webp">
    <img src="docs/media/readme/console-clips-light.webp" width="900" alt="The Clips page: the last 120 seconds are ready to save, and five saved clips stand below with their covers, lengths and sizes.">
  </picture>
</p>

[Couch menu](docs/configuration.md#couch-menu) · [Clips](docs/configuration.md#stream-dvr-and-clips) · [Pause games](docs/configuration.md#pause-games) · [Launch curtain](docs/configuration.md#launch-curtain)

## The console

You set Rubylight up in a browser. **Home** shows the running stream, **Games** your library, **Devices** who may do what, and `Ctrl+K` finds any page or setting.

<p align="center">
  <a href="docs/media/readme/console-tour.mp4"><picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/media/readme/console-stream-dark.webp">
    <img src="docs/media/readme/console-tour.webp" width="900" alt="A short film through the console: the live stream with its privacy curtain and details, the games and one game’s own settings, a search in the settings, pairing a device, the displays and the saved clips."></picture></a><br>
  <sub><a href="docs/media/readme/console-tour.mp4">Watch the tour (MP4)</a></sub>
</p>

**On your phone too.** Check on the stream, start a game, save a clip or let a new device in, without getting up.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-phones-dark.webp">
    <img src="docs/media/readme/console-phones-light.webp" width="900" alt="The console on a phone, three times: Home with the running game, Games with its covers, and Clips with the replay ready to save.">
  </picture>
</p>

**Your library fills itself** from Steam, Epic Games, Battle.net, EA app, Ubisoft Connect, GOG, Xbox, Microsoft Store, Playnite and ROM folders.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-games-dark.webp">
    <img src="docs/media/readme/console-games-light.webp" width="900" alt="The Games page, a wall of covers with the launcher under each game. Redline is marked as running, and the rail says it is live.">
  </picture>
</p>

**Settings that explain themselves.** Give a game its own bitrate, frame limit, display mode, controller type or graphics driver profile. Search finds every option, tells you when it waits for another one, and brings the default back whenever you like.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-game-dark.webp">
    <img src="docs/media/readme/console-game-light.webp" width="400" alt="The page of the game Ashen Crown with its cover, a saved clip and two settings of its own, one of them a maximum bitrate of 60 Mbps.">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-search-dark.webp">
    <img src="docs/media/readme/console-search-light.webp" width="400" alt="A search for clips in the settings: the options that need Instant replay say so, and a changed storage limit offers to go back to its default.">
  </picture>
</p>

**Displays that sort themselves out.** Choose what your monitors do while you stream, and see real and virtual displays the way Windows arranges them. During a stream, `Ctrl+Alt+Shift+F1` to `F12` switch between them. **Privacy curtain** blanks the PC's monitors while you play elsewhere.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-settings-dark.webp">
    <img src="docs/media/readme/console-settings-light.webp" width="400" alt="The settings for the virtual display and for the monitors while streaming, with a drawing: the PC’s monitors are off and the stream is the main screen.">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-displays-dark.webp">
    <img src="docs/media/readme/console-displays-light.webp" width="400" alt="The display layout, drawn to scale: a side monitor, a desk monitor and a virtual display that can be dragged into place.">
  </picture>
</p>

**Every stream on record.** The **Sessions** page lists up to the last 200 streams, kept for 90 days, with picture, frame rate, bitrate and loss, so you know which settings suit which device.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-sessions-dark.webp">
    <img src="docs/media/readme/console-sessions-light.webp" width="900" alt="The Sessions page, a list of past streams with their game, device, length, picture, frame rate, bitrate and how they ended.">
  </picture>
</p>

[Games and apps](docs/everyday-use.md#games-and-apps) · [Display setup](docs/getting-started.md#virtual-displays-and-updates) · [Settings for one game or device](docs/configuration.md#settings-for-one-app-or-device)

## Mac

A Mac with Apple silicon streams its games and its desktop to every screen that a PC can reach: Nightjar, Moonlight or a browser. Each device gets a virtual display in its own size and refresh rate, and your own arrangement returns afterwards. Games from Steam, Epic, GOG and Heroic are in the library by themselves.

Sound, keyboard, mouse and clipboard work right away. Controllers with rumble, gyro and touchpad need one more free app, [MacUSBIP](docs/macos.md#controllers). [What works on a Mac](docs/macos.md) lists the rest, with HDR, 4:4:4 color and browser play.

The Mac host is the work of [Karan Misra](https://github.com/kidoman).

[Stream from a Mac](docs/macos.md) · [Permissions](docs/macos.md#permissions) · [Controllers on a Mac](docs/macos.md#controllers)

## Linux and Steam Deck

The Linux host streams your Wayland or X11 desktop, a single window, or a game in a Gamescope session with its own screen, sound and controls. It installs with one command on Debian, Ubuntu, Fedora, openSUSE, Arch and SteamOS.

On a Steam Deck or a living room PC, the optional [Decky Loader panel](rust/decky/README.md) puts the host into Quick Access. See who is connected, pair a device with a PIN or QR code, disconnect a viewer, and start, stop or restart Rubylight without leaving Gaming Mode. It is a [separate download](docs/linux-install.md#steamos) beside the Linux packages.

<p align="center">
  <img src="docs/media/readme/deck-panel.webp" width="900" alt="The Rubylight panel at the right edge of a running game: streaming to the living room TV, with buttons to disconnect the viewer, show a pairing QR code, and restart or stop the host.">
</p>

[Install on Linux](docs/linux-install.md) · [SteamOS and the panel](docs/linux-install.md#steamos) · [Linux guide](docs/linux.md)

<a id="workstations"></a>

## Work

**A second desktop on your PC.** Open your code editor, a terminal and shared folders in a Windows desktop of their own, from a laptop, a tablet or a browser. A game at the desk keeps its focus, and the keyboard, mouse, clipboard and sound of Work stay in Work.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-active-dark.webp">
    <img src="docs/media/readme/console-active-light.webp" width="400" alt="A running Work session with a laptop in control, a tablet watching, its use of the PC and the Emergency disconnect button.">
  </picture>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-access-dark.webp">
    <img src="docs/media/readme/console-access-light.webp" width="400" alt="The Work access of a laptop, with switches for viewing, control, internet access and approval at the PC.">
  </picture>
</p>

1. **Set it up once.** On Windows it needs the installed service and **Windows Pro, Education or Enterprise**. Open **Work** in the console to check the PC and set it up.
2. **Decide per device.** Pairing a device for games gives it no access to Work. Open **Edit access** and choose **View**, **Control**, **Full access** or **Custom**.
3. **Connect from Nightjar or a browser.** Single app windows or the whole desktop. Apps keep running when you leave, and **Emergency disconnect** at the PC ends every session at once.

[Work on Linux](docs/linux.md#work) gives Nightjar an offline desktop with a separate clipboard and optional sound. Work connections run over their own **TLS 1.3** connection, and both sides prove who they are. The ordinary **Desktop** entry shares your current session.

[Work guide](docs/workstation-mode.md) · [Device permissions](docs/everyday-use.md#work) · [Games and Work in Nightjar](client/README.md#games-and-work)

## AI assistants

<a id="mcp-remote-computer-use"></a>

An assistant such as Claude, Codex or Cursor can use the PC, if you turn it on and approve each session. It connects through **`rubylight-mcp`**, a separate program, and gets a virtual display of its own where the display driver is installed. Move the mouse or press a key and its session ends; **`Ctrl+Alt+Esc`** locks it out until you allow it again.

<p align="center">
  <a href="docs/media/readme/mcp-workstation-demo.mp4"><picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/media/readme/console-mcp-active-dark.webp">
    <img src="docs/media/readme/mcp-workstation-demo.webp" width="900" alt="A short film in which an AI assistant asks to use the PC, someone approves it, its actions are listed, and Take over stops it."></picture></a><br>
  <sub><a href="docs/media/readme/mcp-workstation-demo.mp4">Watch the film (MP4)</a></sub>
</p>

<details>
<summary>Set it up, and what limits it</summary>

Turn on **Settings → Advanced → MCP computer use → Allow MCP Computer Use**. The page shows the configuration to copy and whether the takeover hotkey works. `rubylight-mcp --doctor` checks the connection.

```json
{
  "mcpServers": {
    "rubylight": {
      "command": "rubylight-mcp",
      "args": ["--target", "auto"]
    }
  }
}
```

- **You approve each session** before it can see the screen or press a key, at the PC or from a paired device with the permissions **Launch apps** and **Host control**.
- **You always come first.** Your own mouse or keyboard ends its session and lets go of every key and button it held. It has to ask again, 5 seconds later at the earliest by default. After **Take over**, it can't even ask until someone at the PC, or on such a device, chooses **Reset**.
- **It is limited to 10 actions a second** by default. The list of its actions says how much it typed or copied, never what.
- **Diagnostic tools stay out** unless you start the server with `--dev`, which is meant for isolated tests.

The same server also works with Nightjar on a computer ([setup](client/README.md)).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/readme/console-mcp-active-dark.webp">
    <img src="docs/media/readme/console-mcp-active-light.webp" width="900" alt="The Work page while an assistant is active, with the buttons Pause agent and Take over, and its last five actions: session approved, a picture of the screen, a click, 7 characters typed, and one more picture.">
  </picture>
</p>

</details>

[Computer use guide](docs/mcp-computer-use.md) · [Let an assistant find out why a stream stutters](docs/ai-troubleshooting.md) · [`.mcp.json`](.mcp.json)

<a id="interactive-display-topology--blanket-host-defaults"></a>

## Under the hood

<details>
<summary>Displays, pacing, codecs, sound, controllers and network in detail</summary>

| Part | What it does |
| --- | --- |
| **Virtual display and capture** | Rubylight's display driver (`rubylight-vdisplay`) hands finished frames straight to the encoder and offers up to 1000 Hz. Monitors use Windows Graphics Capture, with Desktop Duplication as the fallback. |
| **Mouse pointer** | The pointer travels apart from the picture, so Nightjar and browsers draw it at the refresh rate of your screen. **Automatic mouse mode** changes between looking around in a game and pointing on the desktop. |
| **Smooth motion** | Fixed Grid pacing and Display phase lock line the capture up with your screen. [Real VRR](client/docs/real-vrr.md) follows the game on screens with variable refresh, and [Frame Warp](docs/frame-warp.md) shows a turn of the camera on the next refresh. |
| **Codecs and HDR** | AMD Radeon through AMF, NVIDIA through NVENC, Intel through Quick Sync, and VA-API on Linux: H.264, HEVC and AV1. HDR10, HDR10+, HLG and Dolby Vision. 4:4:4 color, and [PyroWave](client/docs/pyrowave-decode.md) up to 8 Gbps for fast home networks. |
| **Sound** | Up to 7.1.4 Opus, lossless PCM, Dolby Digital and DD+. Sound of the game alone, separate sound per display, mixing for guests, and your device's microphone on the PC. |
| **Controllers, mouse and keyboard** | The virtual controller can be an Xbox, DualSense ([haptics and speaker](docs/dualsense-haptics.md)), DualShock 4, Switch Pro, Switch 2 Pro or Steam Controller. Windows sees a [real mouse and keyboard](docs/virtual-mouse.md). [USB forwarding](docs/usb-forwarding.md) is optional. |
| **Weak Wi-Fi and the internet** | Error correction repairs lost packets, the bitrate follows the connection, and a stream survives a change of network. Streams that leave your home network are encrypted when the device can do it, and [direct play over the internet](docs/internet-play.md) works without a VPN. |

</details>

## Requirements

| | Requirement |
| --- | --- |
| **Windows** | Windows 10 or Windows 11, x64. Virtual displays need Windows 11 23H2 or later. Work needs Windows Pro, Education, or Enterprise. |
| **Linux** | Debian, Ubuntu, Fedora, openSUSE, Arch or SteamOS, x64, with a Wayland or X11 desktop and PipeWire. [Install guide](docs/linux-install.md) |
| **Mac** | Apple silicon, macOS 13 or later. Drag the app from the disk image to Applications or run `brew install --cask ramazankara/tap/rubylight`. Update with `brew upgrade --cask --greedy rubylight`. Remove with `brew uninstall --cask rubylight`. [Set-up guide](docs/macos.md). The Mac host is the work of [Karan Misra](https://github.com/kidoman). |
| **Graphics** | AMD Radeon with AMF and AMD Software, NVIDIA with [NVENC](docs/nvenc.md), or Intel with [Quick Sync](docs/quick-sync.md). On Linux, VA-API or NVENC. On a Mac, VideoToolbox. Rubylight finds out by itself which codecs your graphics card encodes. |
| **Network** | Your home network, a private network, or [direct play over the internet](docs/internet-play.md). Connect the PC by cable if you can. PyroWave works best on Gigabit Ethernet or Wi-Fi 6E/7. |
| **Client** | Any [Moonlight-compatible client](#works-with-the-client-you-already-have) or a modern browser. |

The [hardware matrix](docs/hardware-matrix.md) lists the codecs and features by graphics card, Windows version and client.

## Documentation

| Topic | Document |
| --- | --- |
| Installing, pairing, and the first stream | [Getting started](docs/getting-started.md) |
| The Mac host | [Stream from a Mac](docs/macos.md) |
| The Linux host and SteamOS | [Install on Linux](docs/linux-install.md) · [Linux guide](docs/linux.md) |
| Playing away from home | [Play over the internet](docs/internet-play.md) · [Private networks](docs/internet-play.md#private-networks) |
| Co-op, guests, and browsers | [Co-op](docs/nucleus-coop.md) · [Guests in the browser](docs/browser-guests.md) · [Browser streaming](docs/webrtc.md) |
| Displays, HDR, codecs, audio, controllers, per-game settings, and every configuration key | [Configuration](docs/configuration.md) |
| Pairing, picture, color, smoothness, and update problems | [Troubleshooting](docs/troubleshooting.md) |
| Your own desktop for work, from another device | [Work](docs/workstation-mode.md) |
| Remote AI control, guardrails, and standalone `rubylight-mcp` server | [MCP Computer Use](docs/mcp-computer-use.md) |
| Letting an AI assistant find the cause of a stream problem | [AI troubleshooting](docs/ai-troubleshooting.md) |
| Latency, smoothness, timings, and measuring your own setup | [Performance](docs/performance.md) · [Timing record](docs/timing-record.md) |
| Camera turns on the next refresh, and variable refresh rate | [Frame Warp](docs/frame-warp.md) · [Real VRR](client/docs/real-vrr.md) |
| Complete feature list | [Features](docs/features.md) |
| Graphics cards, Windows versions, and clients | [Hardware matrix](docs/hardware-matrix.md) |
| Internal host architecture | [Architecture](docs/architecture.md) |
| What the host sends over the network | [Privacy](docs/privacy.md) |
| Integrations | [HTTP API](docs/api.md) · [Native API](docs/native-api.md) · [Webhooks](docs/webhooks.md) |

[Documentation index](docs/README.md) · [rubylight.de](https://rubylight.de/)

## What players are saying

- *“Fantastic job! Host processing latency has never been this low 🎉.”* — **u/Short_Dimension7967**
- *“The difference was especially noticeable when streaming from work over Tailscale.”* — **u/Amaanx6191**
- *“My encoding times are actually slashed in half which is incredible.”* — **u/astero-dax**
- *“Gameplay felt very smooth.”* — **j-scrizz**
- *“stream is running flawlessly.”* — **SirvanD**
- *“You have been doing an awesome job putting time where it matters.”* — **mdahal**
- *“Really liking this setup, thanks for giving AMD some love!”* — **duwial**
- *“I absolutely love what you have done here.”* — **u/AlphaLo**

## Building from source

The host builds with Rust 1.98.1 (GNU target) and MSYS2. The virtual display and virtual gamepad drivers also use Visual Studio with the Windows Driver Kit. Run these commands in a Visual Studio x64 developer PowerShell.

```powershell
git clone https://github.com/RamazanKara/Rubylight.git
cd Rubylight
git submodule update --init --recursive
.\rust\build.ps1 -FetchDependencies -Package
```

The [build guide](docs/building.md) lists the prerequisites, options, and outputs. The [developer guide](rust/README.md) describes the crates and how to run the host from source. Nightjar is developed in this repository under [`client/`](client) and released from [RamazanKara/nightjar](https://github.com/RamazanKara/nightjar) with its own version numbers. [Building Nightjar](client/docs/building.md) covers its toolchains.

## Support

Report problems in [GitHub issues](https://github.com/RamazanKara/Rubylight/issues/new/choose) and attach the support bundle from the console’s **Help** page. [Sponsorship](https://github.com/sponsors/RamazanKara) and [Buy Me a Coffee](https://buymeacoffee.com/RamazanKara) go towards a code signing certificate for the installer and the virtual display driver ([#55](https://github.com/RamazanKara/Rubylight/issues/55)).

<a id="new-in-81"></a>

## Project status

- Rubylight is developed on `main` for Windows and Linux PCs with AMD, NVIDIA and Intel graphics and for Macs with Apple silicon. Nightjar is the matching client. The [release notes](rust/RELEASE_NOTES.md) list every change.
- **A new version comes out every week.** Beta releases come out every day for experienced players who want the newest features first and don’t mind a rough edge: turn on **Settings → This PC → Updates → Beta releases** in Rubylight, and **Settings → App → Beta releases** in Nightjar.
- Rubylight was called **Butterpollo** until October 2026. The executable (`butterpollo.exe`), the profile folder (`%ProgramData%\Butterpollo`), and the `BUTTERPOLLO_*` environment variables keep that name, so existing installations and scripts continue to work.

## Credits and license

Rubylight is licensed under **GPL-3.0**. Everyone who helped, with their GitHub names, is in [CONTRIBUTORS.md](CONTRIBUTORS.md).

**Pull request contributors** — thank you to everyone who contributed pull requests to Rubylight and Nightjar:
- **Karan Misra** ([@kidoman](https://github.com/kidoman)) built the **Mac host**, which streams a Mac's screen, sound and controls ([#397](https://github.com/RamazanKara/Rubylight/pull/397)).
- **Wan Arif** ([@zerofltexx](https://github.com/zerofltexx)) for Apple TV (tvOS) support ([#284](https://github.com/RamazanKara/Rubylight/pull/284)), **Cliwen21** ([@cliwen21](https://github.com/cliwen21)) for iPhone Duo screens and fold-aware layouts ([#295](https://github.com/RamazanKara/Rubylight/pull/295)), **Karan Misra** ([@kidoman](https://github.com/kidoman)) for Apple CI runner retries and release verification ([#300](https://github.com/RamazanKara/Rubylight/pull/300)), and **harleybong** ([@harleybong](https://github.com/harleybong)) for webOS packaging, quit handling, build optimization, defaults, polling, and cover-blur memory improvements ([nightjar#388](https://github.com/RamazanKara/nightjar/pull/388)–[#393](https://github.com/RamazanKara/nightjar/pull/393)) and separate pairings for two hosts on one PC ([nightjar#406](https://github.com/RamazanKara/nightjar/pull/406)), **ouryuk** ([@ouryuk](https://github.com/ouryuk)) for direct HEVC display on the Raspberry Pi 5 ([#323](https://github.com/RamazanKara/Rubylight/pull/323)), and **stemyk8-ops** ([@stemyk8-ops](https://github.com/stemyk8-ops)) for the website's plain-text guide ([#330](https://github.com/RamazanKara/Rubylight/pull/330)).
- Also thank you to [@justin-delano](https://github.com/justin-delano), [@umbertomarotta](https://github.com/umbertomarotta), [@griff12](https://github.com/griff12), [@kobimx](https://github.com/kobimx), [@fpanizza1](https://github.com/fpanizza1), [@MarcAlmirallBertran](https://github.com/MarcAlmirallBertran), [@chakib-belgaid](https://github.com/chakib-belgaid), [@madesho](https://github.com/madesho), [@Sapd](https://github.com/Sapd), [@karsyboy](https://github.com/karsyboy), [@sparky3387](https://github.com/sparky3387), [@jtsorlinis](https://github.com/jtsorlinis), [@bclarke123](https://github.com/bclarke123), [@NanashiGIT](https://github.com/NanashiGIT), [@JordanBourgault](https://github.com/JordanBourgault), [@n8jadams](https://github.com/n8jadams), [@jevonlipsey](https://github.com/jevonlipsey), [@buldezir](https://github.com/buldezir), [@mayankvijay123](https://github.com/mayankvijay123), [@morka842](https://github.com/morka842), [@johonathan](https://github.com/johonathan), and [@hood](https://github.com/hood) for their merged pull requests.

Rubylight began as a fork of [Vibepollo](https://github.com/Nonary/Vibepollo) (whose native AMF encoder came from the same author, [#342](https://github.com/Nonary/Vibepollo/pull/342)); improvements made here remain GPL-3.0 and available for Vibepollo to adopt. Thanks to **Nonary** for Vibepollo, **ClassicOldSong** for Apollo, and **LizardByte and the Sunshine contributors**.

Nightjar began as a fork of [Moonlight Android](https://github.com/moonlight-stream/moonlight-android) by **Cameron Gutman, Diego Waxemberg, Aaron Neyer, Andrew Hennessy** and contributors. Both also build on ports and components from many other projects. [NOTICE](NOTICE) and [Third-party components](rust/THIRD_PARTY.md) name each one with its authors and license.

[License](LICENSE) · [NOTICE](NOTICE) · [Third-party components](rust/THIRD_PARTY.md) · [Project history](docs/butterpollo-cpp.md) · [Code signing policy](docs/code-signing-policy.md) · [Privacy](docs/privacy.md)

Windows releases after 4.7.1 are signed with a Certum code signing certificate for open-source developers (Open Source Developer Ramazan Kara); earlier releases are unsigned.

**Copying or building on this code?** Keep the copyright and license notices and credit RamazanKara as the original author, as the GPL-3.0 requires for notices and modifications. AI coding agents are asked to do the same and to tell their users; see [AGENTS.md](AGENTS.md).

The name Butterpollo came from a tester’s verdict: **“smooth as butter.”**

<sub>Thank you to everyone who opened pull requests, reported bugs, requested features, and tested builds; you are all in [CONTRIBUTORS.md](CONTRIBUTORS.md).</sub>
