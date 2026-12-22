//! Diagnostic-only comparison of workstation endpoint samples.
//!
//! Inputs are `endpoints::observe()` reports for the parent, early and late
//! child samples, and the disconnected child sample (`Value::Null` when a
//! sample is unavailable). The output contains only fixed metadata labels,
//! booleans and counts: never raw identifiers or digests, timestamps, floating
//! point values, or an authorization/isolation claim. Malformed, truncated or
//! partial evidence is reported as unknown, never as disjoint, stable or usable.

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

enum Source<'a> {
    Missing,
    Malformed,
    Present(&'a Map<String, Value>),
}

fn source(value: &Value) -> Source<'_> {
    if value.is_null() {
        Source::Missing
    } else if let Some(map) = value.as_object() {
        Source::Present(map)
    } else {
        Source::Malformed
    }
}

fn sample_state(value: &Value) -> &'static str {
    match source(value) {
        Source::Missing => "missing",
        Source::Malformed => "malformed",
        Source::Present(_) => "present",
    }
}

/// Use the same ID comparison as the Windows endpoint pin. Otherwise a
/// case-only change could make a shared device appear distinct.
#[cfg(any(windows, test))]
pub(super) fn endpoint_digest(id: &str) -> String {
    let bytes: Vec<_> = id
        .to_ascii_lowercase()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    format!(
        "sha256:{}",
        hex::encode(butterpollo_crypto::crypto::hash(&bytes))
    )
}

fn digest_str(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|text| {
        text.strip_prefix("sha256:").is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        })
    })
}

fn nonempty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

#[derive(Clone, Debug)]
enum Coverage {
    Missing,
    Unknown,
    Partial,
    Complete(BTreeSet<String>),
}

impl Coverage {
    fn missing(&self) -> bool {
        matches!(self, Self::Missing)
    }

    fn complete(&self) -> Option<&BTreeSet<String>> {
        match self {
            Self::Complete(set) => Some(set),
            _ => None,
        }
    }

    fn count(&self) -> Option<usize> {
        self.complete().map(BTreeSet::len)
    }

    fn display_status(&self, contradictory: bool) -> &'static str {
        if contradictory {
            "contradictory"
        } else {
            match self {
                Self::Missing => "missing",
                Self::Unknown => "unknown",
                Self::Partial => "partial",
                Self::Complete(set) if set.is_empty() => "empty",
                Self::Complete(_) => "complete",
            }
        }
    }

    fn audio_status(&self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unknown | Self::Partial => "unknown",
            Self::Complete(set) if set.is_empty() => "no_devices",
            Self::Complete(_) => "present",
        }
    }
}

struct DisplaySample {
    targets: Coverage,
    gdi_names: Coverage,
    gdi_adapters: Coverage,
    target_contradictory: bool,
    gdi_contradictory: bool,
}

impl DisplaySample {
    /// A sample that says the same of everything.
    fn all(coverage: Coverage) -> Self {
        Self {
            targets: coverage.clone(),
            gdi_names: coverage.clone(),
            gdi_adapters: coverage,
            target_contradictory: false,
            gdi_contradictory: false,
        }
    }

    fn parse(value: &Value) -> Self {
        match source(value) {
            Source::Missing => Self::all(Coverage::Missing),
            Source::Malformed => Self::all(Coverage::Unknown),
            Source::Present(sample) => {
                let (targets, target_contradictory) = parse_targets(sample.get("displays"));
                let (gdi_names, gdi_adapters, gdi_contradictory) =
                    parse_session_displays(sample.get("session_displays"));
                Self {
                    targets,
                    gdi_names,
                    gdi_adapters,
                    target_contradictory,
                    gdi_contradictory,
                }
            }
        }
    }
}

fn parse_targets(value: Option<&Value>) -> (Coverage, bool) {
    let Some(Value::Object(displays)) = value else {
        return (Coverage::Unknown, false);
    };
    if nonempty_str(displays.get("status")) != Some("ok") {
        return (Coverage::Unknown, false);
    }
    let Some(Value::Array(items)) = displays.get("items") else {
        return (Coverage::Unknown, false);
    };
    let mut targets = BTreeSet::new();
    let mut target_sources: BTreeMap<String, String> = BTreeMap::new();
    let mut source_targets: BTreeMap<String, String> = BTreeMap::new();
    let mut partial = false;
    let mut contradictory = false;
    for item in items {
        let Some(item) = item.as_object() else {
            partial = true;
            continue;
        };
        let target = digest_str(item.get("target_digest"));
        let source = digest_str(item.get("source_digest"));
        match (target, source) {
            (Some(target), Some(source)) => {
                if target_sources
                    .get(target)
                    .is_some_and(|previous| previous.as_str() != source)
                    || source_targets
                        .get(source)
                        .is_some_and(|previous| previous.as_str() != target)
                {
                    contradictory = true;
                }
                target_sources.insert(target.to_string(), source.to_string());
                source_targets.insert(source.to_string(), target.to_string());
                targets.insert(target.to_string());
            }
            _ => partial = true,
        }
    }
    let coverage = if partial {
        Coverage::Partial
    } else {
        Coverage::Complete(targets)
    };
    (coverage, contradictory)
}

