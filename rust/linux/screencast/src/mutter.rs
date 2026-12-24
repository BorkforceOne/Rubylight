//! GNOME's Mutter screen cast interface. Window capture uses only the exact
//! window reported by the explicitly enabled Rubylight Shell extension.
use crate::{Cast, Error, Options};
use std::{collections::HashMap, sync::mpsc, time::Duration};
use zbus::{
    blocking::{Connection, Proxy, connection::Builder, fdo::DBusProxy},
    names::OwnedUniqueName,
    zvariant::{OwnedObjectPath, Value},
};

const NAME: &str = "org.gnome.Mutter.ScreenCast";
const SESSION: &str = "org.gnome.Mutter.ScreenCast.Session";
struct Session {
    connection: Connection,
    owner: OwnedUniqueName,
    path: OwnedObjectPath,
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = Proxy::new(
            &self.connection,
            self.owner.as_str(),
            self.path.as_ref(),
            SESSION,
        )
        .and_then(|session| session.call::<_, _, ()>("Stop", &()));
        // Wake a pending signal reader if the compositor never started the stream.
        let _ = self.connection.clone().close();
    }
}

pub(crate) fn cast(options: &Options) -> Result<Cast, Error> {
    open(options, None)
}

pub(crate) fn window(options: &Options, token: u64) -> Result<Cast, Error> {
    open(options, Some(token))
}

fn open(options: &Options, token: Option<u64>) -> Result<Cast, Error> {
    let connection = Builder::session()
        .map_err(|_| Error::Unsupported)?
        .method_timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| Error::Unsupported)?;
    let bus = DBusProxy::new(&connection)?;
    let owner = bus
        .get_name_owner(NAME.try_into().map_err(|_| Error::Unsupported)?)
        .map_err(|_| Error::Unsupported)?;
    let window = if let Some(token) = token {
        // GNOME Shell runs inside the compositor. Resolve on the same unique bus
        // owner as RecordWindow. A restarted Shell cannot inherit an old token.
        let shell = bus
            .get_name_owner(
                "org.gnome.Shell"
                    .try_into()
                    .map_err(|_| Error::Unsupported)?,
            )
            .map_err(|_| Error::Unsupported)?;
        if shell != owner {
            return Err(Error::Lost(
                "GNOME Shell no longer owns this capture service".into(),
            ));
        }
        let windows = Proxy::new(
            &connection,
            owner.as_str(),
            "/org/rubylight/Windows",
            "org.rubylight.Windows",
        )?;
        let id: u64 = windows.call("ResolveWindow", &(format!("{token:016x}"),))?;
        if id == 0 {
            return Err(Error::Lost("the selected GNOME window is gone".into()));
        }
        Some(id)
    } else {
        None
    };
    let service = Proxy::new(
        &connection,
        owner.clone(),
        "/org/gnome/Mutter/ScreenCast",
        NAME,
    )?;
    let path: OwnedObjectPath =
        service.call("CreateSession", &(HashMap::<&str, Value<'_>>::new(),))?;
    let session = Session {
        connection,
        owner,
        path,
    };
    let proxy = Proxy::new(
        &session.connection,
        session.owner.clone(),
        session.path.clone(),
        SESSION,
    )?;
    // Mutter takes 0 for hidden, 1 for embedded and 2 for PipeWire metadata.
    let pointer = if options.metadata() {
        2
    } else {
        u32::from(options.cursor)
    };
    let mut mode = HashMap::from([("cursor-mode", Value::from(pointer))]);
    let stream: OwnedObjectPath = if let Some(id) = window {
        // Mutter chooses the focused window if this property is absent or not a uint64.
        mode.insert("window-id", Value::from(id));
        proxy.call("RecordWindow", &(mode,))?
    } else {
        proxy.call(
            "RecordMonitor",
            &(options.output.as_deref().unwrap_or(""), mode),
        )?
    };
    let stream = Proxy::new(
        &session.connection,
        session.owner.clone(),
        stream,
        "org.gnome.Mutter.ScreenCast.Stream",
    )?;
    let mut added = stream.receive_signal("PipeWireStreamAdded")?;
    proxy.call::<_, _, ()>("Start", &())?;
    let (say, heard) = mpsc::channel();
    std::thread::spawn(move || {
        let node = added
            .next()
            .and_then(|message| message.body().deserialize::<u32>().ok());
        let _ = say.send(node);
    });
    let node = heard
        .recv_timeout(Duration::from_secs(5))
        .ok()
        .flatten()
        .ok_or_else(|| Error::Refused("GNOME started no stream".into()))?;
    Ok(Cast {
        remote: None,
        node,
        metadata: options.metadata(),
        size: None,
        _session: Box::new(session),
    })
}
