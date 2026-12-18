# Workstation Mode

[Rubylight docs](README.md) › [Everyday use](README.md#everyday-use) · [Getting started](getting-started.md) · [Configuration](configuration.md) · [Troubleshooting](troubleshooting.md)

Workstation Mode lets a paired Nightjar device or an approved browser session stream isolated Windows desktop applications over dedicated mutual TLS 1.3 (`rubylight-work/1`) while someone else uses or plays at the PC. It runs inside a verified Windows child session instead of sharing the local console desktop.

**On this page:** [Prerequisites](#prerequisites) · [Guided setup in the console](#guided-setup-in-the-console) · [Manage access and sessions](#manage-access-and-sessions) · [Browser access (`/work/`)](#browser-access-work) · [Current Windows 8.0 scope](#current-windows-80-scope) · [FAQ](#faq)

## Prerequisites

Rubylight checks every requirement locally before opening the Workstation listener:

- **Windows edition:** verified **Windows Pro** or **Windows Enterprise**. Home editions are not supported.
- **Installed service and local sign-in:** Rubylight must run as the installed Windows service (`SYSTEM`) while a user is signed in to the local console session. The unelevated portable host does not start Workstation Mode.
- **Windows child sessions:** child sessions must be enabled before local sign-in, with no leftover child session active.
- **Loopback RDP listener:** Windows Remote Desktop must own the loopback RDP listener.
- **Clipboard history and roaming off:** both **Clipboard history** and **Sync across your devices** must stay off under **Windows Settings → System → Clipboard** for isolated clipboard access.
- **Dedicated free TCP port:** choose an unused port outside Rubylight's streaming range (`47984–48010` by default). The guided setup defaults to **`55421`**.

Before opening the listener, Rubylight unwinds its recovery journal, opens an empty child session to verify the private display, encoder, input, audio, clipboard and device routes, then signs that child session out and confirms cleanup. If any check fails, Workstation stays off and **Workstations** in the console explains what needs attention.

## Guided setup in the console

Workstation Mode is off by default and configured directly from the local Rubylight web console (`https://localhost:47990`):

1. Open **Workstations** in the console navigation.
2. Review **Readiness and isolation checks**. Where Windows permits a safe fix, select **Repair** to review the exact change and apply it without touching unrelated system settings, then select **Refresh**.
3. Open **Setup**, enable Workstation Mode, and confirm or adjust:
   - **Port:** dedicated TCP port for the `rubylight-work/1` mutual TLS 1.3 listener (default `55421`).
   - **Approved applications:** add up to **32** local Windows executables (`.exe`) that Workstation sessions may launch. Paired devices can only launch or close apps from this local allowlist.
   - **Shared folders (optional):** add up to **32** local folders (read-only or read/write; drive roots are blocked) for verified file browsing and transfers.
   - **Audio playback and presentation options:** opt in to isolated audio playback (requires verified non-default virtual speakers) and optional **Full desktop** presentation inside the child session.
4. Select **Save setup**. Rubylight validates the paths, ACLs and port, saves the configuration atomically, and **hot-starts Workstation Mode immediately without restarting the Rubylight service**.

Shared-folder edits apply live while a workstation is running with an incremented policy revision. Port, application-list or capability changes wait until the workstation is idle so active work is never interrupted.

## Manage access and sessions

Open **Workstations** in the console to manage device grants, inspect live sessions and viewers, review workstation-scoped processes, set idle policies, and pick a resource profile (**Balanced**, **Protect local gaming**, **Workstation priority**, or **Custom**).

- **No access by default:** every device starts with **no** Workstation access, including existing paired devices, the first paired device, devices with **Everything**, and devices with **Host control**.
- **Explicit per-device grants:** select **Edit access** for a device and grant only the rights it should hold: **View**, **Control**, **Terminal** (limited-user shell inside the child session), **Clipboard read / write**, **Files read / write**, **Audio playback**, **Notifications**, **Internet (WAN) access**, and **Local approval**.
- **Multi-app and optional Full desktop:** launch, switch, and close multiple approved applications concurrently across independent windows on Nightjar Desktop and Android. Switching from app windows to **Full desktop** inside the child session requires explicit viewer consent whenever viewers are attached (either disconnect them or reauthorize the exact live audience).
- **Pinned input:** keyboard, pointer and native scroll wheel input target only approved workstation surfaces. On Nightjar Desktop, **`Ctrl+Alt+Shift+R`** always releases input locally.
- **Full clipboard and resumable files:** with matching grants, copy and paste UTF-16 text (up to 1 MiB), images (up to 32 MiB), and clipboard file offers bidirectionally, or browse, download and upload files inside shared folders with SHA-256 verification and resumable transfers after disconnects.
- **Display sizing and orientation:** resize, scale (`100–500%` DPI), or rotate (`0°`, `90°`, `180°`, `270°`) the child session display directly from Nightjar Desktop, Android, or `/work/`.
- **Detach, resume, handoff and emergency disconnect:** detach while leaving apps running in the background, resume across generations without relaunching, move control with **Continue here**, or use **Emergency disconnect** to cut off every active stream immediately without deleting saved permissions. Revoking a device's rights cuts off its active session immediately.

## Browser access (`/work/`)

Workstation Mode can also be opened in a browser over an isolated WebRTC session at:

```text
https://<PC address>:47991/work/
```

`/work/` runs on the separate public/guest HTTPS listener (default TCP port `47991`, i.e. base port + 2), never on the admin console port (the console port returns `404` for `/work/`). It is isolated from the console, `/play/`, and `/guest/`: admin console cookies and gaming invite links cannot open it.

- Authorization uses single-use expiring invite codes via `/work/auth` and signaling via `/work/signal` (`rubylight.work.v1`).
- Supports scoped viewer and locally approved controller sessions with live video, isolated Opus audio playback, keyboard/pointer/scroll input, bidirectional text/image clipboard and file offers, shared-folder browsing and SHA-256 verified file transfer, single-panel display sizing, explicit viewer consent on Full desktop switches, and instant WebSocket cutoff on revocation.
- Open `/work/` over HTTPS so granted clipboard features run in a browser secure context.

## Current Windows 8.0 scope

Rubylight enforces strict session isolation and refuses capabilities that cannot yet be guaranteed without leaking to the local console:

- **Single virtual monitor:** the child session supports one virtual monitor with live resolution, DPI scale (`100–500%`) and orientation changes. Multi-monitor child layouts (`>1` panel) are refused honestly on Windows 8.0.
- **Microphone input:** remote microphone routing into the child session stays off on Windows 8.0 until a session-isolated microphone path is verified.
- **Native pen pressure/tilt:** basic pointer and scroll input work across all approved surfaces; native Windows pen injection stays disabled on the host unless child-session isolation without console leakage is verified.
- **Security keys (WebAuthn / FIDO2):** host-side security key forwarding stays off until verified with a physically connected key.

## FAQ

**Does Workstation Mode show my local desktop?**
No. It streams approved applications (or, when explicitly enabled and confirmed, the isolated child desktop) inside the verified Windows child session while someone else uses or plays on the local desktop. The ordinary **Desktop** entry under **Games** shares the current Windows session.

**Do I need to edit a JSON file or restart the service to turn it on?**
No. Configure Workstation Mode directly under **Workstations → Setup** in the Rubylight web console. Saving applies atomically and starts the Workstation listener without restarting the service.

**Why do isolation checks fail?**
Confirm you are on Windows Pro or Enterprise, running the installed Rubylight service (not portable), signed in locally with Windows child sessions enabled before sign-in, with no leftover child session, Windows Remote Desktop owning the loopback RDP listener, and both Windows clipboard history and roaming disabled. Use the guided **Repair** actions in **Workstations** where offered, then **Refresh**.

**Does background gaming use Workstation Mode?**
Workstation is the default background game mode. If Windows isolation checks fail (or isolated game audio and controllers remain unverified), the game stays closed rather than sharing the console desktop. For supported controller-only games, you can explicitly choose the **Co-op helper** in the game's settings ([background streams](nucleus-coop.md#background-streams)).
