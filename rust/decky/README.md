# Rubylight in Quick Access

Manage the Linux **host** from Decky Loader in Gaming Mode. Use the panel on the PC that runs the games. The optional [Nightjar plugin](../../client/decky/README.md) runs on the receiving device.

## Set up

1. In Desktop Mode, [install the Rubylight Linux host](https://github.com/RamazanKara/Rubylight/blob/main/docs/linux-install.md). Open Rubylight once and set your console username and password. The usual address on this PC is <https://localhost:47990>.
2. Install [Decky Loader](https://decky.xyz/). Turn on **Developer mode** in Decky's settings. When the [latest release](https://github.com/RamazanKara/Rubylight/releases/latest) includes [rubylight-decky.zip](https://github.com/RamazanKara/Rubylight/releases/latest/download/rubylight-decky.zip), copy its link into **Developer → Install Plugin from URL**. You can also build the ZIP below and select **Install Plugin from ZIP File**.
3. In Gaming Mode open **Quick Access → Decky → Rubylight**. Start the host if needed. Sign in with the local console account for streams, paired devices and pairing. Use **Sign out** before sharing the PC.

The service runs as the signed-in user. Start, stop and restart affect only `rubylight.service` in that user's systemd session. Stopping or restarting ends every stream. **Disconnect viewer** ends that viewer's streams, including their second screen, and keeps the pairing. It does not ask the host to quit the game.

## Pair from the couch

- **PIN** — Add the displayed address on your client. Check the request name and source address, especially for an internet request. Enter the four digits shown on that device and press **Approve pairing**. Check the client for completion. Never approve an unexpected request.
- **QR** — Press **Show pairing QR code**, choose the matching address and scan with Nightjar. Anyone who can see the code can use it. Hiding it clears the panel, but the host keeps the invitation valid until used or expired. Private network addresses that the host omits from QR codes remain available for manual entry.
- Rubylight's normal defaults apply. The first device gets full access and subsequent devices get view-only access. Review permissions in **Devices** in the console.

## If the panel cannot connect

Check `systemctl --user status rubylight.service` and `journalctl --user -u rubylight.service -b` in Desktop Mode. A foreground host can answer the console without a running service. The panel cannot start or stop that process. If the optional pre-login target is enabled it can start a fresh service after a stop.

The host and Decky need to use the same user profile, normally `~/.config/rubylight` under `$XDG_CONFIG_HOME` (default `~/.config`). The plugin reads the running host's base port from `port.conf`, falling back to `sunshine.conf` if that file is absent. It uses the next port for HTTPS on `127.0.0.1`. The console must listen on IPv4 loopback. Only `credentials/console-root.pem` from that profile is trusted. If verification fails, check the installed host and profile.

## Permissions

**Keep Steam's browser debug console private.** Decky Loader's `wsrouter.ts` logs plugin IPC arguments there. Those arguments can include your console password and pairing PIN even though the fields are masked. Avoid sharing debug output or recording that console during sign-in or pairing.

The plugin runs as your normal user. Its Python backend uses the standard library, the regular console login and CSRF checks. It does not save passwords or log credentials. Pairing requires a signed-in session. API tokens cannot approve pairing.

The backend holds access and CSRF tokens in memory across temporary connection failures and discards the refresh token. It forgets the session on sign-out, unload or an unauthorized response from the host. Sign in again after expiry. Only the visible panel polls status. Closing it clears input fields and QR codes while the backend session can remain active.

## Build and test

In a [Rubylight checkout](https://github.com/RamazanKara/Rubylight), use Node.js 22.18+ or 23.6+, npm and Python 3.11+. Tests use the OpenSSL command to create temporary certificates for a stand-in HTTPS host and simulate the systemd user unit.

```sh
cd rust/decky
npm ci --ignore-scripts
npm test
npm run preview
npm run test:preview  # Chrome, or set CHROME_BIN to your Chromium executable
npm run package
```

Open `out/preview.html` in a browser to try the built panel against sample data. Use made-up credentials. The preview code cannot pair a device. The installable file is `out/rubylight-decky.zip`. The packager fixes entry order, timestamps and permissions.

[RamazanKara's Rubylight](https://github.com/RamazanKara/Rubylight) (formerly Butterpollo) is [GPL-3.0-only](../../LICENSE). See [NOTICE](../../NOTICE) and [third-party credits](../THIRD_PARTY.md). The ZIP includes `LICENSE` and `THIRD_PARTY_LICENSES.txt`.
