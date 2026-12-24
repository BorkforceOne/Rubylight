# Linux host computer use

Computer use is off by default. To allow it on your **ordinary signed-in desktop**, set
`mcp_computer_use_enabled = true` and `mcp_spectator_virtual_display = false` in the host
settings. Keep `mcp_require_session_approval = true` and approve each request in the host
console. Linux cannot verify an isolated spectator display. Leaving that option on
prevents control instead of exposing your desktop.

Use an active, unlocked graphical login managed by logind. The host needs read access to
the PC's physical keyboards, pointing devices and touch screens through evdev. Physical
input or input from a streaming client takes priority. Press **Ctrl+Alt+Esc** to stop
control immediately, or use your configured panic shortcut. Loss of input monitoring
revokes control.

- Mouse and keyboard control use uinput or the compositor's virtual input protocols.
- Screenshots require direct access to the selected Wayland output through a supported
  screen-copy protocol, Mutter or KWin. The host never opens a portal chooser for MCP.
- Clipboard access needs Wayland data control. Desktops without it, including GNOME,
  can still offer other operations.
- A headless gamescope session does not allow access to the signed-in desktop.

See [MCP computer use](mcp-computer-use.md) for the local socket, approval flow and
developer diagnostics.
