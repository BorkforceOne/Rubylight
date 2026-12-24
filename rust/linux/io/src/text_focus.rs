//! Follow text fields on the desktop's AT-SPI bus, away from the input and control loops.
use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender, bounded};
use async_io::Timer;
use butterpollo_input_policy::text_input::{
    self, Focused, FocusedElement, INTERVAL, MAX_TEXT_BYTES, Surrounding, Watch, control_type,
};
use futures_lite::{StreamExt, future};
use rubylight_linux_desktop::gamescope;
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use zbus::{
    Connection, MatchRule, Message, MessageStream, Proxy, connection::Builder,
    zvariant::OwnedObjectPath,
};

pub enum Place {
    Unwanted,
    Unknown,
    Known,
}

// A tap on an already focused field need not cause a focus event. Let each interested peer
// refresh its position. Neither taps nor configuration changes ever wait for the application.
static TAPS: Mutex<Vec<Sender<[i32; 2]>>> = Mutex::new(Vec::new());
pub fn tapped(at: [i32; 2]) {
    for tap in TAPS.lock().unwrap_or_else(PoisonError::into_inner).iter() {
        let _ = tap.force_send(at);
    }
}

pub struct FocusWatch {
    requests: Sender<(u64, Watch)>,
    revision: Arc<Mutex<u64>>,
    tap: Sender<[i32; 2]>,
}
impl FocusWatch {
    pub fn start_with_prepare(
        max_text: usize,
        touch: bool,
        prepare: impl Fn(&mut Option<Focused>) -> Place + Send + 'static,
        report: impl Fn(Option<Focused>) + Send + 'static,
        failed: impl Fn(anyhow::Error) + Send + 'static,
    ) -> Result<Self> {
        ensure!(
            !gamescope::reserved(),
            "the game has no private accessibility bus"
        );
        let (requests, changes) = bounded(1);
        let (tap, taps) = bounded(1);
        let watcher = Self {
            requests,
            revision: Arc::default(),
            tap,
        };
        let revision = watcher.revision.clone();
        std::thread::Builder::new()
            .name("text-focus".into())
            .spawn(move || {
                future::block_on(async {
                    let mut next = changes.recv().await;
                    while let Ok((id, request)) = next {
                        // Changing requests also cancels a call to a hung application and drops
                        // the private bus connection, removing all its event registrations.
                        let watch = async {
                            if let Watch::On { max_text, touch } = request {
                                let result = follow(max_text, touch, &taps, &prepare, |field| {
                                    let current =
                                        revision.lock().unwrap_or_else(PoisonError::into_inner);
                                    if *current == id {
                                        report(field);
                                    }
                                })
                                .await;
                                if let Err(error) = result {
                                    let current =
                                        revision.lock().unwrap_or_else(PoisonError::into_inner);
                                    if *current == id {
                                        failed(error);
                                    }
                                }
                            }
                            future::pending().await
                        };
                        next = future::or(changes.recv(), watch).await;
                    }
                });
            })
            .context("starting the accessibility watcher")?;
        TAPS.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(watcher.tap.clone());
        watcher.set(Watch::On { max_text, touch });
        Ok(watcher)
    }

    pub fn set(&self, watch: Watch) {
        let mut id = self.revision.lock().unwrap_or_else(PoisonError::into_inner);
        *id = id.wrapping_add(1);
        let _ = self.requests.force_send((*id, watch));
    }
}
impl Drop for FocusWatch {
    fn drop(&mut self) {
        self.set(Watch::Off);
        self.requests.close();
        TAPS.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|t| !t.same_channel(&self.tap));
    }
}

const REGISTRY: &str = "org.a11y.atspi.Registry";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const OBJECT: &str = "org.a11y.atspi.Event.Object";
const ROOT: &str = "/org/a11y/atspi/accessible/root";