fn parse_session_displays(value: Option<&Value>) -> (Coverage, Coverage, bool) {
    let Some(Value::Array(items)) = value else {
        return (Coverage::Unknown, Coverage::Unknown, false);
    };
    let mut names = BTreeSet::new();
    let mut adapters = BTreeSet::new();
    let mut name_adapters: BTreeMap<String, String> = BTreeMap::new();
    let mut partial = false;
    let mut contradictory = false;
    for item in items {
        let Some(item) = item.as_object() else {
            partial = true;
            continue;
        };
        let name = digest_str(item.get("source_digest"));
        let adapter = digest_str(item.get("adapter_digest"));
        match (name, adapter) {
            (Some(name), Some(adapter)) => {
                if name_adapters
                    .get(name)
                    .is_some_and(|previous| previous.as_str() != adapter)
                {
                    contradictory = true;
                }
                name_adapters.insert(name.to_string(), adapter.to_string());
                names.insert(name.to_string());
                adapters.insert(adapter.to_string());
            }
            _ => partial = true,
        }
    }
    if partial {
        (Coverage::Partial, Coverage::Partial, contradictory)
    } else {
        (
            Coverage::Complete(names),
            Coverage::Complete(adapters),
            contradictory,
        )
    }
}

/// What `judge` says of two complete sets. A sample that was not taken is "missing"; one that is
/// incomplete or contradicts itself decides nothing.
fn judge_sets(
    a: &Coverage,
    b: &Coverage,
    contradictory: bool,
    judge: impl FnOnce(&BTreeSet<String>, &BTreeSet<String>) -> &'static str,
) -> &'static str {
    if a.missing() || b.missing() {
        return "missing";
    }
    match (a.complete(), b.complete()) {
        (Some(a), Some(b)) if !contradictory => judge(a, b),
        _ => "unknown",
    }
}

fn pair_sets(a: &Coverage, b: &Coverage, contradictory: bool) -> &'static str {
    judge_sets(a, b, contradictory, |a, b| {
        if a.is_empty() || b.is_empty() {
            "no_devices"
        } else if a.is_disjoint(b) {
            "disjoint"
        } else {
            "shared"
        }
    })
}

fn temporal_sets(early: &Coverage, late: &Coverage, contradictory: bool) -> &'static str {
    judge_sets(early, late, contradictory, |early, late| {
        if early != late {
            "changed"
        } else if early.is_empty() {
            "no_devices"
        } else {
            "stable"
        }
    })
}

fn loss_sets(late: &Coverage, disconnected: &Coverage, contradictory: bool) -> &'static str {
    judge_sets(late, disconnected, contradictory, |late, disconnected| {
        if late.is_empty() && disconnected.is_empty() {
            "no_devices"
        } else if late.is_empty() {
            "changed"
        } else if disconnected.is_empty() || late.is_disjoint(disconnected) {
            "lost"
        } else if late == disconnected {
            "retained"
        } else {
            "changed"
        }
    })
}

fn name_collision(parent: &DisplaySample, child: &DisplaySample) -> &'static str {
    if parent.gdi_names.missing() || child.gdi_names.missing() {
        return "missing";
    }
    if parent.gdi_contradictory || child.gdi_contradictory {
        return "unknown";
    }
    let (Some(parent_names), Some(child_names)) =
        (parent.gdi_names.complete(), child.gdi_names.complete())
    else {
        return "unknown";
    };
    if parent_names.is_disjoint(child_names) {
        return "none";
    }
    match pair_sets(
        &parent.targets,
        &child.targets,
        parent.target_contradictory || child.target_contradictory,
    ) {
        "disjoint" => "detected",
        "shared" => "none",
        _ => "unknown",
    }
}

/// One value for each of the four samples: parent, early, late and disconnected.
fn by_stage<T>(samples: [T; 4], value: impl Fn(T) -> Value) -> Value {
    let [parent, early, late, disconnected] = samples.map(value);
    json!({
        "parent": parent,
        "early": early,
        "late": late,
        "disconnected": disconnected,
    })
}

fn display_summary(sample: &DisplaySample) -> Value {
    let summary = |coverage: &Coverage, contradictory| {
        json!({
            "status": coverage.display_status(contradictory),
            "count": coverage.count(),
        })
    };
    json!({
        "physical_targets": summary(&sample.targets, sample.target_contradictory),
        "session_gdi_names": summary(&sample.gdi_names, sample.gdi_contradictory),
        "session_gdi_adapters": summary(&sample.gdi_adapters, sample.gdi_contradictory),
        "contradictory": sample.target_contradictory || sample.gdi_contradictory,
    })
}

