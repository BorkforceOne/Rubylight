//! Another size for a stream's own virtual display, in place: the PC's side of a foldable that
//! switches between its screens. The steps and their checks are
//! `butterpollo_media_policy::screen_change::desktop`; this is what they do in Windows.
//!
//! A [`Reservation`] keeps the display for the change. It is taken under the same per-display
//! creation lock a joining stream takes, so a join either comes first, and there is no change,
//! or finds the reservation, asks the change to end and waits for it with no display lock held.
use super::super::modes::scale_percent;
use super::super::topology::Route;
use super::*;
use butterpollo_media_policy::screen_change::Size;
use butterpollo_media_policy::screen_change::desktop::{Desktop, Placed, Shown, millihertz};
use butterpollo_media_policy::topology::Position;
use std::sync::{Arc, Condvar, Mutex};

/// How long a joining stream waits for a change to end: longer than one takes with its way back.
const JOIN_WAIT: Duration = Duration::from_secs(10);

/// One change's claim on a display.
#[derive(Debug, Default)]
pub struct Reservation {
    state: Mutex<Claim>,
    ended: Condvar,
}

#[derive(Debug, Default)]
struct Claim {
    /// Another stream wants the display.
    asked: bool,
    over: bool,
}

impl Reservation {
    /// Whether another stream waits for the display.
    pub fn asked_to_end(&self) -> bool {
        crate::lock_unpoisoned(&self.state).asked
    }
    pub(super) fn end(&self) {
        crate::lock_unpoisoned(&self.state).over = true;
        self.ended.notify_all();
    }
    /// Asks the change to end and waits for it. False when it did not within `limit`.
    pub(super) fn ask_and_wait(&self, limit: Duration) -> bool {
        let mut claim = crate::lock_unpoisoned(&self.state);
        claim.asked = true;
        self.ended
            .wait_timeout_while(claim, limit, |claim| !claim.over)
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0
            .over
    }
}

/// Waits until no change of size is under way on `display`.
pub(super) fn until_settled<D: SharedDisplay>(display: &Mutex<D>) {
    let Some(change) = crate::lock_unpoisoned(display).changing() else {
        return;
    };
    if !change.ask_and_wait(JOIN_WAIT) {
        tracing::warn!("a change of the virtual display's size did not end for a joining stream");
    }
}

/// A display reserved for one change of its size. Dropping it ends the reservation.
pub struct SizeChange {
    lease: DisplayLease,
    claim: Arc<Reservation>,
    identity: String,
    scale: ScaleRule,
}

/// The Windows scale a display has at a new size.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScaleRule {
    /// The scale the stream set up (`dd_virtual_display_scale`). A negative one is automatic
    /// and follows the size. Any other stays as the display has it now.
    pub configured: i64,
    /// The scale the display had before a change lowered it to fit.
    pub wanted: Option<u32>,
}

impl ScaleRule {
    fn at(&self, (width, height): Size, before: Option<u32>, largest: Option<u32>) -> Option<u32> {
        let percent = if self.configured < 0 {
            scale_percent(self.configured, width, height).ok()?
        } else {
            self.wanted.or(before)?
        };
        // A smaller screen can offer less than the larger one had, as at launch.
        Some(largest.map_or(percent, |largest| percent.min(largest)))
    }
}

