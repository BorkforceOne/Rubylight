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

## Membership lifecycle

Check authorization and assigned IPv4 addresses away from the packet workers.
A confirmed loss, readdressing or socket failure withdraws the endpoint, closes
its tunnels, and invalidates the process-local addresses before a new bind.
The profile retries until removed. Tailscale control-plane interruption alone
does not invalidate a working binding. Active removal sends an authenticated
retry hint before teardown. Explicit device revocation and normal disconnects
still terminate the attempt.

Offline verification covers a local two-node tsnet test control, isolated
libzt lifecycle, and a packet-queue test with real paired host and client
tunnels. The latter covers two overlapping memberships, a stale host session,
lost punches, device revocation, one-sided timeout, removal and native recovery.
For release, validate the actual installed SDKs, source and signed artifact
inventories on each target. Live enrollment requires authorized test accounts
or disposable isolated controllers. Measure first picture, loss, input delay
and reconnect separately on native, direct-provider and relayed paths.
