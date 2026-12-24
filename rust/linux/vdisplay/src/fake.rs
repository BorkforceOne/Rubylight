//! One virtual monitor for the consumer tests. A socket provides the real poll descriptor
//! and a memfd carries pixels through the same export and mapping path as the kernel.
use super::*;
use std::io::Write;
use std::os::{fd::FromRawFd, unix::net::UnixDatagram};
use std::sync::Mutex;

#[derive(Default)]
struct Slot {
    config: Option<DisplayConfig>,
    owned: bool,
    state: State,
    changed: bool,
    cursor: Cursor,
    cursor_changed: bool,
    sequence: u64,
    consumed: u64,
    newest: Option<Arc<OwnedFd>>,
    held: Vec<(u64, Arc<OwnedFd>)>,
}

impl Slot {
    fn ready(&self) -> Ready {
        Ready {
            frame: self.sequence > self.consumed
                && !self.state.properties.contains(Properties::STANDBY),
            state: self.changed || self.cursor_changed,
            gone: self.config.is_none(),
        }
    }
}

struct Panel {
    slot: Mutex<Slot>,
    read: UnixDatagram,
    write: UnixDatagram,
}

impl Panel {
    fn update<T>(&self, change: impl FnOnce(&mut Slot) -> T) -> T {
        let mut slot = self.slot.lock().unwrap();
        let was_ready = slot.ready().any();
        let result = change(&mut slot);
        match (was_ready, slot.ready().any()) {
            (false, true) => {
                self.write.send(&[1]).unwrap();
            }
            (true, false) => {
                self.read.recv(&mut [0]).unwrap();
            }
            _ => {}
        }
        result
    }
}

#[derive(Clone)]
pub(super) struct FakeDriver(Arc<Panel>);

impl FakeDriver {
    pub fn new() -> Self {
        let (read, write) = UnixDatagram::pair().unwrap();
        read.set_nonblocking(true).unwrap();
        // An unplugged monitor is readable until the first create.
        write.send(&[1]).unwrap();
        Self(Arc::new(Panel {
            slot: Mutex::default(),
            read,
            write,
        }))
    }

    pub fn driver(&self) -> Driver {
        Driver {
            ops: Arc::new(self.clone()),
        }
    }

    pub fn show(&self, [r, g, b]: [u8; 3]) {
        self.0.update(|slot| {
            let mode = slot.config.as_ref().unwrap().modes[0];
            // SAFETY: a constant C string and ownership of the returned descriptor.
            let fd = unsafe { libc::memfd_create(c"picture".as_ptr(), libc::MFD_CLOEXEC) };
            assert!(fd >= 0);
            // SAFETY: fd is freshly allocated above and unused elsewhere.
            let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
            file.write_all(&[b, g, r, 255].repeat((mode.width * mode.height) as usize))
                .unwrap();
            slot.newest = Some(Arc::new(file.into()));
            slot.sequence += 1;
        });
    }

    pub fn set_cursor(&self, x: i32, y: i32, image: CursorImage) {
        self.0.update(|slot| {
            slot.cursor = Cursor {
                serial: slot.cursor.serial + 1,
                image_serial: slot.cursor.image_serial + 1,
                visible: true,
                x,
                y,
                image: Some(image),
                ..Cursor::default()
            };
            slot.cursor_changed = true;
        });
    }

    pub fn unplug(&self) {
        self.0.update(|slot| slot.config = None);
    }
}

impl DriverOps for FakeDriver {
    fn info(&self) -> &DriverInfo {
        unreachable!("these consumer tests do not probe the kernel")
    }

    fn create(&self, config: &DisplayConfig) -> Result<Display> {
        self.0.update(|slot| {
            if slot.owned {
                return Err(Error::IdentityInUse);
            }
            let reattached = slot
                .config
                .as_ref()
                .is_some_and(|old| old.identity == config.identity);
            if !reattached {
                let generation = slot.state.generation + 1;
                *slot = Slot::default();
                slot.state.generation = generation;
            }
            slot.config = Some(config.clone());
            slot.state.properties = config.properties;
            slot.owned = true;
            let id = DisplayId {
                connector: "Virtual-1".into(),
                slot: 1,
                generation: slot.state.generation,
                reattached,
                ..DisplayId::default()
            };
            Ok(Display::from_ops(
                id,
                Box::new(Handle {
                    panel: self.0.clone(),
                }),
            ))
        })
    }