impl SizeChange {
    pub(in crate::display) fn new(
        lease: DisplayLease,
        claim: Arc<Reservation>,
        identity: String,
        scale: ScaleRule,
    ) -> Self {
        Self {
            lease,
            claim,
            identity,
            scale,
        }
    }
    /// Whether another stream waits for the display.
    pub fn asked_to_end(&self) -> bool {
        self.claim.asked_to_end()
    }
    /// The display keeps its new size: resumes, layouts and recoveries put it back from now on.
    pub fn keep(self, (width, height): Size) {
        crate::lock_unpoisoned(&self.lease).adopt_size(width, height);
    }
    fn route(&self) -> Result<(Route, String)> {
        let display = crate::lock_unpoisoned(&self.lease);
        let owned = display.hotplug_monitor()?;
        Ok(((owned.adapter, owned.target), display.name.clone()))
    }
    /// Windows' lock-free side of a mode change: the topology as it is now with `size` on this
    /// display, at the refresh in `from`.
    fn configure(&self, from: &Shown, size: Size, action: SET_DISPLAY_CONFIG_FLAGS) -> Result<()> {
        let (route, _) = self.route()?;
        let mut topology = Topology::query()?;
        put_size(&mut topology, route, size, from.display.refresh)?;
        let (paths, modes) =
            super::super::hotplug::referenced_modes(&topology.paths, &topology.modes)?;
        // SAFETY: The owned path and compacted mode slices remain valid for this synchronous call.
        unsafe {
            check(SetDisplayConfig(
                Some(&paths),
                Some(&modes),
                action | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES,
            ))
        }
    }
    fn note(&self, from: &Shown, size: Size, requested: bool) -> Result<()> {
        let (_, output) = self.route()?;
        let rate = millihertz(from.display.refresh);
        let mode = |(width, height): Size| (width, height, rate);
        crate::display_recovery::virtual_mode(
            &self.identity,
            &output,
            mode(from.display.size),
            mode(size),
            requested,
        )
    }
}

impl Drop for SizeChange {
    fn drop(&mut self) {
        crate::lock_unpoisoned(&self.lease).changing = None;
        self.claim.end();
    }
}

impl Desktop for SizeChange {
    fn look(&mut self) -> Result<Shown> {
        let (route, _) = self.route()?;
        look_at(&Topology::query()?, route)
    }
    fn lists(&mut self, (width, height): Size, refresh: (u32, u32)) -> Result<bool> {
        let (_, output) = self.route()?;
        let rates = offered_rates(&supported_modes(&output), width, height);
        Ok(lists_rate(&rates, millihertz(refresh)))
    }
    fn check(&mut self, from: &Shown, size: Size) -> Result<()> {
        self.configure(from, size, SDC_VALIDATE)
    }
    fn note_intent(&mut self, from: &Shown, size: Size) -> Result<()> {
        self.note(from, size, true)
    }
    fn note_result(&mut self, from: &Shown, size: Size) -> Result<()> {
        self.note(from, size, false)
    }
    fn set(&mut self, from: &Shown, size: Size) -> Result<()> {
        self.configure(from, size, SDC_APPLY)
    }
    fn scale_at(&mut self, size: Size, before: Option<u32>) -> Option<u32> {
        let largest = self
            .route()
            .and_then(|(_, output)| super::super::modes::largest_scale(&output))
            .ok();
        self.scale.at(size, before, largest)
    }
    fn set_scale(&mut self, percent: u32) -> Result<()> {
        let (route, _) = self.route()?;
        let monitor = Topology::query()?
            .basic_monitors()
            .into_iter()
            .find(|m| (m.adapter, m.target) == route)
            .context("the display is gone")?;
        set_dpi_scale(&monitor, percent)
    }
}

/// Gives the display on `route` another desktop size at `refresh`; Windows finds the timing.
/// Its place, its rotation and every other path stay as queried.
fn put_size(
    topology: &mut Topology,
    route: Route,
    (width, height): Size,
    (numerator, denominator): (u32, u32),
) -> Result<()> {
    let path = topology
        .paths
        .iter_mut()
        .find(|p| (p.targetInfo.adapterId, p.targetInfo.id) == route)
        .context("the display is on no active path")?;
    // SAFETY: The path was queried without virtual-mode awareness, so modeInfoIdx is the active union field.
    let index = unsafe { path.sourceInfo.Anonymous.modeInfoIdx } as usize;
    let source = topology
        .modes
        .get_mut(index)
        .filter(|mode| mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE)
        .context("the display has no source mode")?;
    source.Anonymous.sourceMode.width = width;
    source.Anonymous.sourceMode.height = height;
    path.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL {
        Numerator: numerator,
        Denominator: denominator,
    };
    path.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
    Ok(())
}

