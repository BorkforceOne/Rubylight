//! The packet pace a device's Wi-Fi link carried, for its next stream over the same network.
//!
//! Kept with the device's pairing, read when a stream starts and written when it ends, never
//! while packets are sent. A wrong value costs nothing: the next stream takes the same steps as
//! any other, only sooner, and the first lost packet ends that
//! ([`butterpollo_media_policy::adaptive_pacing::AdaptivePacing::start_towards`]).
use super::{Host, Session, Shared, loss_memory};
use anyhow::Result;
use butterpollo_media_policy::adaptive_pacing::CarriedPace;
use butterpollo_session::state::{Client, PairedState};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    sync::Arc,
};

/// Rooms, channels and access points change; a week covers people who play at weekends.
const RETENTION: u64 = 7 * 24 * 60 * 60;
const MAX_LINKS: usize = 256;
const FIELD: &str = "wifi_pace_links";
/// A pace this close to the saved one is the same, and is saved again only once a day.
const SAME_WITHIN_PERCENT: u64 = 5;
const REFRESH: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Link {
    client_id: String,
    /// The device's network ([`network_of`]).
    network: String,
    /// The host's outgoing interface (LUID); zero when unknown.
    interface: u64,
    bps: u64,
    observed_at: u64,
}

impl Link {
    fn same_path(&self, other: &Link) -> bool {
        self.client_id == other.client_id
            && self.network == other.network
            && self.interface == other.interface
    }

    fn current(&self, now: u64) -> bool {
        // A clock moved backwards must not keep a pace forever.
        self.bps > 0 && self.observed_at <= now && now - self.observed_at < RETENTION
    }
}

/// The network `address` is in: the subnet on a home network, where the router may hand the
/// device another address next time, and the exact address on the internet, where a neighbour's
/// says nothing. `None` where the address does not say which way packets go.
fn network_of(address: IpAddr) -> Option<String> {
    let address = address.to_canonical();
    if address.is_loopback() || address.is_unspecified() || crate::network::tunnelled_ip(address) {
        return None;
    }
    Some(match address {
        IpAddr::V4(v4) if v4.is_private() || v4.is_link_local() => {
            let [a, b, c, _] = v4.octets();
            format!("{a}.{b}.{c}.0/24")
        }
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let network = u128::from(v6) & !u128::from(u64::MAX);
            format!("{}/64", std::net::Ipv6Addr::from(network))
        }
    })
}

fn read(state: &PairedState, now: u64) -> Vec<Link> {
    // A damaged entry is only a lost memory, never a damaged pairing.
    let mut links: Vec<Link> = state.document["root"][FIELD]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| serde_json::from_value::<Link>(v.clone()).ok())
        .filter(|link| link.current(now) && state.clients.iter().any(|c| c.uuid == link.client_id))
        .collect();
    links.sort_by_key(|link| std::cmp::Reverse(link.observed_at));
    let mut seen = BTreeSet::new();
    links.retain(|l| seen.insert((l.client_id.clone(), l.network.clone(), l.interface)));
    links.truncate(MAX_LINKS);
    links
}

/// Drops what is remembered of the devices `gone` names from a pairing document.
pub(super) fn forget(document: &mut Value, gone: impl Fn(&str) -> bool) {
    let links = document
        .get_mut("root")
        .and_then(|root| root.get_mut(FIELD));
    if let Some(links) = links.and_then(|links| links.as_array_mut()) {
        links.retain(|link| link["client_id"].as_str().is_some_and(|id| !gone(id)));
    }
}

/// What a stream's end changes.
#[derive(Debug, PartialEq, Eq)]
enum Change {
    Keep,
    Forget,
    Save(u64),
}

fn change(saved: Option<&Link>, pace: CarriedPace, now: u64) -> Change {
    match (pace.bps, saved) {
        // This stream's bitrate asked for no more, so it says nothing against the faster pace.
        (Some(bps), Some(saved)) if pace.at_ceiling && !pace.start_failed && bps < saved.bps => {
            Change::Keep
        }
        (Some(bps), Some(saved))
            if bps.abs_diff(saved.bps) <= saved.bps / 100 * SAME_WITHIN_PERCENT
                && now.saturating_sub(saved.observed_at) < REFRESH =>
        {
            Change::Keep
        }
        (Some(bps), _) => Change::Save(bps),
        (None, Some(_)) if pace.start_failed => Change::Forget,
        (None, _) => Change::Keep,
    }
}

struct Token {
    client: Client,
    path: Link,
    epoch: u64,
}

