//! Single-use browser code exchange and signalling, scoped to one current
//! presenter. Neither an HTTP cookie nor a game invitation reaches this API.
use super::*;

use sha2::{Digest, Sha256};

pub enum BrowserCommand {
    Exchange {
        code: String,
        name: String,
        path: AccessPath,
        control: bool,
    },
    Authenticate {
        token: String,
        generation: u64,
        path: AccessPath,
        control: bool,
    },
    Message {
        visit: u64,
        message: Value,
    },
    Check(u64),
    Close(u64),
}
pub(super) struct Grant {
    issuer: Attachment,
    code: [u8; 32],
    socket: Option<[u8; 32]>,
    expires: u64,
    deadline: Instant,
    used: Option<u64>,
    name: String,
    visit: u64,
    control: bool,
    connected: bool,
    attached: bool,
}
fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}
fn matches(value: &str, hash: &[u8; 32]) -> bool {
    butterpollo_crypto::crypto::equal(&digest(value), hash)
}
fn role(control: bool) -> &'static str {
    if control { "controller" } else { "viewer" }
}
fn path(p: AccessPath) -> &'static str {
    if p == AccessPath::Wan { "wan" } else { "lan" }
}
impl Book {
    pub(super) fn browser_controls(&self) -> bool {
        self.grants.iter().any(|g| g.control && g.connected)
    }
    pub(super) fn has_viewer(&self, id: u64) -> bool {
        self.grants
            .iter()
            .any(|g| g.visit == id && g.connected && !g.control)
    }
    pub(super) fn active_browser_viewers(&self) -> Vec<u64> {
        self.grants
            .iter()
            .filter(|g| g.connected && !g.control)
            .map(|g| g.visit)
            .collect()
    }
    pub(super) fn connected_browser_member_facts(&self) -> Vec<MemberFacts> {
        self.grants
            .iter()
            .filter(|g| g.connected && !g.control)
            .map(|g| MemberFacts {
                role: wire::WorkRole::Viewer,
                device: g.name.clone(),
                since_unix_ms: g.used.unwrap_or(0),
            })
            .collect()
    }
    pub(super) fn connected_browser_viewer_entries(
        &self,
        presentation: PresentationId,
    ) -> Vec<wire::ViewerEntry> {
        self.grants
            .iter()
            .filter(|g| g.connected && !g.control && g.issuer.presentation == presentation)
            .map(|g| wire::ViewerEntry {
                visit: g.visit,
                role: wire::WorkRole::Viewer,
                device: g.name.clone(),
                since_unix_ms: g.used.unwrap_or(0),
            })
            .collect()
    }
    pub(super) fn finish_desktop_switch(
        &mut self,
        h: &Shared,
        exclude_browser_visit: Option<u64>,
        disconnect_viewers: bool,
    ) {
        let stale: Vec<u64> = self
            .grants
            .iter()
            .filter(|g| {
                exclude_browser_visit != Some(g.visit) && (disconnect_viewers || !g.connected)
            })
            .map(|g| g.visit)
            .collect();
        for viewer in stale {
            self.remove_browser(h, viewer);
        }
        self.invitations.clear();
    }
    pub(super) fn expire_grants(&mut self, h: &Shared) {
        let before = self.grants.len();
        self.grants.retain(|g| {
            if g.expires > now()
                && g.deadline > Instant::now()
                && self.visits.iter().any(|v| v.member == g.issuer)
                && (!g.attached || runtime(h).resources.services.browser_alive(g.visit))
                && (!g.control
                    || runtime(h)
                        .resources
                        .services
                        .browser_control(&g.issuer, g.visit))
            {
                return true;
            }
            runtime(h).resources.services.close_browser(g.visit);
            false
        });
        if before != self.grants.len() {
            self.update(h)
        }
    }
    pub(super) fn browser_grant(
        &mut self,
        h: &Shared,
        m: Attachment,
        r: wire::BrowserRequest,
    ) -> Reply {
        let issued = match r.operation {
            wire::BrowserOperation::Issue { seconds } => {
                if self.grants.len() >= 32 {
                    return Err(ErrorCode::SessionBusy);
                }
                let code = token();
                let expires = now() + u64::from(seconds) * 1000;
                let visit = self.number();
                self.grants.push(Grant {
                    issuer: m.clone(),
                    code: digest(&code),
                    socket: None,
                    expires,
                    deadline: Instant::now() + Duration::from_secs(seconds.into()),
                    used: None,
                    name: String::new(),
                    visit,
                    control: false,
                    connected: false,
                    attached: false,
                });
                Some(wire::BrowserGrant {
                    token: code,
                    expires_unix_ms: expires,
                })
            }
            wire::BrowserOperation::Revoke { token } => {
                let g = self
                    .grants
                    .iter_mut()
                    .find(|g| g.issuer == m && matches(&token, &g.code))
                    .ok_or(Stale)?;
                g.expires = 0;
                self.expire_grants(h);
                None
            }
        };
        self.update(h);
        Ok(json!(wire::Browser {
            request_id: r.request_id,
            generation: m.generation,
            revision: self.revision,
            issued,
            grants: self
                .grants
                .iter()
                .filter(|g| g.issuer == m)
                .map(|g| wire::BrowserGrantSummary {
                    expires_unix_ms: g.expires,
                    last_used_unix_ms: g.used
                })
                .collect()
        }))
    }
    pub(super) fn audience(&self, presentation: &str) -> Vec<Value> {
        let presentation = if presentation.starts_with("app-") {
            "single_app"
        } else {
            presentation
        };
        let delegated = self.browser_controls();
        let paired = self
            .visits
            .iter()
            .filter(|v| !delegated || v.member.role != Role::Control)
            .map(|v| {
                json!({
                    "id": v.visit.to_string(),
                    "device_id": v.key,
                    "name": v.client.name,
                    "role": role(v.member.role == Role::Control),
                    "path": path(v.member.path),
                    "connected_at_ms": v.since,
                    "presentation": presentation
                })
            });
        let browsers = self.grants.iter().filter(|g| g.connected).map(|g| {
            json!({
                "id": g.visit.to_string(),
                "name": g.name,
                "role": role(g.control),
                "path": path(g.issuer.path),
                "connected_at_ms": g.used,
                "presentation": presentation
            })
        });
        paired.chain(browsers).collect()
    }
    pub(super) fn remove_browser(&mut self, h: &Shared, visit: u64) -> bool {
        if let Some(g) = self.grants.iter_mut().find(|g| g.visit == visit) {
            g.expires = 0;
            self.expire_grants(h);
            true
        } else {
            false
        }
    }
}
impl<D: ChildDesktop> Engine<D> {
    pub(super) fn signal(&self, h: &Shared, cmd: BrowserCommand) -> Reply {
        self.signal_checked(h, cmd, None)
    }
    fn signal_checked(&self, h: &Shared, cmd: BrowserCommand, approved: Option<u64>) -> Reply {
        use BrowserCommand::*;
        let mut live = self.live.lock().map_err(|_| Unavailable)?;
        let mut book = self.book.lock().map_err(|_| Unavailable)?;
        if let Close(id) = cmd {
            book.remove_browser(h, id);
            return Ok(Value::Null);
        }
        if h.work_access.disconnect_pending()
            || h.stop.load(Ordering::Acquire)
            || h.restart.load(Ordering::Acquire)
        {
            return Err(Denied);
        }
        live.recheck_isolation().map_err(error)?;
        book.prune(h, &live);
        let publisher = book
            .visits
            .iter()
            .find(|v| v.member.role == Role::Control && authorized(h, v))
            .ok_or(Denied)?;
        let owner = publisher.member.clone();
        let paired_connected = publisher.connected;
        let client = publisher.client.clone();
        let services = &self.resources.services;
        match cmd {
            Exchange {
                code,
                name,
                path: peer,
                control: want,
            } => {
                if name.trim().is_empty()
                    || name.len() > 96
                    || name.chars().any(char::is_control)
                    || code.len() != 64
                    || peer != owner.path
                {
                    return Err(Denied);
                }
                if want && (paired_connected || book.browser_controls()) {
                    return Err(Denied);
                }
                let g = book
                    .grants
                    .iter_mut()
                    .find(|g| g.issuer == owner && g.used.is_none() && matches(&code, &g.code))
                    .ok_or(Denied)?;
                if want && approved.is_none() {
                    let visit = g.visit;
                    drop(book);
                    drop(live);
                    if !services.approve_browser(&owner, visit) {
                        return Err(Denied);
                    }
                    let result = self.signal_checked(
                        h,
                        Exchange {
                            code,
                            name,
                            path: peer,
                            control: want,
                        },
                        Some(visit),
                    );
                    if result.is_err() {
                        services.close_browser(visit);
                    }
                    return result;
                }
                if want && (approved != Some(g.visit) || !services.browser_control(&owner, g.visit))
                {
                    return Err(Denied);
                }
                let inv = self.inventory(&live)?;
                // Local approval and the inventory read can outlive the issuer's grant.
                live.recheck_isolation().map_err(error)?;
                live.workstation()
                    .filter(|ws| ws.validate_attachment(&owner).is_ok())
                    .and_then(|ws| ws.permissions(&owner.device))
                    .ok_or(Denied)?;
                if g.deadline <= Instant::now()
                    || g.expires <= now()
                    || super::control(h, &client, owner.path).is_none()
                {
                    return Err(Denied);
                }
                let rights = super::grant(h, &client, owner.path)
                    .ok_or(Denied)?
                    .as_status();
                let caps = services.capabilities();
                let mut presentations =
                    vec![json!({"id":"apps", "label":"Shared applications", "kind":"apps"})];
                if caps.desktop_presentation {
                    presentations.push(
                        json!({"id":"desktop","label":"Full workstation desktop","kind":"desktop"}),
                    );
                }
                let mut shares = Vec::new();
                if let Some((_, policy)) = services.provisioned() {
                    if want && (rights.files_read || rights.files_write) {
                        shares = policy.shared_folders.iter().map(|share| json!({
                            "id":share.id, "name":share.name, "read_only":share.read_only || !rights.files_write
                        })).collect();
                    }
                    for a in policy.applications {
                        if inv
                            .apps
                            .iter()
                            .any(|app| app.app_id == a.id && app.presentation.is_some())
                        {
                            presentations.push(json!({"id":format!("app-{}",a.id),"label":a.name,"kind":"single_app"}));
                        }
                    }
                }
                let secret = token();
                g.socket = Some(digest(&secret));
                g.control = want;
                g.used = Some(now());
                g.name = name.trim().to_owned();
                let config = h.config.read().map_err(|_| Unavailable)?;
                Ok(json!({
                    "grant_token": secret,
                    "expires_at_ms": g.expires,
                    "host_name": network::host_name(&config),
                    "generation": owner.generation,
                    "role": role(want),
                    "path": path(peer),
                    "device_name": g.name,
                    "permissions": {
                        "control": want, "handoff": want, "manage_audience": want,
                        "restart_workstation": want, "end_workstation": want,
                        "clipboard_read": want && rights.clipboard_read, "clipboard_write": want && rights.clipboard_write,
                        "clipboard_image":want && caps.clipboard_image && (rights.clipboard_read || rights.clipboard_write),
                        "files_read": want && rights.files_read && caps.files_download, "files_write": want && rights.files_write,
                        "playback": want && services.playback_available() && rights.peripherals.contains(&wire::PeripheralClass::Playback),
                        "microphone": want && caps.microphone && rights.peripherals.contains(&wire::PeripheralClass::Microphone)
                    },
                    "displays": console::displays(&inv),
                    "shared_folders":shares,
                    "presentations":presentations,
                    "active_presentation_id":services.presentation()
                }))
            }
            Authenticate {
                token,
                generation,
                path: peer,
                control: want,
            } => {
                if generation != owner.generation || peer != owner.path || token.len() != 64 {
                    return Err(Denied);
                }
                if want && (paired_connected || book.browser_controls()) {
                    return Err(Denied);
                }
                let g = book
                    .grants
                    .iter_mut()
                    .find(|g| {
                        g.issuer == owner
                            && g.control == want
                            && !g.connected
                            && g.socket.is_some_and(|s| matches(&token, &s))
                    })
                    .ok_or(Denied)?;
                g.socket = None;
                g.connected = true;
                let visit = g.visit;
                book.update(h);
                Ok(
                    json!({"type":"work-authenticated","generation":generation,"visit":visit,"audience":book.audience(&services.presentation())}),
                )
            }
            Check(visit) | Message { visit, .. } => {
                let g = book
                    .grants
                    .iter()
                    .find(|g| g.issuer == owner && g.visit == visit && g.connected)
                    .ok_or(Denied)?;
                let deadline = g.deadline;
                let control = g.control && services.browser_control(&owner, visit);
                if control != g.control {
                    return Err(Denied);
                }
                let Message { message, .. } = cmd else {
                    return Ok(
                        json!({"type":"audience-updated","audience":book.audience(&services.presentation())}),
                    );
                };
                if control && let Some(v) = book.visits.iter_mut().find(|v| v.member == owner) {
                    v.last_active = Instant::now();
                }
                let kind = message["type"].as_str().ok_or(Invalid)?;
                if !matches!(kind, "answer" | "ice-candidate")
                    && message["generation"].as_u64() != Some(owner.generation)
                {
                    return Err(Stale);
                }
                match kind {
                    "work-disconnect" => {
                        book.remove_browser(h, visit);
                    }
                    "work-end-session" if control => {
                        live.end(
                            &device(&client),
                            owner.generation,
                            EndConfirmation::EndConfirmed,
                        )
                        .map_err(error)?;
                    }
                    "work-restart-session" if control => {
                        self.run(&mut live, Action::RestartApps, || {
                            super::control(h, &client, owner.path).is_some()
                        })?;
                        live.detach().map_err(error)?;
                    }
                    "work-handoff" if control => {
                        book.remove_browser(h, visit);
                    }
                    "work-remove-viewer" | "work-revoke-viewer" if control => {
                        let id = message["visit_id"]
                            .as_str()
                            .and_then(|v| v.parse().ok())
                            .ok_or(Invalid)?;
                        if !book.remove_browser(h, id) {
                            let target = book
                                .visits
                                .iter()
                                .find(|v| v.visit == id && v.member.role == Role::Viewer)
                                .ok_or(Stale)?;
                            if kind == "work-revoke-viewer" {
                                console::revoke_viewer(h, &target.key)?;
                                live.invalidate_access(Some(&target.member.device))
                                    .map_err(error)?;
                            } else {
                                live.stop_sharing_with(&owner, target.member.id)
                                    .map_err(error)?;
                            }
                        }
                    }
                    "work-switch-presentation" if control => {
                        use butterpollo_session::workstation::{
                            PresentationTarget, ViewerSharingDecision,
                        };
                        let scope = message["presentation_id"].as_str().ok_or(Invalid)?;
                        let desktop = scope == "desktop";
                        let disconnect = message["disconnect_viewers"].as_bool() == Some(true);
                        let previous = services.presentation();
                        if previous == scope {
                            return Ok(
                                json!({"type":"presentation-changed","generation":owner.generation,"presentation_id":scope}),
                            );
                        }
                        let mut decision = None;
                        if desktop {
                            if !services.capabilities().desktop_presentation {
                                return Err(Unavailable);
                            }
                            let live_viewers =
                                book.visits.iter().filter(|v| v.member.role == Role::Viewer);
                            let active_browser = book
                                .grants
                                .iter()
                                .filter(|g| g.visit != visit && g.connected);
                            let audience: std::collections::BTreeSet<_> = live_viewers
                                .clone()
                                .map(|v| v.visit.to_string())
                                .chain(active_browser.map(|g| g.visit.to_string()))
                                .collect();
                            if let Some(approval) = message.get("reauthorize_viewers") {
                                let accepted: std::collections::BTreeSet<String> =
                                    serde_json::from_value(approval.clone())
                                        .map_err(|_| Invalid)?;
                                if disconnect || accepted != audience {
                                    return Err(Denied);
                                }
                                decision = Some(ViewerSharingDecision::ReauthorizeViewers(
                                    live_viewers.map(|v| v.member.device.clone()).collect(),
                                ));
                            } else if disconnect {
                                decision = Some(ViewerSharingDecision::DisconnectViewers);
                            } else if !audience.is_empty() {
                                return Err(Denied);
                            }
                        }
                        let target = if desktop {
                            PresentationTarget::Desktop
                        } else {
                            PresentationTarget::Apps
                        };
                        if !desktop && scope != "apps" && !scope.starts_with("app-") {
                            return Err(Invalid);
                        }
                        // Validate and stage service selection BEFORE disconnecting viewers or
                        // clearing invitations so any failure leaves audience and state intact.
                        let prepared = services
                            .prepare_presentation(&owner, scope)
                            .map_err(|_| Unavailable)?;
                        live.switch_presentation(&owner, target, decision)
                            .map_err(error)?;
                        services.commit_presentation(prepared);
                        if desktop {
                            // Expire invitations and browser grants issued against the previous
                            // presentation even when no viewer has joined yet.
                            book.finish_desktop_switch(h, Some(visit), disconnect);
                        }
                        book.prune(h, &live);
                        book.update(h);
                        return Ok(
                            json!({"type":"presentation-changed","generation":owner.generation,"presentation_id":scope}),
                        );
                    }
                    "work-switch-display" | "work-configure-display" if control => {
                        use rubylight_native_api::workspace::Orientation;
                        let id = message["display_id"]
                            .as_str()
                            .and_then(|s| s.parse::<u64>().ok())
                            .ok_or(Invalid)?;
                        let mut inv = self.inventory(&live)?;
                        let [panel] = inv.displays.as_slice() else {
                            return Err(Invalid);
                        };
                        if panel.id != id {
                            return Err(Stale);
                        }
                        if kind == "work-configure-display" {
                            let desired = rubylight_native_api::workspace::Display {
                                id,
                                x: panel.x,
                                y: panel.y,
                                primary: panel.primary,
                                width: serde_json::from_value(message["width"].clone())
                                    .map_err(|_| Invalid)?,
                                height: serde_json::from_value(message["height"].clone())
                                    .map_err(|_| Invalid)?,
                                scale_pct: serde_json::from_value(message["scale_percent"].clone())
                                    .map_err(|_| Invalid)?,
                                orientation: match message["orientation"].as_u64() {
                                    Some(0) => Orientation::Landscape,
                                    Some(90) => Orientation::Portrait,
                                    Some(180) => Orientation::LandscapeFlipped,
                                    Some(270) => Orientation::PortraitFlipped,
                                    _ => return Err(Invalid),
                                },
                            };
                            let op = wire::DisplaysOperation::Apply {
                                expected_revision: book.revision,
                                displays: vec![desired],
                            };
                            inv = self.run(&mut live, Action::Displays(op), || {
                                deadline > Instant::now()
                                    && super::control(h, &client, owner.path).is_some()
                            })?;
                            book.update(h);
                        }
                        return Ok(
                            json!({"type":"display-changed","display_id":id.to_string(),"displays":console::displays(&inv)}),
                        );
                    }
                    "work-attach" | "answer" | "ice-candidate" => {
                        if !message["presentation_id"].is_null()
                            && message["presentation_id"] != services.presentation()
                        {
                            return Err(Denied);
                        }
                        let startup = kind == "work-attach"
                            && !paired_connected
                            && !services.browser_pending(&owner);
                        let response = services
                            .clone()
                            .signal(&owner, visit, control, deadline, &message)
                            .map_err(|_| Unavailable)?;
                        if let Err(e) = live.recheck_isolation().map_err(error).and_then(|_| {
                            if startup {
                                // The signalling path already holds book. Never
                                // re-lock it while opening the first feed.
                                (self.start_browser)(
                                    self,
                                    &mut live,
                                    &owner,
                                    book.preferences.choices(),
                                )
                            } else {
                                Ok(())
                            }
                        }) {
                            book.remove_browser(h, visit);
                            return Err(e);
                        }
                        if kind == "work-attach" {
                            book.grants
                                .iter_mut()
                                .find(|g| g.visit == visit)
                                .ok_or(Denied)?
                                .attached = true;
                        }
                        return Ok(response.unwrap_or(Value::Null));
                    }
                    _ => return Err(Denied),
                }
                book.prune(h, &live);
                Ok(
                    json!({"type":"audience-updated","audience":book.audience(&services.presentation())}),
                )
            }
            Close(_) => unreachable!(),
        }
    }
}