/// What an active path shows, and the pixels its display is driven with.
fn placed_on(
    topology: &Topology,
    path: &DISPLAYCONFIG_PATH_INFO,
    id: String,
    primary: bool,
) -> Result<(Placed, Size)> {
    // SAFETY: The path was queried without virtual-mode awareness, so modeInfoIdx is the active union field.
    let (source, target) = unsafe {
        (
            path.sourceInfo.Anonymous.modeInfoIdx as usize,
            path.targetInfo.Anonymous.modeInfoIdx as usize,
        )
    };
    let source = topology
        .modes
        .get(source)
        .filter(|mode| mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE)
        .context("a display has no source mode")?;
    let target = topology
        .modes
        .get(target)
        .filter(|mode| mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_TARGET)
        .context("a display has no target mode")?;
    // SAFETY: Both mode types were checked before their union fields are read.
    let (source, active) = unsafe {
        (
            source.Anonymous.sourceMode,
            target.Anonymous.targetMode.targetVideoSignalInfo.activeSize,
        )
    };
    let refresh = path.targetInfo.refreshRate;
    Ok((
        Placed {
            id,
            position: Position {
                x: source.position.x,
                y: source.position.y,
            },
            size: (source.width, source.height),
            refresh: (refresh.Numerator, refresh.Denominator),
            primary,
        },
        (active.cx, active.cy),
    ))
}

