# Controllers and input

[Rubylight docs](README.md) › [Controllers](README.md#controllers) · [Controllers reference](configuration.md#controllers) · [Troubleshooting](troubleshooting.md#a-controller-or-other-input-does-nothing)

Controllers, keyboards, mice, touch and pens on the device reach games on the PC as if they were plugged in there. The installer sets up Rubylight's own first-party virtual gamepad driver built from source, so a controller works without third-party driver downloads.

## Controller types

**Virtual controller type** (**Settings → Sound & controls → Controllers**) decides which controller games see. **Automatic**, the default, matches each device's own controller:

| The device has | Games see |
| --- | --- |
| A PlayStation controller | A DualSense, with motion, touchpad, lightbar and adaptive triggers |
| A Switch 2 Pro Controller, with the USB driver installed | A Switch 2 Pro Controller |
| Another Nintendo controller | A Switch Pro Controller |
| Any other controller | An Xbox Series controller, or a DualSense when the device has motion sensors or a touchpad (a Steam Deck, for example) |

Change it when a game or a tool needs something else:

- **A game ignores the controller, or the camera drifts.** Some games read the controller's name. Give that game **DualSense with waveform haptics (USB/IP)** or **Xbox Series** on its page in **Games** (**Video and input**), not every controller.
- **More than four players.** Windows shows most games only four Xbox controllers. From the fifth on, Rubylight plugs in a DualShock 4 instead, which many games also read, and tells you. To keep Xbox controllers, choose **Xbox Series** for the device or the game ([Controllers](configuration.md#controllers)).
- **Steam Input should see a Steam Controller**, with both trackpads, back grips, 250 Hz gyro polling and motion: choose **Steam Controller**.
- **reWASD or another tool sees no controller.** These look only for USB controllers. Choose **Xbox 360 (ViGEmBus)** or **DualShock 4 (ViGEmBus)** after installing ViGEmBus yourself. ViGEmBus no longer gets updates, and the Xbox 360 pad has no motion or touchpad, so choose these only for such a tool ([reWASD or another tool doesn't see the virtual controller](troubleshooting.md#rewasd-or-another-tool-doesnt-see-the-virtual-controller)).
- **An Xbox controller stops when another window is in front.** Give that game or device **Xbox 360 (works without focus)**. Every open XInput game on the PC then receives its input, so don't choose it for everything ([Controllers](configuration.md#controllers)).

A device can have its own type under **Devices**, and a game under **Games** ([Controllers](configuration.md#controllers)).

## DualSense haptics, speaker and microphone, Steam Deck trackpads

With the installer's optional **Steam Deck and DualSense USB audio and haptics** driver, a DualSense on the device gets the game's waveform haptics, its speaker, headset jack and microphone, and a Steam Deck appears to Steam as a real Steam Deck controller with trackpads, gyro and back grips. It needs a client that sends them, such as Nightjar ([DualSense USB audio and haptics](dualsense-haptics.md)). Clients that send a PlayStation controller's speaker sound in Nonary's format, such as Nonary's Moonlight, get the game's controller speaker sound over the same driver; each controller gets one of the two speaker formats, never both.

**Host audio-to-haptics** (off by default) lets a DualSense feel the game's bass and impacts when the game sends no vibration. It is a matter of taste: turn it on and adjust its strength while you play.

## Motion for emulators

**Emulator motion server (DSU)** (off by default) lets Cemu, Dolphin, Citra and other emulators read each streamed controller's gyroscope and accelerometer. Turn it on only when you use such an emulator ([Motion server for emulators](configuration.md#motion-server-for-emulators-dsu)).

## Remap a button

On Nightjar desktop, open **Settings → Controller → Button remapping** and choose your controller. On the picture, select the button you press, then the button the game should receive. Select a stick for its click or either axis. For triggers, choose the trigger in the game first and then the physical trigger. Open **Controller test** to check the result.

For one game, open its page and choose **Stream settings → Controller**. **Use default** removes your change for that control.

## The Couch menu

In Moonlight, hold **L3+R3**, press **Ctrl+Alt+Backspace** or hold the top-left corner of the screen to open the [Couch menu](configuration.md#couch-menu). Choose **Back to game** to return, or choose a [session action](configuration.md#session-actions) to leave or quit.

In Nightjar, the Control Center keeps common actions on the first page. **More** opens the other controls, including **PC → Couch menu**. The wheel provides shortcuts into the Control Center.

## Keyboard, mouse, touch and pen

- **Keyboard.** With Rubylight's input driver installed, keys arrive from a virtual keyboard, which Windows and games read like a real one. To swap individual keys, open [Key remapping](configuration.md#keyboard-touch-pen-and-cursor) in the console. Keys map with the layout the device reports. On a phone or tablet, the device's keyboard opens when a text field on the PC gets the focus.
- **Numeric keypad.** On a PC without a mouse, Rubylight does not turn on Windows' Mouse Keys while a stream uses the virtual keyboard, so the keypad types instead of moving the pointer. If you turned Mouse Keys on yourself, they stay on ([The numeric keypad moves the pointer](troubleshooting.md#the-numeric-keypad-moves-the-pointer)).
- **Mouse.** The input driver also provides a virtual mouse that games and anti-cheat read like a real one. Without it, Rubylight uses the optional USB driver if installed, or else Windows' input injection, which some games ignore ([Virtual mouse and touchpad](virtual-mouse.md)).
- **Touchpad.** A tablet's or laptop's touchpad in Nightjar becomes a Windows precision touchpad, so two-finger scroll and three- and four-finger gestures work. On a Mac, **Native touchpad gestures → Exclusive** asks macOS to send supported swipes only to the PC while the stream has focus and captures the mouse. Opening the stream menu, releasing the mouse or switching windows gives swipes back to macOS. Some gestures stay reserved by macOS. Nightjar leaves your system preferences unchanged.
- **Touch and pen** reach Windows as touch and pen. **Touch input mode** can turn touches into a mouse or a trackpad instead.
- **Cursor.** A device that draws the cursor itself moves the pointer at its display's native refresh rate without waiting for a video round trip. This works on Rubylight's virtual display driver (`idd-push`, including `capture = auto` on virtual displays) with hardware cursor separation as well as Desktop Duplication, sending cursor shapes (`0x5540`/`0x5541`) and live normalized positions (`0x5542`) across Nightjar Desktop (including Captured mouse mode), Nightjar Android and WebRTC browsers. When RTX HDR or RTX Video runs on a virtual display, the cursor separates before enhancement so it stays crisp and bright. With other capture methods or an older virtual display driver, the OS cursor stays in the video.

See [Keyboard, touch, pen and cursor](configuration.md#keyboard-touch-pen-and-cursor).

## Microphone and USB devices

- **Microphone.** Turn on the microphone in the client; the PC hears it through the Steam Streaming Microphone. Nightjar can also be the PC's microphone with no stream running ([Microphone](microphone.md)).
- **USB devices.** A USB device plugged into the device, such as a flash drive, a USB gamepad or a dongle, can appear on the PC during a stream, with the USB driver installed, **USB forwarding** on and the device's permission. Nightjar for Windows, Linux and Android forwards them ([USB forwarding](usb-forwarding.md)).
- **Controller settings in Nightjar.** Nightjar's own controller settings (sticks, triggers, motion, vibration, buttons and on-screen controls, with an on-screen layout per controller) are on its Settings page **Controller** ([Nightjar controls](../client/docs/controls.md)).
- **Steam Deck with MoonDeck.** MoonDeck starts Steam games on the PC from a Steam Deck's Game Mode ([MoonDeck](configuration.md#moondeck)).