/// Compares one set of the four samples. Each comes with whether it contradicts itself.
fn compare_displays([parent, early, late, disconnected]: [(&Coverage, bool); 4]) -> Value {
    json!({
        "early_vs_parent": pair_sets(parent.0, early.0, parent.1 || early.1),
        "late_vs_parent": pair_sets(parent.0, late.0, parent.1 || late.1),
        "early_vs_late": temporal_sets(early.0, late.0, early.1 || late.1),
        "disconnected_vs_late": loss_sets(late.0, disconnected.0, late.1 || disconnected.1),
    })
}

fn displays_report(samples: [&DisplaySample; 4]) -> Value {
    let [parent, early, late, _] = samples;
    let mut report = by_stage(samples, display_summary);
    report["physical_targets"] =
        compare_displays(samples.map(|s| (&s.targets, s.target_contradictory)));
    let mut names = compare_displays(samples.map(|s| (&s.gdi_names, s.gdi_contradictory)));
    names["name_collision_early"] = name_collision(parent, early).into();
    names["name_collision_late"] = name_collision(parent, late).into();
    report["session_relative_gdi_names"] = names;
    report["session_relative_gdi_adapters"] =
        compare_displays(samples.map(|s| (&s.gdi_adapters, s.gdi_contradictory)));
    report["gdi_identity_scope"] = "session_relative_not_physical_target_identity".into();
    report
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Readiness {
    Missing,
    Unknown,
    NotReady,
    Ready,
}

fn parse_desktop(value: &Value) -> Readiness {
    let sample = match source(value) {
        Source::Missing => return Readiness::Missing,
        Source::Malformed => return Readiness::Unknown,
        Source::Present(sample) => sample,
    };
    let Some(Value::Object(desktop)) = sample.get("desktop") else {
        return Readiness::Unknown;
    };
    let flag = |key: &str| desktop.get(key).and_then(Value::as_bool);
    let (
        Some(window_station_interactive),
        Some(thread_desktop_default),
        Some(input_desktop_available),
        Some(input_desktop_default),
        Some(thread_on_input_desktop),
        Some(receives_input),
    ) = (
        flag("window_station_interactive"),
        flag("thread_desktop_default"),
        flag("input_desktop_available"),
        flag("input_desktop_default"),
        flag("thread_on_input_desktop"),
        flag("receives_input"),
    )
    else {
        return Readiness::Unknown;
    };
    let hresult_present = match desktop.get("open_input_desktop_hresult") {
        Some(Value::Null) => false,
        Some(value) if value.is_i64() || value.is_u64() => true,
        _ => return Readiness::Unknown,
    };
    if (input_desktop_default && !input_desktop_available)
        || (thread_on_input_desktop && !input_desktop_available)
        || (input_desktop_available && hresult_present)
    {
        return Readiness::Unknown;
    }
    if window_station_interactive
        && thread_desktop_default
        && input_desktop_available
        && input_desktop_default
        && thread_on_input_desktop
        && receives_input
    {
        Readiness::Ready
    } else {
        Readiness::NotReady
    }
}

fn readiness_label(readiness: Readiness) -> &'static str {
    match readiness {
        Readiness::Missing => "missing",
        Readiness::Unknown => "unknown",
        Readiness::NotReady => "not_ready",
        Readiness::Ready => "ready",
    }
}

/// The label `judge` gives two known states, by whether each was ready.
fn judge_readiness(
    a: Readiness,
    b: Readiness,
    judge: fn(bool, bool) -> &'static str,
) -> &'static str {
    match (a, b) {
        (Readiness::Missing, _) | (_, Readiness::Missing) => "missing",
        (Readiness::Unknown, _) | (_, Readiness::Unknown) => "unknown",
        (a, b) => judge(a == Readiness::Ready, b == Readiness::Ready),
    }
}

fn readiness_vs_parent(parent: Readiness, child: Readiness) -> &'static str {
    judge_readiness(parent, child, |parent, child| match (parent, child) {
        (true, true) => "ready",
        (_, false) => "not_ready",
        (false, true) => "changed",
    })
}

fn readiness_temporal(early: Readiness, late: Readiness) -> &'static str {
    judge_readiness(early, late, |early, late| match (early, late) {
        (true, true) => "stable_ready",
        (false, true) => "became_ready",
        (true, false) => "lost_ready",
        (false, false) => "stable_not_ready",
    })
}

fn readiness_loss(late: Readiness, disconnected: Readiness) -> &'static str {
    judge_readiness(late, disconnected, |late, disconnected| {
        match (late, disconnected) {
            (true, true) => "retained",
            (true, false) => "lost",
            (false, true) => "changed",
            (false, false) => "unchanged",
        }
    })
}