fn look_at(topology: &Topology, route: Route) -> Result<Shown> {
    let monitors = topology.active_monitors_strict()?;
    let mut own = None;
    let mut others = Vec::new();
    // `active_monitors_strict` lists the active paths in order.
    let active = topology
        .paths
        .iter()
        .filter(|p| p.flags & DISPLAYCONFIG_PATH_ACTIVE != 0);
    for (path, monitor) in active.zip(monitors) {
        let (placed, driven) =
            placed_on(topology, path, monitor.device_id.clone(), monitor.primary)?;
        if (monitor.adapter, monitor.target) == route {
            own = Some((placed, driven, monitor));
        } else {
            others.push(placed);
        }
    }
    let (display, active, monitor) = own.context("the display is not on")?;
    // A source shared with another display is duplicated: a new size would change both.
    anyhow::ensure!(
        !others
            .iter()
            .any(|other| other.position == display.position),
        "the display is duplicated on another one"
    );
    others.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(Shown {
        display,
        active,
        hdr: color_state::query(route.0, route.1)
            .unwrap_or_default()
            .enabled,
        scale: dpi_scale(&monitor).ok(),
        others,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const COVER: Size = (1972, 1248);
    const INNER: Size = (2448, 1848);

    fn route(target: u32) -> Route {
        (
            LUID {
                LowPart: 7,
                HighPart: 0,
            },
            target,
        )
    }

    /// Two active displays side by side: the stream's (target 1) and a monitor (target 2).
    fn desktop() -> Topology {
        let mut topology = Topology {
            paths: Vec::new(),
            modes: Vec::new(),
        };
        for (target, x, (cx, cy), hz) in [(1u32, 0, COVER, 480), (2, -1920, (1920, 1080), 60)] {
            let mut path = DISPLAYCONFIG_PATH_INFO {
                flags: DISPLAYCONFIG_PATH_ACTIVE,
                ..Default::default()
            };
            path.targetInfo.adapterId = route(target).0;
            path.targetInfo.id = target;
            path.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL {
                Numerator: hz,
                Denominator: 1,
            };
            path.sourceInfo.Anonymous.modeInfoIdx = topology.modes.len() as u32;
            path.targetInfo.Anonymous.modeInfoIdx = topology.modes.len() as u32 + 1;
            topology.paths.push(path);
            let mut source = DISPLAYCONFIG_MODE_INFO {
                infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
                ..Default::default()
            };
            source.Anonymous.sourceMode = DISPLAYCONFIG_SOURCE_MODE {
                width: cx,
                height: cy,
                position: POINTL { x, y: 0 },
                ..Default::default()
            };
            let mut driven = DISPLAYCONFIG_MODE_INFO {
                infoType: DISPLAYCONFIG_MODE_INFO_TYPE_TARGET,
                ..Default::default()
            };
            driven.Anonymous.targetMode = DISPLAYCONFIG_TARGET_MODE {
                targetVideoSignalInfo: DISPLAYCONFIG_VIDEO_SIGNAL_INFO {
                    activeSize: DISPLAYCONFIG_2DREGION { cx, cy },
                    ..Default::default()
                },
            };
            topology.modes.extend([source, driven]);
        }
        topology
    }

    fn placed(topology: &Topology, index: usize) -> (Placed, Size) {
        placed_on(topology, &topology.paths[index], String::new(), index == 0).unwrap()
    }

    #[test]
    fn a_new_size_touches_only_its_own_display() {
        let mut topology = desktop();
        let (own, driven) = placed(&topology, 0);
        assert_eq!((own.size, driven, own.refresh), (COVER, COVER, (480, 1)));
        let other = placed(&topology, 1);
        put_size(&mut topology, route(1), INNER, own.refresh).unwrap();
        assert_eq!(placed(&topology, 1), other);
        // SAFETY: the fixture's first mode is a source mode.
        let source = unsafe { topology.modes[0].Anonymous.sourceMode };
        assert_eq!((source.width, source.height), INNER);
        assert_eq!((source.position.x, source.position.y), (0, 0));
        let target = &topology.paths[0].targetInfo;
        assert_eq!(
            (target.refreshRate.Numerator, target.refreshRate.Denominator),
            (480, 1)
        );
        // SAFETY: the fixture's paths use the non-virtual index.
        let index = unsafe { target.Anonymous.modeInfoIdx };
        assert_eq!(index, DISPLAYCONFIG_PATH_MODE_IDX_INVALID);
        // Windows fills the timing in. Until then the display does not count as set.
        assert!(placed_on(&topology, &topology.paths[0], String::new(), true).is_err());
        assert!(put_size(&mut topology, route(3), INNER, (480, 1)).is_err());
    }

    #[test]
    fn the_scale_follows_the_setting_and_fits_the_screen() {
        let kept = ScaleRule::default();
        assert_eq!(kept.at(INNER, Some(150), Some(350)), Some(150));
        assert_eq!(kept.at(COVER, Some(300), Some(225)), Some(225));
        assert_eq!(kept.at(COVER, None, None), None);
        // Lowered for the small screen, the large one gets its own back.
        let lowered = ScaleRule {
            wanted: Some(300),
            ..kept
        };
        assert_eq!(lowered.at(INNER, Some(225), Some(350)), Some(300));
        // One picked in Windows during the stream stays, whatever was configured.
        let fixed = ScaleRule {
            configured: 200,
            wanted: None,
        };
        assert_eq!(fixed.at(INNER, Some(150), Some(350)), Some(150));
        // Automatic reads the short side, which differs between the screens.
        let automatic = ScaleRule {
            configured: -1,
            wanted: None,
        };
        let at = |size| automatic.at(size, Some(100), None).unwrap();
        assert!(at(INNER) > at(COVER));
    }

    #[test]
    fn a_joining_stream_asks_and_waits() {
        let claim = Arc::new(Reservation::default());
        assert!(!claim.asked_to_end());
        assert!(!claim.ask_and_wait(Duration::ZERO));
        assert!(claim.asked_to_end());
        let joining = {
            let claim = claim.clone();
            std::thread::spawn(move || claim.ask_and_wait(Duration::from_secs(5)))
        };
        claim.end();
        assert!(joining.join().unwrap());
        assert!(claim.ask_and_wait(Duration::ZERO), "over for good");
    }
}
