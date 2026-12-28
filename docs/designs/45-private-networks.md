# Private networks

A paired Nightjar can reach a PC through the player's Tailscale or managed
ZeroTier membership when a direct connection fails. Both apps opt in. The
existing Internet Play capability and device secret gate this transport.
Pair once with Internet Play on. A provider can relay traffic and increase
latency, bandwidth costs and battery use. No OS VPN or default route changes.

The shared traverse crate owns membership and packet I/O. A worker opens one
SDK socket per profile, reports authorization progress and hands off only tunnel
datagrams. Only private local settings can start login or remove a profile.
The host owns one Internet Play service and its existing revocation, per-device
address allocation and connection admission. A new client attempt refreshes
the session nonce over the selected membership even after a PC restart.
No overlay destination enters public rendezvous. LAN and forwarded paths
keep their existing head start. A failed membership leaves them available.
Removing a membership withdraws its routes and stops its worker. Reconnect
and roaming re-run path selection. There are no system changes to journal.

Integration owns the transport, API and packaging. SDK adapters and Nightjar
settings are disjoint. Never hold a profile list lock over SDK calls, file
operations, or tunnel callbacks. Verify cancellation, provider isolation,
restart, stale replies, stock Moonlight, simultaneous devices, and first
picture, loss and latency on direct and relayed paths. Remove profiles before
rollback. Older builds ignore the optional field and never open the SDKs.