/// Kept until the stream ends; its drop saves the pace the link carried.
pub struct Guard {
    host: Shared,
    session: Arc<Session>,
    token: Option<Token>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let Some(token) = self.token.take() else {
            return;
        };
        // A stream that roamed ended on another network than the one it started on.
        if self.session.roams() > 0 {
            return;
        }
        let Some(pace) = self.session.carried_pace() else {
            return;
        };
        if let Err(error) = self.host.save_wifi_pace(token, pace, loss_memory::unix_now) {
            tracing::warn!(%error, "could not save the pace this device's Wi-Fi carried");
        }
    }
}

impl Host {
    /// Tells a Wi-Fi stream the pace its device's link carried last time, and saves this
    /// stream's when the guard drops. Call once the stream's pacing is chosen and before its
    /// first picture. Does nothing where pacing does not adapt to a wireless link.
    pub fn remember_wifi_pace(self: &Arc<Self>, session: &Arc<Session>) -> Guard {
        // Asked of Windows before any lock is held.
        let interface = if session.carried_pace().is_some() {
            butterpollo_win_io::net::routed_link(std::net::SocketAddr::new(session.launch.peer, 0))
                .interface
        } else {
            0
        };
        self.remember_wifi_pace_on(session, interface, loss_memory::unix_now())
    }

    fn remember_wifi_pace_on(
        self: &Arc<Self>,
        session: &Arc<Session>,
        interface: u64,
        now: u64,
    ) -> Guard {
        let mut guard = Guard {
            host: self.clone(),
            session: session.clone(),
            token: None,
        };
        let Some(network) = session
            .carried_pace()
            .and_then(|_| network_of(session.launch.peer))
        else {
            return guard;
        };
        // The paired device's, as for the loss history: its second screen shares the link.
        let client = Client {
            uuid: butterpollo_session::state::device_uuid(&session.launch.client.uuid).to_owned(),
            ..session.launch.client.clone()
        };
        let path = Link {
            client_id: client.uuid.clone(),
            network,
            interface,
            bps: 0,
            observed_at: 0,
        };
        let epoch = {
            let epochs = self.keyframe_loss_epochs.lock().unwrap();
            *epochs.get(&client.uuid).unwrap_or(&0)
        };
        let saved = {
            let state = self.paired.read().unwrap();
            if !state
                .clients
                .iter()
                .any(|c| c.uuid == client.uuid && c.cert == client.cert)
            {
                return guard;
            }
            read(&state, now).into_iter().find(|l| l.same_path(&path))
        };
        if let Some(saved) = saved {
            tracing::info!(
                client = %client.name,
                carried_kbps = saved.bps / 1000,
                age_hours = (now - saved.observed_at) / 3600,
                "heading for the packet pace this device's Wi-Fi carried last time"
            );
            session.start_pacing_towards(saved.bps);
        }
        guard.token = Some(Token {
            client,
            path,
            epoch,
        });
        guard
    }

    /// What is remembered of each device, for the console's list.
    pub fn wifi_pace_links(&self) -> BTreeMap<String, Vec<Value>> {
        self.wifi_pace_links_at(loss_memory::unix_now())
    }

    fn wifi_pace_links_at(&self, now: u64) -> BTreeMap<String, Vec<Value>> {
        let state = self.paired.read().unwrap();
        let mut clients = BTreeMap::<String, Vec<Value>>::new();
        for link in read(&state, now) {
            clients.entry(link.client_id).or_default().push(json!({
                "network": link.network,
                "kbps": link.bps / 1000,
                "expires_in_seconds": RETENTION - (now - link.observed_at),
            }));
        }
        clients
    }

    fn save_wifi_pace(
        &self,
        token: Token,
        pace: CarriedPace,
        clock: impl FnOnce() -> u64,
    ) -> Result<()> {
        // The lock order of the loss history: epochs, then the pairings.
        let epochs = self.keyframe_loss_epochs.lock().unwrap();
        if *epochs.get(&token.client.uuid).unwrap_or(&0) != token.epoch {
            return Ok(());
        }
        let mut state = self.paired.write().unwrap();
        if !state
            .clients
            .iter()
            .any(|c| c.uuid == token.client.uuid && c.cert == token.client.cert)
        {
            return Ok(());
        }
        // Read under the lock, so a pace saved while this stream waited is not a future one.
        let now = clock();
        let mut links = read(&state, now);
        let saved = links.iter().find(|l| l.same_path(&token.path));
        let change = change(saved, pace, now);
        if change == Change::Keep {
            return Ok(());
        }
        links.retain(|l| !l.same_path(&token.path));
        if let Change::Save(bps) = change {
            links.insert(
                0,
                Link {
                    bps,
                    observed_at: now,
                    ..token.path
                },
            );
            links.truncate(MAX_LINKS);
        }
        let pending = loss_memory::update(&mut state, FIELD, &links)?;
        drop(state);
        // Still under the epoch lock: a reset waits for this write.
        pending.save(self)
    }
}

#[cfg(test)]
mod tests;
