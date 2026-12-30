# Stream from a Mac

Rubylight runs on a Mac and streams its desktop and games to Nightjar or Moonlight. There is no
package yet: build it and start it yourself. It was made and tried on one Mac, a Mac mini with an M6
and macOS 27.3. Other Macs, Intel ones included, are untested, so Mac hosting is
[Experimental](hardware-matrix.md) for now.

| Works | Not yet |
| --- | --- |
| H.264 and HEVC in hardware, including 10-bit and 4:4:4 HEVC where supported | HDR on virtual displays, PyroWave |
| A virtual display in your device's own size and refresh rate | Hiding the picture from the Mac's own screen |
| Sound in stereo, with the Mac's speakers muted meanwhile | Surround, sound of one game only, microphone |
| Keyboard, mouse and scrolling, also on the lock screen | Pen and touch as such: they move the mouse |
| Controllers, with [one more app](#controllers) | Forwarding USB devices, controller speakers |
| Steam, Epic, GOG and local games in the library | Work, clips, streams to a browser, updates, power controls |

## Build and start

You need Xcode's command line tools, [Rust](https://rustup.rs), Python 3, Node.js and Homebrew's Opus
(`brew install opus`). In a copy of the repository:

```sh
python3 tools/dev.py cargo -- build --release -p butterpollo --bin butterpollo
(cd rust/web && npm ci && RUBYLIGHT_TARGET=macos npm run build)
```

The first command prints its target folder. Start `release/butterpollo` from there, as the user whose
desktop you want to stream and never with `sudo`:

```sh
<target folder>/release/butterpollo --assets rust/web/dist --no-tray
```

Then open <https://localhost:47990>, set a password and pair your device.

## Permissions

macOS asks for both when the first stream starts. Allow them in **System Settings, Privacy &
Security**, for the app you started Rubylight from (such as Terminal):

- **Screen & System Audio Recording**, for the picture and the sound. Restart Rubylight afterwards.
- **Accessibility**, for keyboard and mouse.

Home in the console says when one is missing. A Mac that nobody has signed in to since it started
can't stream.

## Screen and sound

For HDR10, use an HDR-capable physical display on an Apple silicon Mac with macOS 15 or
later. Choose that display on the host and enable HDR on your device. The Mac captures
HDR for that stream and leaves the desktop settings alone. For a virtual display, turn
off HDR on the device. You can still use 10-bit SDR over HEVC.

For sharp coloured text, choose HEVC with native 4:4:4 if both devices support it.
The host checks each profile by encoding a picture. AV1 requires a hardware encoder
that can send a complete 8-bit picture with its sequence header. An AV1 decoder alone
cannot do this. For high resolutions at 120 Hz, prefer HEVC and reduce the refresh
rate if frames arrive unevenly.

A stream wakes the Mac's screen output, which can turn on a monitor or TV connected to it. The virtual
display is the main display meanwhile, so the menu bar, new windows and the lock screen's password
field are on it. Your own arrangement returns when the stream ends.

Sound plays on your device and the Mac is quiet. The Mac can't mute most monitors and TVs: Rubylight
then moves sound to the Mac's own speakers, muted, and back to the monitor after the stream. To hear it
in both places, turn on **Keep PC audio playing**.

## Controllers

macOS lets only a few apps add a USB device, so controllers need one of them:

1. Download [MacUSBIP](https://github.com/tarekwasfy01/MacUSBIP/releases) and move **USBIP Client** to
   Applications. It is free, by another author and not part of Rubylight. 0.1.58 is the version tried.
2. Start a stream and connect a controller to your device. You never need to open the app.

Every controller appears as a DualSense over USB, whatever you hold. Games that know Apple's controller
support or SDL see it with rumble, gyro and touchpad. Without the app a stream has keyboard and mouse
and tells you what is missing.

## If something is wrong

- **Black picture or no stream:** check both permissions, then restart Rubylight.
- **The Mac stays silent after Rubylight crashed:** start Rubylight again, which puts the sound output
  back. Or unmute the Mac, and choose your monitor or TV again under **Sound** in System Settings.
- **A second display is left in System Settings:** macOS removes it when the screen next turns on.

[How it works](architecture.md#macos-host) · [Where the code is](code-map.md#macos-host)