fn desktop_report(samples: [Readiness; 4]) -> Value {
    let [parent, early, late, disconnected] = samples;
    let mut report = by_stage(samples, |sample| readiness_label(sample).into());
    report["early_vs_parent"] = readiness_vs_parent(parent, early).into();
    report["late_vs_parent"] = readiness_vs_parent(parent, late).into();
    report["early_vs_late"] = readiness_temporal(early, late).into();
    report["disconnected_vs_late"] = readiness_loss(late, disconnected).into();
    report
}

#[derive(Clone, Debug)]
enum RoleState {
    Missing,
    Absent,
    Unknown,
    Present(String),
}

#[derive(Clone, Debug)]
struct Flow {
    console: RoleState,
    communications: RoleState,
    active: Coverage,
    contradictory: bool,
}

impl RoleState {
    fn device(&self) -> Option<&str> {
        match self {
            Self::Present(digest) => Some(digest),
            _ => None,
        }
    }
}

impl Flow {
    /// A direction whose roles and devices are all in one state.
    fn all(role: RoleState, active: Coverage) -> Self {
        Self {
            console: role.clone(),
            communications: role,
            active,
            contradictory: false,
        }
    }

    fn unknown() -> Self {
        Self::all(RoleState::Unknown, Coverage::Unknown)
    }
}

struct AudioSample {
    render: Flow,
    capture: Flow,
}

impl AudioSample {
    fn both(flow: Flow) -> Self {
        Self {
            render: flow.clone(),
            capture: flow,
        }
    }

    fn parse(value: &Value) -> Self {
        match source(value) {
            Source::Missing => Self::both(Flow::all(RoleState::Missing, Coverage::Missing)),
            Source::Malformed => Self::both(Flow::unknown()),
            Source::Present(sample) => match sample.get("default_endpoints") {
                Some(Value::Object(endpoints)) => Self {
                    render: parse_flow(endpoints.get("render")),
                    capture: parse_flow(endpoints.get("capture")),
                },
                _ => Self::both(Flow::unknown()),
            },
        }
    }
}

/// Require affirmative absence in both directions. A missing inventory or
/// an endpoint query failure cannot corroborate an audio-off watch.
pub(super) fn audio_off(value: &Value) -> bool {
    let sample = AudioSample::parse(value);
    [sample.render, sample.capture].into_iter().all(|flow| {
        !flow.contradictory
            && flow.active.count() == Some(0)
            && matches!(flow.console, RoleState::Absent)
            && matches!(flow.communications, RoleState::Absent)
    })
}

fn parse_role(value: Option<&Value>) -> RoleState {
    let Some(Value::Object(role)) = value else {
        return RoleState::Unknown;
    };
    match nonempty_str(role.get("status")) {
        Some("missing") if role.get("digest").is_none_or(|digest| digest.is_null()) => {
            RoleState::Absent
        }
        Some("ok") => match digest_str(role.get("digest")) {
            Some(digest) => RoleState::Present(digest.to_string()),
            None => RoleState::Unknown,
        },
        _ => RoleState::Unknown,
    }
}

fn parse_active(value: Option<&Value>) -> Coverage {
    let Some(Value::Array(items)) = value else {
        return Coverage::Unknown;
    };
    let mut digests = BTreeSet::new();
    for item in items {
        let Some(digest) = digest_str(Some(item)) else {
            return Coverage::Unknown;
        };
        if !digests.insert(digest.to_string()) {
            return Coverage::Unknown;
        }
    }
    Coverage::Complete(digests)
}

fn parse_flow(value: Option<&Value>) -> Flow {
    let Some(Value::Object(flow)) = value else {
        return Flow::unknown();
    };
    let console = parse_role(flow.get("console"));
    let communications = parse_role(flow.get("communications"));
    let active = parse_active(flow.get("active_digests"));
    let contradictory = match (&console, &communications, &active) {
        (_, _, Coverage::Complete(digests)) => {
            let missing = |role: &RoleState| matches!(role, RoleState::Present(digest) if !digests.contains(digest.as_str()));
            missing(&console) || missing(&communications)
        }
        _ => false,
    };
    Flow {
        console,
        communications,
        active,
        contradictory,
    }
}

fn role_label(role: &RoleState) -> &'static str {
    match role {
        RoleState::Missing => "missing",
        RoleState::Absent => "absent",
        RoleState::Unknown => "unknown",
        RoleState::Present(_) => "present",
    }
}

/// What `judge` says of two known roles, `None` for a role without a device. A sample that was
/// not taken is "missing"; one that is unreadable or contradicts itself decides nothing.
fn judge_roles(
    a: &RoleState,
    b: &RoleState,
    contradictory: bool,
    judge: fn(Option<&str>, Option<&str>) -> &'static str,
) -> &'static str {
    match (a, b) {
        (RoleState::Missing, _) | (_, RoleState::Missing) => "missing",
        (RoleState::Unknown, _) | (_, RoleState::Unknown) => "unknown",
        _ if contradictory => "unknown",
        (a, b) => judge(a.device(), b.device()),
    }
}