async fn connect() -> Result<Connection> {
    let address = if let Ok(address) = std::env::var("AT_SPI_BUS_ADDRESS") {
        address
    } else {
        let session = Builder::session()?
            .method_timeout(Duration::from_secs(2))
            .build()
            .await?;
        Proxy::new(&session, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus")
            .await?
            .call::<_, _, String>("GetAddress", &())
            .await?
    };
    Ok(Builder::address(address.as_str())?
        .method_timeout(Duration::from_millis(300))
        .build()
        .await?)
}

async fn follow(
    max_text: usize,
    touch: bool,
    taps: &Receiver<[i32; 2]>,
    prepare: impl Fn(&mut Option<Focused>) -> Place,
    report: impl Fn(Option<Focused>),
) -> Result<()> {
    ensure!(
        !gamescope::reserved(),
        "the game has no private accessibility bus"
    );
    let bus = connect()
        .await
        .context("opening the desktop accessibility bus")?;
    let mut rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(OBJECT)?;
    if !touch && max_text == 0 {
        rule = rule.member("StateChanged")?;
    }
    let mut signals = MessageStream::for_match_rule(rule.build(), &bus, Some(128)).await?;
    let registry = Proxy::new(&bus, REGISTRY, "/org/a11y/atspi/registry", REGISTRY).await?;
    for (event, wanted) in [
        ("Object:StateChanged:focused", true),
        ("Object:BoundsChanged", touch),
        ("Object:TextCaretMoved", max_text != 0),
        ("Object:TextSelectionChanged", max_text != 0),
    ] {
        if wanted {
            registry
                .call::<_, _, ()>("RegisterEvent", &(event, Vec::<&str>::new(), ""))
                .await?;
        }
    }

    let mut focus = initial(&bus).await;
    let mut due = Some(Instant::now());
    let mut retry = true;
    let mut last_bounds = None;
    loop {
        let refresh = async {
            if let Some(at) = due {
                Timer::at(at).await;
            } else {
                future::pending::<()>().await;
            }
            Ok(None)
        };
        let update = async {
            let tap = async {
                if !touch {
                    future::pending::<()>().await;
                }
                let point = taps.recv().await?;
                Ok(last_bounds.is_none_or(|old| !text_input::holds(old, point)))
            };
            let signal = async {
                let message = signals
                    .next()
                    .await
                    .context("the accessibility bus closed")??;
                Ok::<_, anyhow::Error>(changed(&message, &mut focus))
            };
            future::or(tap, signal).await.map(Some)
        };
        match future::or(refresh, update).await? {
            Some(false) => continue,
            Some(true) => {
                // One snapshot for a burst of caret, selection and bounds changes.
                due.get_or_insert_with(|| Instant::now() + INTERVAL);
                retry = true;
            }
            None => {
                ensure!(
                    !gamescope::reserved(),
                    "the desktop is no longer being streamed"
                );
                let mut field = match &focus {
                    Some(object) => snapshot(&bus, object, touch, max_text).await.ok(),
                    None => None,
                };
                ensure!(
                    !gamescope::reserved(),
                    "the desktop is no longer being streamed"
                );
                due = (matches!(prepare(&mut field), Place::Unknown) && retry)
                    .then(|| Instant::now() + INTERVAL * 2);
                retry = false;
                if due.is_none() {
                    last_bounds = field.as_ref().and_then(|f| f.bounds);
                    report(field);
                }
            }
        }
    }
}

type Object = (String, OwnedObjectPath);

fn changed(message: &Message, focus: &mut Option<Object>) -> bool {
    let header = message.header();
    let (Some(sender), Some(path), Some(member)) =
        (header.sender(), header.path(), header.member())
    else {
        return false;
    };
    let same = focus.as_ref().is_some_and(|(name, current)| {
        name == sender.as_str() && current.as_str() == path.as_str()
    });
    match member.as_str() {
        "StateChanged" => {
            // AT-SPI and Qt agree on the prefix. The trailing metadata differs.
            let Ok(("focused", gained)) = message.body().deserialize_unchecked::<(&str, i32)>()
            else {
                return false;
            };
            if gained != 0 {
                *focus = Some((sender.to_string(), path.clone().into()));
            } else if same {
                *focus = None;
            } else {
                return false;
            }
            true
        }
        "BoundsChanged" | "TextCaretMoved" | "TextSelectionChanged" | "TextChanged" => same,
        _ => false,
    }
}

// AT-SPI state bits from atspi-constants.h.
const EDITABLE: u32 = 1 << 7;
const FOCUSED: u32 = 1 << 12;
const MULTILINE: u32 = 1 << 17;
const READ_ONLY_HI: u32 = 1 << (43 - 32);

/// Ask each toolkit for its focused object once, without walking entire accessibility trees.
/// Toolkits without Collection support are followed from their first focus signal.
async fn initial(bus: &Connection) -> Option<Object> {
    let query = async {
        let root = Proxy::new(bus, REGISTRY, ROOT, ACCESSIBLE).await.ok()?;
        let apps: Vec<Object> = root.call("GetChildren", &()).await.ok()?;
        // Collection.GetMatches uses signed bit sets, unlike Accessible.GetState.
        let rule = (
            vec![FOCUSED as i32, 0],
            1,
            HashMap::<&str, &str>::new(),
            0,
            vec![0_i32; 4],
            0,
            Vec::<&str>::new(),
            0,
            false,
        );
        for (name, path) in apps {
            let Ok(app) = Proxy::new(bus, name, path, "org.a11y.atspi.Collection").await else {
                continue;
            };
            if let Ok(mut matches) = app
                .call::<_, _, Vec<Object>>("GetMatches", &(&rule, 1_u32, 1_i32, true))
                .await
                && let Some(object) = matches.pop()
            {
                return Some(object);
            }
        }
        None
    };
    future::or(query, async {
        Timer::after(Duration::from_millis(200)).await;
        None
    })
    .await
}

/// Do not cache AT-SPI properties. Most toolkits do not send PropertiesChanged, and
/// an automatic GetAll would read properties the client never requested.
async fn proxy<'a>(
    bus: &Connection,
    (name, path): &'a Object,
    interface: &'static str,
) -> zbus::Result<Proxy<'a>> {
    zbus::proxy::Builder::<Proxy<'a>>::new(bus)
        .destination(name.as_str())?
        .path(path.as_str())?
        .interface(interface)?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

