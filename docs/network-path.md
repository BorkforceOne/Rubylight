# Remote connection route

[Rubylight docs](README.md) › [For developers](README.md#for-developers) · [HTTP API](api.md) · [Native API](native-api.md)

Rubylight lets compatible clients check whether their connection is direct, relayed or unknown. [Private networks](internet-play.md#private-networks) joined in the apps need no system VPN or command-line tool. A stream can work even when its route is unknown.

The paired-client HTTPS endpoint `GET /api/network-path` helps a client explain an away-from-home connection. It uses the streaming HTTPS port, not the administration port. The client needs a valid, enabled paired certificate and **View streams** or **Launch apps** permission. HTTP and administration tokens do not grant access. `serverinfo` advertises `NetworkPathVersion=1` only to an authenticated viewer. The host rechecks pairing and permissions after the route lookup before returning its result.

```json
{"version":1,"kind":"direct"}
```

`kind` is `direct`, `relay` (Tailscale DERP), `peer_relay`, or `unknown`. Calls share a five-second cache. Busy requests and requests from a different peer while the cache is fresh return `unknown`. Responses carry `Cache-Control: no-store`.

- **In-app connection.** For a tunnel over a private network, Rubylight asks the embedded provider about the tunnel peer. Tailscale can identify the route. ZeroTier returns `unknown` because its assigned IP does not reliably identify the peer. Neither case invokes the installed CLI.
- **Other connections.** On Windows, Rubylight checks the connection's source IP against the installed Tailscale service. It runs `Program Files/Tailscale/tailscale.exe status --json` on demand with a three-second timeout and a 1 MiB output limit. A missing or nonstandard installation, a stopped backend or malformed status gives `unknown`.

Both Tailscale checks require an active peer with an exact Tailscale IP match. Peer relay takes priority, then an active direct address, then DERP. Idle or subnet-routed peers give `unknown`. The endpoint discloses no names, addresses, device IDs, keys or other peers. It neither configures the VPN nor sends probes to change its route.

The route alone cannot establish reachability or latency. Pair locally first, verify the stored host certificate over HTTPS after moving to another network, and separate HTTPS response time from streaming UDP loss and input-to-screen latency. Remote Wake-on-LAN still needs suitable home-network support.

Unit tests use bounded JSON fixtures and mocked endpoint requests; they do not invoke Tailscale or start a stream.

[Documentation](README.md) · [HTTP API](api.md) · [Getting started](getting-started.md)