fn role_vs_parent(parent: &RoleState, child: &RoleState, contradictory: bool) -> &'static str {
    judge_roles(parent, child, contradictory, |parent, child| {
        match (parent, child) {
            (_, None) => "absent_default",
            (None, _) => "absent_parent",
            (parent, child) if parent == child => "shared",
            _ => "disjoint",
        }
    })
}

fn role_temporal(early: &RoleState, late: &RoleState, contradictory: bool) -> &'static str {
    judge_roles(early, late, contradictory, |early, late| {
        if early == late { "stable" } else { "changed" }
    })
}

fn role_loss(late: &RoleState, disconnected: &RoleState, contradictory: bool) -> &'static str {
    judge_roles(
        late,
        disconnected,
        contradictory,
        |late, disconnected| match (late, disconnected) {
            (Some(_), None) => "lost",
            (None, None) => "unchanged",
            (late, disconnected) if late == disconnected => "retained",
            _ => "changed",
        },
    )
}

fn active_vs_parent(parent: &Coverage, child: &Coverage, contradictory: bool) -> &'static str {
    judge_sets(parent, child, contradictory, |parent, child| {
        if child.is_empty() {
            "no_devices"
        } else if parent.is_disjoint(child) {
            "disjoint"
        } else {
            "shared"
        }
    })
}

fn flow_summary(flow: &Flow) -> Value {
    json!({
        "console": role_label(&flow.console),
        "communications": role_label(&flow.communications),
        "active": flow.active.audio_status(),
        "active_count": flow.active.count(),
        "contradictory": flow.contradictory,
    })
}

fn flow_vs_parent(parent: &Flow, child: &Flow) -> Value {
    let bad = parent.contradictory || child.contradictory;
    json!({
        "console": role_vs_parent(&parent.console, &child.console, bad),
        "communications": role_vs_parent(&parent.communications, &child.communications, bad),
        "active": active_vs_parent(&parent.active, &child.active, bad),
    })
}

fn flow_temporal(early: &Flow, late: &Flow) -> Value {
    let bad = early.contradictory || late.contradictory;
    json!({
        "console": role_temporal(&early.console, &late.console, bad),
        "communications": role_temporal(&early.communications, &late.communications, bad),
        "active": temporal_sets(&early.active, &late.active, bad),
    })
}

fn flow_loss(late: &Flow, disconnected: &Flow) -> Value {
    let bad = late.contradictory || disconnected.contradictory;
    json!({
        "console": role_loss(&late.console, &disconnected.console, bad),
        "communications": role_loss(&late.communications, &disconnected.communications, bad),
        "active": loss_sets(&late.active, &disconnected.active, bad),
    })
}

fn compare_flows([parent, early, late, disconnected]: [&Flow; 4]) -> Value {
    json!({
        "early_vs_parent": flow_vs_parent(parent, early),
        "late_vs_parent": flow_vs_parent(parent, late),
        "disconnected_vs_parent": flow_vs_parent(parent, disconnected),
        "early_vs_late": flow_temporal(early, late),
        "disconnected_vs_late": flow_loss(late, disconnected),
    })
}

fn audio_report(samples: [&AudioSample; 4]) -> Value {
    let mut report = by_stage(samples, |sample| {
        json!({
            "render": flow_summary(&sample.render),
            "capture": flow_summary(&sample.capture),
        })
    });
    report["comparisons"] = json!({
        "render": compare_flows(samples.map(|sample| &sample.render)),
        "capture": compare_flows(samples.map(|sample| &sample.capture)),
    });
    report
}

// The standalone report reader also runs without the Windows session crate.
// Retain only known labels from an imported report, never a device identity.
fn controllers(sample: &Value) -> &str {
    match sample["game_controllers"].as_str() {
        Some(
            code @ ("changed" | "unrestricted" | "other_session" | "unmapped_xinput"
            | "session_scoped" | "none_visible"),
        ) => code,
        _ => "unknown",
    }
}

