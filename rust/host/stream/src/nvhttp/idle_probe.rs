//! A paired, short UDP check. Each burst needs a fresh pull from the HTTPS peer.
//! Losing the HTTP response, input or launch therefore stops further bursts.
use super::*;
use rubylight_native_api::measurement::*;
use tokio::{io::AsyncWriteExt, net::UdpSocket, time::timeout};

pub(super) async fn reply(h: Shared, connection: Connection, token: &str) -> Response {
    let client = match authenticated(&h, &connection, 0) {
        Ok(c) => c,
        Err(_) => return StatusCode::UNAUTHORIZED.into_response(),
    };
    if token.len() != TOKEN || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let deadline = Instant::now() + Duration::from_millis(LIMIT_MS);
    if let Some(r) = super::probe::probe_refused_async(
        &h,
        |h| &h.idle_probes,
        client,
        (BURSTS * PACKETS * BYTES) as u32,
    )
    .await
    {
        return r;
    }
    let Ok(socket) = UdpSocket::bind((connection.local.ip().to_canonical(), 0)).await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Ok(local) = socket.local_addr() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let (mut writer, reader) = tokio::io::duplex(16);
    let peer = connection.peer.ip().to_canonical();
    let token = token.to_owned();
    tokio::spawn(async move {
        let send = async {
            let mut request = [0; TOKEN + 2];
            let mut packet = [0; BYTES];
            packet[..TOKEN].copy_from_slice(token.as_bytes());
            for group in 0..BURSTS {
                let (size, from) = socket.recv_from(&mut request).await.ok()?;
                if size != TOKEN + 1
                    || from.ip().to_canonical() != peer
                    || request[..TOKEN] != *token.as_bytes()
                    || request[TOKEN] != group as u8
                {
                    return None;
                }
                packet[TOKEN] = group as u8;
                for seq in 0..PACKETS {
                    if Instant::now() >= deadline
                        || !h
                            .sessions
                            .try_lock()
                            .is_ok_and(|s| !super::probe::streaming(&s))
                    {
                        return None;
                    }
                    packet[TOKEN + 1] = seq as u8;
                    socket.send_to(&packet, from).await.ok()?;
                }
            }
            writer.write_all(b"ok").await.ok()
        };
        let _ = timeout(deadline.saturating_duration_since(Instant::now()), send).await;
    });
    (
        [
            (header::CACHE_CONTROL, "no-store".to_string()),
            (
                header::HeaderName::from_static("x-pyrowave-udp-port"),
                local.port().to_string(),
            ),
        ],
        axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(reader)),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::test_support::Fixture;
    const ID: &str = "0123456789abcdef0123456789abcdef";

    #[tokio::test]
    async fn idle_probe_requires_pairing_refuses_other_streams_and_limits_retries() {
        let f = Fixture::new();
        assert_eq!(
            reply(f.host.clone(), f.connection(false), ID)
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let mut other = f.client(u32::MAX);
        other.uuid = "another".into();
        let session = f.session(other, Role::Stream);
        assert_eq!(
            reply(f.host.clone(), f.connection(true), ID).await.status(),
            StatusCode::CONFLICT
        );
        f.host
            .sessions
            .lock()
            .unwrap()
            .active
            .remove(&session.launch.id);
        assert_eq!(
            reply(f.host.clone(), f.connection(true), ID).await.status(),
            StatusCode::OK
        );
        assert_eq!(
            reply(f.host.clone(), f.connection(true), ID).await.status(),
            StatusCode::TOO_MANY_REQUESTS
        );
    }

    #[tokio::test]
    async fn idle_probe_stops_at_launch_and_needs_a_pull_for_each_burst() {
        let f = Fixture::new();
        let client = f.client(u32::MAX);
        let response = reply(f.host.clone(), f.connection(true), ID).await;
        let port = response.headers()["x-pyrowave-udp-port"]
            .to_str()
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.connect(("127.0.0.1", port)).await.unwrap();
        let mut pull = ID.as_bytes().to_vec();
        pull.push(0);
        socket.send(&pull).await.unwrap();
        let mut data = [0; BYTES + 1];
        for _ in 0..PACKETS {
            assert_eq!(
                timeout(Duration::from_millis(500), socket.recv(&mut data))
                    .await
                    .unwrap()
                    .unwrap(),
                BYTES
            );
        }
        let _session = f.session(client, Role::Stream);
        pull[TOKEN] = 1;
        socket.send(&pull).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), 16)
            .await
            .unwrap();
        assert!(body.is_empty());
        assert!(socket.try_recv(&mut data).is_err());
    }
}
