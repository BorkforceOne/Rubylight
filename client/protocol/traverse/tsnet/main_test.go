// SPDX-License-Identifier: GPL-3.0-only
package main

import (
	"encoding/binary"
	"net/http/httptest"
	"runtime/cgo"
	"testing"
	"time"

	"tailscale.com/ipn/ipnstate"
	"tailscale.com/tstest/integration"
	"tailscale.com/tstest/integration/testcontrol"
	"tailscale.com/types/logger"
)

func TestURLs(t *testing.T) {
	for _, s := range []string{"http://example.org", "https://", "https://user@example.org", "file:///tmp/login"} {
		if validURL(s) {
			t.Errorf("accepted %q", s)
		}
	}
	if !validURL("https://example.org:8443/path") {
		t.Fatal("custom controller rejected")
	}
}

func TestPath(t *testing.T) {
	p := &ipnstate.PeerStatus{Relay: "home"}
	if peerPath(p) != 0 {
		t.Fatal("idle is not relayed")
	}
	p.Active = true
	if peerPath(p) != 3 {
		t.Fatal("missing DERP")
	}
	p.PeerRelay = "peer"
	if peerPath(p) != 2 {
		t.Fatal("missing peer relay")
	}
	p.CurAddr = "direct"
	if peerPath(p) != 2 {
		t.Fatal("peer relay takes precedence over a recorded address")
	}
	p.PeerRelay = ""
	if peerPath(p) != 1 {
		t.Fatal("missing direct")
	}
}

func TestOverlay(t *testing.T) {
	for _, key := range []string{"TS_AUTHKEY", "TS_AUTH_KEY", "TS_CLIENT_SECRET", "TS_CLIENT_ID", "TS_ID_TOKEN", "TSNET_FORCE_LOGIN"} {
		t.Setenv(key, "")
	}
	control := &testcontrol.Server{
		DERPMap:     integration.RunDERPAndSTUN(t, logger.Discard, "127.0.0.1"),
		RequireAuth: true,
		Logf:        logger.Discard,
	}
	control.HTTPTestServer = httptest.NewUnstartedServer(control)
	control.HTTPTestServer.Start()
	defer control.HTTPTestServer.Close()
	type endpoint struct {
		id   uintptr
		ip   uint32
		port uint16
	}
	open := func(dir string, port uint16, newProfile bool) endpoint {
		t.Helper()
		n, err := start(dir, control.HTTPTestServer.URL)
		if err != nil {
			t.Fatal(err)
		}
		loggedIn := false
		for until := time.Now().Add(15 * time.Second); time.Now().Before(until); time.Sleep(50 * time.Millisecond) {
			addr, auth, code := n.poll(port, false)
			if code < 0 {
				n.close()
				t.Fatalf("poll returned %d", code)
			}
			if auth != "" && !loggedIn {
				if !control.CompleteAuth(auth) {
					n.close()
					t.Fatal("login URL unrecognized")
				}
				loggedIn = true
			}
			if code == 1 {
				if loggedIn != newProfile || addr.Port() == 0 || port != 0 && addr.Port() != port {
					n.close()
					t.Fatal("incorrect login or UDP binding")
				}
				return endpoint{uintptr(cgo.NewHandle(n)), binary.BigEndian.Uint32(addr.Addr().AsSlice()), addr.Port()}
			}
		}
		n.close()
		t.Fatal("startup timeout")
		return endpoint{}
	}
	dir := t.TempDir()
	first := open(dir, 12345, true)
	rlts_close(first.id)
	host := open(dir, 12345, false)
	defer rlts_close(host.id)
	client := open(t.TempDir(), 0, true)
	defer rlts_close(client.id)
	if host.ip != first.ip || host.ip == client.ip {
		t.Fatal("profile isolation or persistence failed")
	}

	var ip uint32
	var port uint16
	var buf [16]byte
	read := func(to endpoint) int32 {
		return rlts_recv(to.id, &buf[0], int32(len(buf)), &ip, &port)
	}
	if read(host) != -2 {
		t.Fatal("expected read timeout")
	}
	exchange := func(from, to endpoint) {
		t.Helper()
		data := []byte("hello")
		for until := time.Now().Add(10 * time.Second); time.Now().Before(until); {
			if rlts_send(from.id, &data[0], int32(len(data)), to.ip, to.port) != int32(len(data)) {
				t.Fatal("send failed")
			}
			n := read(to)
			if n == -2 {
				continue
			}
			if n != int32(len(data)) || string(buf[:n]) != string(data) || ip != from.ip || port != from.port {
				t.Fatal("wrong payload or source")
			}
			return
		}
		t.Fatal("datagram timeout")
	}
	exchange(client, host)
	exchange(host, client)
}
