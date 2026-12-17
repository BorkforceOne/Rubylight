# Workstation Mode

[Rubylight docs](README.md) › [Everyday use](README.md#everyday-use) · [Getting started](getting-started.md) · [Configuration](configuration.md) · [Troubleshooting](troubleshooting.md)

Workstation Mode lets a paired device or an approved browser session stream isolated Windows desktop applications over dedicated mutual TLS 1.3 (`rubylight-work/1`) while someone else uses or plays at the PC. It runs in a verified Windows child session instead of sharing the local console desktop.

**On this page:** [Prerequisites](#prerequisites) · [Configure `workstation-windows.json`](#configure-workstation-windowsjson) · [Manage access in the console](#manage-access-in-the-console) · [Browser access (`/work/`)](#browser-access-work) · [FAQ](#faq)

## Prerequisites

Rubylight verifies every requirement locally on startup before opening the Workstation listener:

- **Windows edition:** verified **Windows Pro** or **Windows Enterprise**. Home editions are not supported.
- **Installed service and local sign-in:** Rubylight must run as the installed Windows service (`SYSTEM`) while a user is signed in to the local console session. The unelevated portable host does not start Workstation Mode.
- **Windows child sessions:** enable Windows child sessions before signing in, close any existing child session, and sign in at the PC.
- **Loopback RDP listener:** Windows Remote Desktop must own the loopback RDP listener.
- **Clipboard history and roaming off:** turn off both **Clipboard history** and **Sync across your devices** under **Windows Settings → System → Clipboard**. Rubylight monitors both settings and requires them to stay disabled for isolated clipboard access.
- **Dedicated free TCP port:** choose an unused port for the `rubylight-work/1` listener outside Rubylight's main streaming port range (for example `55421`).

On startup, Rubylight unwinds its recovery journal, opens an empty child session to probe the private display, encoder, input, audio, clipboard and device routes, then signs that child session out and confirms cleanup before binding the listener. If any check fails, Workstation stays off and **Workstations** in the console reports the reason.

## Configure `workstation-windows.json`

Workstation Mode is off by default and provisioned strictly locally. Create `workstation-windows.json` in the installed host's configuration directory:

```text
%PROGRAMDATA%\Butterpollo\config\workstation-windows.json
```

Example:

```json
{
  "enabled": true,
  "port": 55421,
  "playback": false,
  "applications": [
    {
      "id": 1,
      "path": "C:\\Program Files\\ExampleApp\\ExampleApp.exe"
    }
  ]
}
```

Restart the Rubylight service after creating or editing the file. If the file changes while the startup check is running, Workstation stays off until the next restart.

| Field | Type | Required | Description |
| --- | --- | --- | --- |
| `enabled` | boolean | Yes | Set to `true` to run the startup check and enable Workstation Mode. `false` (or a missing file) keeps it off. |
| `port` | integer (`1`–`65535`) | Yes | Dedicated nonzero TCP port for the `rubylight-work/1` mutual TLS 1.3 listener, bound to the host's configured bind address. |
| `playback` | boolean | No | Enables isolated audio playback in the child session. Defaults to `false`. Requires independently verified non-default virtual speakers. |
| `applications` | array | Yes | Non-empty ordered list of up to **32** approved applications. **Only the first application starts on admission.** |
| `applications[].id` | integer (`>= 1`) | Yes | Unique, nonzero application identifier. |
| `applications[].path` | string | Yes | Absolute local path to an executable on the host, pinned at startup. Escape backslashes (`\\`) in JSON. |

Validation rules enforced on startup:

- **Maximum file size:** 16,384 bytes (16 KiB).
- **Strict schema:** unknown fields are rejected anywhere in the file.
- **No duplicate or zero IDs:** every `applications[].id` must be nonzero and unique.

## Manage access in the console

Open **Workstations** in the Rubylight console to inspect readiness and isolation checks, review active sessions and activity, and configure per-device grants.

- **No access by default:** every device starts with **no** Workstation access, including existing paired devices, the first paired device, devices with **Everything** and devices with **Host control**.
- **Explicit per-device grants:** select **Edit access** for a device and choose only the rights it should have (such as viewing, input and clipboard), then save.
- **Pinned input and clipboard:** active sessions use pinned keyboard and pointer input and gated bidirectional clipboard. On Nightjar Desktop, `Ctrl+Alt+Shift+R` always releases input locally.
- **Detach, resume and emergency disconnect:** sessions support detaching and resuming across generations, as well as immediate emergency disconnect. Revoking a device's rights cuts off its active session immediately.
- **Security keys (WebAuthn):** session-isolated security key forwarding stays **off on the host** until physical-key isolation is verified.

## Browser access (`/work/`)

Workstation Mode can also be opened in a browser over an isolated WebRTC bundle at:

```text
https://<PC address>:47991/work/
```

`/work/` runs on the separate public/guest HTTPS listener (default TCP port `47991`, i.e. base port + 2), not on the admin console port (the console port returns `404` for `/work/`). It is isolated from the console, `/play/` and `/guest/`: admin console cookies and gaming invite links cannot open it.

- Authorization uses `/work/auth` and signaling uses `/work/signal` (`rubylight.work.v1`).
- Supports scoped view and control with immediate revocation cutoff.
- Open `/work/` over HTTPS so granted clipboard or microphone features run in a browser secure context.

## FAQ

**Does Workstation Mode show my local desktop?**
No. It streams only approved applications inside the verified Windows child session. The ordinary **Desktop** entry shares the current Windows session.

**Why didn't every app in `applications` launch when I connected?**
Only the first entry in `applications` starts automatically on admission; additional entries remain pre-approved.

**Why was my `workstation-windows.json` rejected?**
Check that the file is 16 KiB or smaller, has no extra/unknown JSON fields, sets a nonzero free `port`, lists between 1 and 32 applications with unique nonzero `id` values, and uses valid absolute local executable paths with escaped backslashes (`\\`).

**Why do isolation checks fail on startup?**
Confirm you are on Windows Pro or Enterprise, running the installed Rubylight service (not portable), signed in locally with Windows child sessions enabled before sign-in, with no leftover child session, Windows Remote Desktop owning the loopback RDP listener, and both clipboard history and clipboard roaming disabled. Then restart Rubylight.

**Does background gaming use Workstation Mode?**
Workstation is the default background game mode. If Windows isolation checks fail (or isolated game audio and controllers remain unverified), the game stays closed rather than sharing the console desktop. For supported controller-only games, you can explicitly choose the **Co-op helper** in the game's settings ([background streams](nucleus-coop.md#background-streams)).

**Can I forward a hardware security key (WebAuthn / FIDO2)?**
Not yet. Host-side security key capability remains disabled until physical-key isolation is verified.