    fn list(&self) -> Result<Vec<ListedDisplay>> {
        let slot = self.0.slot.lock().unwrap();
        let Some(config) = &slot.config else {
            return Ok(vec![]);
        };
        Ok(vec![ListedDisplay {
            display_id: 0,
            slot: 1,
            connector_id: 0,
            connector: "Virtual-1".into(),
            name: config.name.clone(),
            uid: 0,
            identity: config.identity,
            owned: slot.owned,
            active: slot.state.active,
            grace_left: (!slot.owned).then_some(config.grace),
        }])
    }
}

struct Handle {
    panel: Arc<Panel>,
}
impl Drop for Handle {
    fn drop(&mut self) {
        self.panel.update(|slot| {
            slot.owned = false;
            if slot
                .config
                .as_ref()
                .is_some_and(|config| config.grace.is_zero())
            {
                slot.config = None;
            }
        });
    }
}
impl DisplayOps for Handle {
    fn poll_fd(&self) -> BorrowedFd<'_> {
        self.panel.read.as_fd()
    }

    fn wait(&self, timeout: Option<Duration>) -> Result<Ready> {
        map::poll(self.poll_fd(), libc::POLLIN, timeout)?;
        Ok(self.panel.slot.lock().unwrap().ready())
    }

    fn acquire(&self, repeat: bool) -> Result<Option<RawFrame>> {
        self.panel.update(|slot| {
            let mode = slot.config.as_ref().ok_or(Error::Gone)?.modes[0];
            let Some(frame) = &slot.newest else {
                return Ok(None);
            };
            let sequence = slot.sequence;
            let repeated = sequence == slot.consumed;
            if repeated && !repeat {
                return Ok(None);
            }
            let info = FrameInfo {
                sequence,
                generation: slot.state.generation,
                buffer_id: sequence,
                dropped: sequence.saturating_sub(slot.consumed + 1),
                after_modeset: slot.consumed == 0,
                full_damage: true,
                repeated,
                width: mode.width,
                height: mode.height,
                fourcc: u32::from_le_bytes(*b"XR24"),
                modifier: Some(0),
                planes: vec![Plane {
                    offset: 0,
                    stride: mode.width * 4,
                }],
                ..FrameInfo::default()
            };
            slot.consumed = sequence;
            slot.held.push((sequence, frame.clone()));
            Ok(Some(RawFrame { info, fence: None }))
        })
    }

    fn export(&self, info: &FrameInfo) -> Result<Vec<OwnedFd>> {
        let slot = self.panel.slot.lock().unwrap();
        let (_, memory) = slot
            .held
            .iter()
            .find(|(seq, _)| *seq == info.sequence)
            .unwrap();
        Ok(vec![memory.try_clone().unwrap()])
    }

    fn release(&self, sequence: u64, _: Option<BorrowedFd<'_>>) -> Result<Released> {
        let mut slot = self.panel.slot.lock().unwrap();
        let at = slot
            .held
            .iter()
            .position(|(seq, _)| *seq == sequence)
            .unwrap();
        slot.held.swap_remove(at);
        Ok(Released {
            overrun: slot.sequence > sequence,
        })
    }

    fn configure(&self, change: &Reconfigure) -> Result<()> {
        self.panel.update(|slot| {
            slot.state.properties = change.properties.unwrap();
            slot.changed = true;
        });
        Ok(())
    }

    fn state(&self) -> Result<State> {
        Ok(self.panel.update(|slot| {
            slot.changed = false;
            slot.state
        }))
    }

    fn cursor(&self, known_image: u64) -> Result<Cursor> {
        Ok(self.panel.update(|slot| {
            slot.cursor_changed = false;
            let mut cursor = slot.cursor.clone();
            if cursor.image_serial == known_image {
                cursor.image = None;
            }
            cursor
        }))
    }

    fn color(&self) -> Result<Color> {
        Ok(Color::default())
    }
    fn phase(&self, _: Option<&PhaseRequest>) -> Result<Phase> {
        Ok(Phase::default())
    }
    fn stats(&self) -> Result<Stats> {
        Ok(Stats::default())
    }
    fn destroy(&self) -> Result<()> {
        self.panel.update(|slot| slot.config = None);
        Ok(())
    }
}