async fn snapshot(
    bus: &Connection,
    object: &Object,
    touch: bool,
    max_text: usize,
) -> Result<Focused> {
    let accessible = proxy(bus, object, ACCESSIBLE).await?;
    let state: Vec<u32> = accessible.call("GetState", &()).await?;
    let &[lo, hi, ..] = state.as_slice() else {
        anyhow::bail!("missing accessibility state")
    };
    ensure!(
        lo & FOCUSED != 0 && hi & READ_ONLY_HI == 0,
        "not an active field"
    );
    let role: u32 = accessible.call("GetRole", &()).await?;
    // Terminals take keys, but their scrollback must never become surrounding text.
    let terminal = role == 60;
    ensure!(terminal || lo & EDITABLE != 0, "not an editable field");
    let name = accessible.get_property::<String>("Name").await;
    let attrs = accessible
        .call::<_, _, HashMap<String, String>>("GetAttributes", &())
        .await;
    let may_read = !terminal && max_text > 0 && name.is_ok() && attrs.is_ok();
    let element = describe(
        lo,
        role,
        name.unwrap_or_default(),
        attrs.unwrap_or_default(),
    );
    let field = text_input::classify(&element).context("not a text field")?;
    let mut hash = DefaultHasher::new();
    object.hash(&mut hash);
    Ok(Focused {
        field,
        element: (hash.finish() as u32).max(1),
        surrounding: if may_read && !field.sensitive {
            surrounding(bus, object, max_text).await.ok()
        } else {
            None
        },
        bounds: if touch {
            bounds(bus, object).await.ok()
        } else {
            None
        },
        rect: None,
    })
}

fn describe(
    state: u32,
    role: u32,
    name: String,
    mut attrs: HashMap<String, String>,
) -> FocusedElement {
    let mut get = |key| attrs.remove(key).unwrap_or_default();
    let kind = get("text-input-type").to_ascii_lowercase();
    let purpose = get("input-purpose").to_ascii_lowercase();
    let password = role == 40
        || matches!(kind.as_str(), "password" | "hidden" | "pin")
        || matches!(purpose.as_str(), "password" | "pin" | "sensitive")
        || get("autocomplete")
            .to_ascii_lowercase()
            .contains("password")
        || get("input-type").eq_ignore_ascii_case("password");
    FocusedElement {
        control_type: if role == 52 || kind == "number" {
            control_type::SPINNER
        } else if state & MULTILINE != 0 {
            control_type::DOCUMENT
        } else {
            control_type::EDIT
        },
        name,
        password,
        enabled: true,
        read_only: Some(false),
        automation_id: get("id"),
        class_name: get("class"),
        localized_type: format!("{kind} {purpose} {}", get("placeholder-text")),
        aria_role: get("xml-roles"),
        ..Default::default()
    }
}

async fn bounds(bus: &Connection, object: &Object) -> Result<[i32; 4]> {
    let component = proxy(bus, object, "org.a11y.atspi.Component").await?;
    let (x, y, w, h): (i32, i32, i32, i32) = component.call("GetExtents", &(0_u32,)).await?;
    ensure!(
        w > 0 && h > 0 && x != i32::MIN && y != i32::MIN,
        "no screen coordinates"
    );
    Ok([x, y, x.saturating_add(w), y.saturating_add(h)])
}

async fn surrounding(bus: &Connection, object: &Object, limit: usize) -> Result<Surrounding> {
    let field = proxy(bus, object, "org.a11y.atspi.Text").await?;
    let count: i32 = field.get_property("CharacterCount").await?;
    ensure!(count >= 0, "no character count");
    let (a, b): (i32, i32) = if field
        .call::<_, _, i32>("GetNSelections", &())
        .await
        .unwrap_or(0)
        > 0
    {
        field.call("GetSelection", &(0_i32,)).await?
    } else {
        let caret = field.get_property("CaretOffset").await?;
        (caret, caret)
    };
    ensure!(
        (0..=count).contains(&a) && (0..=count).contains(&b),
        "invalid text selection"
    );
    let radius = limit.min(usize::from(MAX_TEXT_BYTES)) as i32;
    let from = (a.min(b) - radius).max(0);
    let to = a.min(b).saturating_add(radius).min(count);
    let text: String = field.call("GetText", &(from, to)).await?;
    // AT-SPI counts Unicode characters. The protocol measures UTF-16 code units.
    let units = |pos| {
        text.chars()
            .take((pos - from) as usize)
            .map(char::len_utf16)
            .sum()
    };
    Ok(Surrounding {
        selection: Some((units(a), units(b))),
        text,
    })
}

#[test]
fn password_roles_and_input_hints_override_ordinary_edit_controls() {
    use text_input::InputType;
    for (role, kind, expected) in [
        (40, "text", InputType::Password),
        (79, "password", InputType::Password),
        (52, "text", InputType::Number),
        (79, "email", InputType::Email),
    ] {
        let attrs = HashMap::from([("text-input-type".into(), kind.into())]);
        let field = text_input::classify(&describe(EDITABLE, role, String::new(), attrs)).unwrap();
        assert_eq!(field.input_type, expected);
        assert_eq!(field.sensitive, expected == InputType::Password);
    }
}