/// Compare four endpoint observations without emitting their raw identities.
pub(super) fn compare(parent: &Value, early: &Value, late: &Value, disconnected: &Value) -> Value {
    let samples = [parent, early, late, disconnected];
    json!({
        "diagnostic_only": true,
        "isolation_verified": false,
        "game_controllers": by_stage(samples, |sample| controllers(sample).into()),
        "samples": by_stage(samples, |sample| sample_state(sample).into()),
        "desktop": desktop_report(samples.map(parse_desktop)),
        "displays": displays_report(samples.map(DisplaySample::parse).each_ref()),
        "audio": audio_report(samples.map(AudioSample::parse).each_ref()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_checks_keep_independent_labels_but_never_confirm_delivery() {
        use butterpollo_session::workstation::game::controllers::Exposure::*;
        for state in [
            Unknown,
            Changed,
            Unrestricted,
            OtherSession,
            UnmappedXinput,
            SessionScoped,
            NoneVisible,
        ] {
            let observation = json!({"game_controllers":state});
            assert_eq!(controllers(&observation), observation["game_controllers"]);
        }
        let report = compare(
            &json!({"game_controllers":"unrestricted"}),
            &json!({"game_controllers":"none_visible"}),
            &json!({"game_controllers":"session_scoped"}),
            &json!({"game_controllers":"other_session"}),
        );
        assert_eq!(
            report["game_controllers"],
            json!({
                "parent":"unrestricted", "early":"none_visible",
                "late":"session_scoped", "disconnected":"other_session",
            })
        );
        assert_eq!(report["isolation_verified"], false);
        for bad in [
            Value::Null,
            json!({}),
            json!({"game_controllers":"private-id"}),
            json!({"game_controllers":{"session_scoped":null}}),
            json!({"game_controllers":["private-id"]}),
        ] {
            let report = compare(&bad, &bad, &bad, &bad);
            assert!(!report.to_string().contains("private-id"));
            for stage in ["parent", "early", "late", "disconnected"] {
                assert_eq!(report["game_controllers"][stage], "unknown");
            }
            assert_eq!(report["isolation_verified"], false);
        }
    }

    /// Checks the label at each of these places of a report.
    fn labels(report: &Value, expected: &Value) {
        for (place, label) in expected.as_object().unwrap() {
            assert_eq!(report.pointer(place), Some(label), "{place}");
        }
    }

    type RoleFixture = (Option<u32>, Option<u32>, Option<Vec<u32>>);

    fn digest(id: u32) -> String {
        format!("sha256:{id:064x}")
    }

    fn role(id: Option<u32>) -> Value {
        match id {
            Some(id) => json!({"status": "ok", "digest": digest(id)}),
            None => json!({"status": "missing"}),
        }
    }

    fn active(ids: Option<&[u32]>) -> Value {
        match ids {
            Some(ids) => json!(ids.iter().map(|id| digest(*id)).collect::<Vec<_>>()),
            None => Value::Null,
        }
    }

    fn desktop(ready: bool) -> Value {
        json!({
            "window_station_interactive": true,
            "thread_desktop_default": true,
            "input_desktop_available": ready,
            "open_input_desktop_hresult": if ready { Value::Null } else { json!(0x8007_0005u32) },
            "input_desktop_default": ready,
            "thread_on_input_desktop": ready,
            "receives_input": ready,
        })
    }

    #[test]
    fn accessible_desktop_needs_current_input_ownership() {
        let mut sample = json!({"desktop": desktop(true)});
        for flag in [json!(false), Value::Null] {
            sample["desktop"]["receives_input"] = flag.clone();
            let report = compare(&sample, &sample, &sample, &sample);
            assert_eq!(
                report["desktop"]["late"],
                if flag.is_null() {
                    "unknown"
                } else {
                    "not_ready"
                }
            );
        }
        sample["desktop"]
            .as_object_mut()
            .unwrap()
            .remove("receives_input");
        assert_eq!(
            compare(&sample, &sample, &sample, &sample)["desktop"]["late"],
            "unknown"
        );
    }

    fn display_item(target: Option<u32>, source: Option<u32>) -> Value {
        json!({
            "target_digest": target.map(digest),
            "source_digest": source.map(digest),
            "width": 1280,
            "height": 720,
        })
    }

    fn gdi_item(name: Option<u32>, adapter: Option<u32>) -> Value {
        json!({
            "source_digest": name.map(digest),
            "adapter_digest": adapter.map(digest),
            "width": 1280,
            "height": 720,
        })
    }

    fn sample(
        target: u32,
        gdi_name: u32,
        adapter: u32,
        ready: bool,
        render: RoleFixture,
        capture: RoleFixture,
    ) -> Value {
        let (render_console, render_communications, render_active) = render;
        let (capture_console, capture_communications, capture_active) = capture;
        json!({
            "desktop": desktop(ready),
            "displays": {
                "status": "ok",
                "items": [display_item(Some(target), Some(gdi_name))],
            },
            "session_displays": [gdi_item(Some(gdi_name), Some(adapter))],
            "default_endpoints": {
                "render": {
                    "console": role(render_console),
                    "communications": role(render_communications),
                    "active_digests": active(render_active.as_deref()),
                },
                "capture": {
                    "console": role(capture_console),
                    "communications": role(capture_communications),
                    "active_digests": active(capture_active.as_deref()),
                },
            },
        })
    }

    fn ordinary(default: u32) -> RoleFixture {
        (Some(default), Some(default), Some(vec![default]))
    }

    #[test]
    fn incomplete_digests_are_unknown() {
        for invalid in ["short", "sha256:12", "private"] {
            assert!(matches!(
                parse_active(Some(&json!([invalid]))),
                Coverage::Unknown
            ));
            assert!(matches!(
                parse_role(Some(&json!({"status":"ok","digest":invalid}))),
                RoleState::Unknown
            ));
        }
    }

    #[test]
    fn shared_endpoints_report_no_identifiers_and_never_verify_isolation() {
        let parent = sample(
            1,
            1,
            1,
            true,
            (Some(10), Some(11), Some(vec![10, 11])),
            (Some(20), Some(21), Some(vec![20, 21])),
        );
        let child = sample(
            2,
            2,
            2,
            true,
            (Some(10), Some(11), Some(vec![10, 11])),
            (Some(20), Some(21), Some(vec![20, 21])),
        );
        let report = compare(&parent, &child, &child, &Value::Null);
        assert_eq!(report["diagnostic_only"], true);
        assert_eq!(report["isolation_verified"], false);
        labels(
            &report,
            &json!({
                "/audio/comparisons/render/early_vs_parent/console": "shared",
                "/audio/comparisons/render/early_vs_parent/communications": "shared",
                "/audio/comparisons/render/early_vs_parent/active": "shared",
                "/audio/comparisons/capture/late_vs_parent/active": "shared",
                "/displays/physical_targets/early_vs_parent": "disjoint",
                "/audio/comparisons/render/disconnected_vs_late/active": "missing",
                "/displays/physical_targets/disconnected_vs_late": "missing",
            }),
        );
        let text = report.to_string();
        assert!(!text.contains("sha256"));
        assert!(!text.contains(&digest(1)));
        assert!(!text.contains("\"isolation_verified\":true"));
    }

    #[test]
    fn partial_and_empty_evidence_distinguish_absent_defaults_no_devices_and_common_devices() {
        let parent = sample(1, 1, 1, true, ordinary(10), ordinary(20));
        let no_devices = sample(
            2,
            2,
            2,
            true,
            (None, None, Some(vec![])),
            (None, None, Some(vec![])),
        );
        let report = compare(&parent, &no_devices, &no_devices, &Value::Null);
        labels(
            &report,
            &json!({
                "/audio/comparisons/render/early_vs_parent/console": "absent_default",
                "/audio/comparisons/render/early_vs_parent/active": "no_devices",
                "/audio/parent/render/active": "present",
            }),
        );

        let common = sample(
            2,
            2,
            2,
            true,
            (None, None, Some(vec![10])),
            (None, None, Some(vec![20])),
        );
        let report = compare(&parent, &common, &common, &Value::Null);
        labels(
            &report,
            &json!({
                "/audio/comparisons/render/early_vs_parent/console": "absent_default",
                "/audio/comparisons/render/early_vs_parent/active": "shared",
                "/audio/comparisons/capture/early_vs_parent/active": "shared",
            }),
        );

        let mut partial = no_devices.clone();
        partial["default_endpoints"]["render"]["active_digests"] = Value::Null;
        partial["displays"]["items"][0]["target_digest"] = Value::Null;
        let report = compare(&parent, &partial, &partial, &Value::Null);
        labels(
            &report,
            &json!({
                "/audio/comparisons/render/early_vs_parent/active": "unknown",
                "/displays/early/physical_targets/status": "partial",
                "/displays/physical_targets/early_vs_parent": "unknown",
            }),
        );

        let report = compare(
            &parent,
            &partial,
            &partial,
            &Value::String("truncated".into()),
        );
        labels(
            &report,
            &json!({
                "/samples/disconnected": "malformed",
                "/displays/physical_targets/disconnected_vs_late": "unknown",
            }),
        );
    }

    #[test]
    fn delayed_input_desktop_readiness_and_post_disconnect_loss_are_distinct() {
        let parent = sample(1, 1, 1, true, ordinary(10), ordinary(20));
        let early = sample(2, 2, 2, false, ordinary(30), ordinary(40));
        let late = sample(2, 2, 2, true, ordinary(30), ordinary(40));
        let mut disconnected = sample(
            2,
            2,
            2,
            false,
            (None, None, Some(vec![])),
            (None, None, Some(vec![])),
        );
        disconnected["displays"] = json!({"status": "ok", "items": []});
        disconnected["session_displays"] = json!([]);
        let report = compare(&parent, &early, &late, &disconnected);
        labels(
            &report,
            &json!({
                "/desktop/parent": "ready",
                "/desktop/early": "not_ready",
                "/desktop/late": "ready",
                "/desktop/early_vs_parent": "not_ready",
                "/desktop/late_vs_parent": "ready",
                "/desktop/early_vs_late": "became_ready",
                "/desktop/disconnected_vs_late": "lost",
                "/audio/comparisons/render/disconnected_vs_late/console": "lost",
                "/audio/comparisons/render/disconnected_vs_late/active": "lost",
                "/audio/comparisons/capture/disconnected_vs_late/active": "lost",
                "/displays/physical_targets/disconnected_vs_late": "lost",
            }),
        );
    }

    #[test]
    fn child_can_keep_its_input_desktop_while_losing_its_only_display() {
        // Windows 11 Pro, 2026-12-15. Reproduce the observed transitions
        // with synthetic IDs. No RDP audio redirection was enabled.
        let parent = sample(1, 1, 1, true, ordinary(10), ordinary(20));
        let absent = || (None, None, Some(vec![]));
        let mut early = sample(2, 2, 2, false, absent(), absent());
        early["desktop"]["open_input_desktop_hresult"] = json!(-2147024891_i32);
        let late = sample(2, 2, 2, true, absent(), absent());
        let mut disconnected = late.clone();
        disconnected["displays"]["items"] = json!([]);
        disconnected["session_displays"] = json!([]);
        let report = compare(&parent, &early, &late, &disconnected);

        labels(
            &report,
            &json!({
                "/desktop/early_vs_late": "became_ready",
                "/desktop/disconnected_vs_late": "retained",
            }),
        );
        for kind in [
            "physical_targets",
            "session_relative_gdi_names",
            "session_relative_gdi_adapters",
        ] {
            let display = &report["displays"][kind];
            assert_eq!(display["late_vs_parent"], "disjoint");
            assert_eq!(display["early_vs_late"], "stable");
            assert_eq!(display["disconnected_vs_late"], "lost");
        }
        for flow in ["render", "capture"] {
            assert_eq!(
                report["audio"]["comparisons"][flow]["late_vs_parent"]["active"],
                "no_devices"
            );
        }
        assert_eq!(report["isolation_verified"], false);
    }

    #[test]
    fn contradictory_digests_never_imply_shared_disjoint_or_stable() {
        let parent = sample(1, 1, 1, true, ordinary(10), ordinary(20));
        let mut child = sample(2, 2, 2, true, ordinary(30), ordinary(40));
        child["displays"]["items"] = json!([
            display_item(Some(2), Some(2)),
            display_item(Some(2), Some(3)),
        ]);
        let report = compare(&parent, &child, &child, &Value::Null);
        assert_eq!(report["displays"]["early"]["contradictory"], true);
        labels(
            &report,
            &json!({
                "/displays/early/physical_targets/status": "contradictory",
                "/displays/physical_targets/early_vs_parent": "unknown",
                "/displays/physical_targets/early_vs_late": "unknown",
            }),
        );

        let child_audio = sample(
            2,
            2,
            2,
            true,
            (Some(30), Some(31), Some(vec![32])),
            (Some(40), Some(41), Some(vec![])),
        );
        let report = compare(&parent, &child_audio, &child_audio, &Value::Null);
        assert_eq!(report["audio"]["early"]["render"]["contradictory"], true);
        assert_eq!(report["audio"]["early"]["capture"]["contradictory"], true);
        labels(
            &report,
            &json!({
                "/audio/comparisons/render/early_vs_parent/console": "unknown",
                "/audio/comparisons/render/early_vs_parent/active": "unknown",
                "/audio/comparisons/render/early_vs_late/active": "unknown",
                "/audio/comparisons/capture/early_vs_parent/active": "unknown",
            }),
        );

        let mut child_gdi = sample(2, 2, 2, true, ordinary(30), ordinary(40));
        child_gdi["session_displays"] =
            json!([gdi_item(Some(2), Some(2)), gdi_item(Some(2), Some(3)),]);
        let report = compare(&parent, &child_gdi, &child_gdi, &Value::Null);
        assert_eq!(report["displays"]["early"]["contradictory"], true);
        labels(
            &report,
            &json!({
                "/displays/session_relative_gdi_names/early_vs_parent": "unknown",
                "/displays/session_relative_gdi_names/name_collision_early": "unknown",
            }),
        );
    }

    #[test]
    fn session_relative_gdi_name_collision_is_not_a_shared_physical_target() {
        let parent = sample(1, 1, 1, true, ordinary(10), ordinary(20));
        let child = sample(2, 1, 2, true, ordinary(30), ordinary(40));
        let report = compare(&parent, &child, &child, &Value::Null);
        labels(
            &report,
            &json!({
                "/displays/physical_targets/early_vs_parent": "disjoint",
                "/displays/session_relative_gdi_names/early_vs_parent": "shared",
                "/displays/session_relative_gdi_names/name_collision_early": "detected",
                "/displays/session_relative_gdi_adapters/early_vs_parent": "disjoint",
                "/displays/gdi_identity_scope": "session_relative_not_physical_target_identity",
            }),
        );
    }
}
