# Stream from a Mac

Rubylight streams your desktop and games to Nightjar, Moonlight or a web browser. The app requires an
Apple silicon Mac running macOS 13 Ventura or later. Sign in to your Mac before you stream.

[Karan Misra](https://github.com/kidoman) wrote the Mac host.

| Works | Not yet |
| --- | --- |
| H.264 and HEVC in hardware. AV1 on a Mac that can encode it | PyroWave |
| 10-bit color, full color (4:4:4) and HDR from an HDR screen over HEVC | HDR on a virtual display |
| A virtual display in your device's own size and refresh rate, with optional black screens on the Mac | Hiding a physical screen that is itself being streamed |
| System or game sound in stereo, with optional speaker mute | Surround and client microphone |
| Keyboard, mouse and scrolling, also on the lock screen | Pen and touch as such: they move the mouse |
| Controllers, with [one more app](#controllers) | Forwarding USB devices, controller speakers |
| Steam, Epic, GOG, Heroic and local games in the library | Work |
| Browser play, clips, instant replay and manual pause and play | Browser surround sound |

In the console, open Stream to play in a browser. The codec choices depend on what the browser
can decode. Enable instant replay in Settings before saving a clip. Troubleshoot has crash reports,
and Help offers a support bundle with names and addresses removed.

For CrossOver or Game Porting Toolkit, add the folder containing your games’ Mac app launchers
to the library. Rubylight opens the app wrappers and leaves the choice of Wine settings to them.
A Windows executable alone does not tell Rubylight which bottle to use.

## Install and start

1. With Homebrew, run `brew install --cask ramazankara/tap/rubylight` and open Rubylight in Applications.
   Or download the **macos-arm64.dmg** and its **.sha256** file from the
   [Rubylight releases](https://github.com/RamazanKara/Rubylight/releases). Open the image,
   drag Rubylight to **Applications**, eject the image and open the installed copy.
2. Rubylight is signed by the project. Apple has not notarized it. If macOS says Apple cannot
   verify that Rubylight is free of malware, click **Done**. Only for a download you trust,
   go to **System Settings → Privacy & Security → Security**, find Rubylight and click
   **Open Anyway**. Confirm and enter your Mac login password if asked.
   [Apple says](https://support.apple.com/guide/mac-help/mh40616/mac) the button stays for
   about an hour after you try to open the app. Stop if macOS reports damage or malware.
3. The console opens in your browser. Set a password and pair a device. Rubylight lives in
   the menu bar. Use **Open Rubylight** to return to the console and **Notifications** to
   allow pairing requests and problem alerts.
4. Choose **Start at login** in the menu if you want Rubylight whenever you sign in.
   If macOS asks, allow it in **Login Items**. A background start opens no setup windows.
   Rubylight retries a crashed host up to three times in a minute. Choosing **Quit** stops it.

To build from source, see [Build and sign Rubylight](../packaging/macos/README.md).

## Permissions

Only devices you pair can receive a stream. Choose **Review permissions** in the Rubylight menu.

- **Screen & System Audio Recording** shares your whole desktop, including notifications, and system
  sound. You can set up the host and pair without it, but you need it to stream.
- **Accessibility** lets paired devices use your keyboard and mouse, including opening apps
  and changing files. Choose **Watch only** to keep picture and sound without granting control.
  If both keyboard and mouse are off, Rubylight skips this step.

The buttons open **System Settings → Privacy & Security**. Turn on Rubylight in the relevant list.
If it is missing, drag it in from Finder or use **+**. You can turn access off there at any time.
Rubylight checks for changes for five minutes and restarts after setup. If you grant access later,
choose **Restart Rubylight**. Home reports missing screen access separately from missing input.

Using the same signing certificate for each update lets macOS remember your permissions.

Before leaving the Mac unattended, try a short stream. macOS may ask you to confirm screen access
again. Respond on the Mac. The host cannot answer for you.

## Update or go back

Finish streaming before `brew upgrade --cask --greedy rubylight`. Homebrew can quit the host and end your stream.
Homebrew also keeps **Start at login** when you run `brew reinstall --cask rubylight`.

Choose **Check for updates** from the menu, or open **Settings → This Mac → Updates**. Install now
ends streams. Install when idle waits until streams and apps have stopped. The host checks the
GitHub download and signing certificate, then restarts. Settings and pairings stay in your profile.
To go back, quit Rubylight and replace it with the copy in the **Rubylight Previous** folder beside
the app. Rubylight keeps the previous version only.

If the folder is read-only, download the new image and replace the old app in Finder.
An ad hoc test build has a separate identity and needs a manual install.
Moving to a future Apple Developer ID release changes the identity too. Expect
to grant Screen Recording and Accessibility again on the Mac.

## Remove

With Homebrew, turn off **Start at login**, then run `brew uninstall --cask rubylight` to keep your settings.
Use `brew uninstall --cask --zap rubylight` instead to remove the login item, settings and pairings too.
Move any **Rubylight Previous** folder left by the in-app updater to the Trash separately.

For a disk image install, turn off **Start at login**, choose **Quit Rubylight**, and move Rubylight and any previous copies
to the Trash. If you already deleted the app with login enabled, use **Go → Go to Folder** in Finder
to open `~/Library/LaunchAgents` and remove `io.github.ramazankara.rubylight.plist`.
Remove Rubylight from both permission lists. To erase settings and pairings as well,
use **Go → Go to Folder** in Finder to open `~/Library/Application Support` and remove only the
`Rubylight` folder.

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

**Game only** sends sound from the launched application. A game that plays sound in a separate
helper may be silent. Other apps stay out of the stream even while the game starts or exits.

With a virtual display, choose **Black screen** under **Physical monitor privacy curtain**.
Click a black screen to dismiss it. The windows disappear when the stream or host ends. The
curtain leaves the Mac unlocked. It cannot cover the physical display being captured,
a mirrored copy, or system screens such as the login window. Choose **Require full monitor
coverage** to end the stream if a monitor stays uncovered for three seconds. This also applies
when someone clicks to dismiss the curtain.

## Clipboard and input

Allow clipboard sharing only for trusted devices. macOS can ask for pasteboard access the first
time. For automatic sharing, allow access in System Settings. If access is set to Ask or Deny,
Rubylight skips background reads. A Mac can share plain text, PNG or TIFF images and local files. Images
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
