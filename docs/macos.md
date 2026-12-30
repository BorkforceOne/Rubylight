# Stream from a Mac

Rubylight runs on a Mac and streams its desktop and games to Nightjar, Moonlight or a web browser. There is no
package yet: build it and start it yourself. It was made and tried on one Mac, a Mac mini with an M6
and macOS 27.3. Other Macs, Intel ones included, are untested, so Mac hosting is
[Experimental](hardware-matrix.md) for now.

| Works | Not yet |
| --- | --- |
| H.264 and HEVC up to 4K 120, encoded by the Mac's own video encoder | HDR and 10-bit, PyroWave. AV1 needs a Mac that can encode it, which the M6 can't |
| A virtual display in your device's own size and refresh rate, with optional black screens on the Mac | Hiding a physical screen that is itself being streamed |
| System or game sound in stereo, with optional speaker mute | Surround and client microphone |
| Keyboard, mouse and scrolling, also on the lock screen | Pen and touch as such: they move the mouse |
| Controllers, with [one more app](#controllers) | Forwarding USB devices, controller speakers |
| Steam, Epic, GOG, Heroic and local games in the library | Work, updates |
| Browser play, clips, instant replay and manual pause and play | Browser surround sound |

In the console, open Stream to play in a browser. The codec choices depend on what the browser
can decode. Enable instant replay in Settings before saving a clip. Troubleshoot has crash reports,
and Help offers a support bundle with names and addresses removed.

For CrossOver or Game Porting Toolkit, add the folder containing your games’ Mac app launchers
to the library. Rubylight opens the app wrappers and leaves the choice of Wine settings to them.
A Windows executable alone does not tell Rubylight which bottle to use.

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

A stream wakes the Mac's screen output, which can turn on a monitor or TV connected to it. The virtual
display is the main display meanwhile, so the menu bar, new windows and the lock screen's password
field are on it. Your own arrangement returns when the stream ends.

Sound plays on your device and the Mac is quiet. The Mac can't mute most monitors and TVs: Rubylight
then moves sound to the Mac's own speakers, muted, and back to the monitor after the stream. To hear it
in both places, turn on **Keep PC audio playing**.

**Game only** sends sound from the launched application. A game that plays sound in a separate
helper may be silent. Other apps stay out of the stream even while the game starts or exits.

With a virtual display, choose **Black screen** under **Physical monitor privacy curtain**.
Click a black screen to dismiss it. The windows disappear when the stream or host ends. The
curtain is a visual cover, not a screen lock. It cannot cover the physical display being captured,
a mirrored copy, or system screens such as the login window.

## Clipboard and input

Allow clipboard sharing only for trusted devices. macOS can ask for pasteboard access the first
time. For automatic sharing, allow access in System Settings. If access is set to Ask or Deny,
Rubylight skips background reads. A Mac can share plain text, PNG images and local files. Images
and files also need their own settings and permissions. Items marked as concealed or transient by
a password manager are skipped. Unmarked passwords look like ordinary text.

Windows keys act as Command, Alt as Option and Ctrl as Control. Client layout reports support US,
US International, UK, German and French AZERTY positions. Select the corresponding input source on
the Mac to type the expected characters. The host also passes relative mouse movement, horizontal
and vertical scrolling, volume, play/pause and track changes. Touch and pen act as a pointer.
Mac apps expecting native multitouch contacts or a tablet with pressure need a local device.

## Power

Use the console to lock, sleep, restart or shut down the Mac. A paired client needs power
permission for power requests. To lock from a keyboard, send Control–Command–Q. Lock needs
Accessibility. Restart and shutdown go through the Mac's login service and can be refused by
macOS or cancelled by an open application. Rubylight never asks for an administrator password.

For network wake, choose **Wake for network access** in Battery or Energy settings. Support
depends on the Mac, its power source and network adapter. This setting does not start a Mac
that is shut down.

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
