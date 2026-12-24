//! SDL is optional and used only on the main thread of the prompt helper.
//! One CPU-drawn texture and a logical viewport keep taps aligned at any DPI.
use anyhow::{Result, ensure};
use butterpollo_session::{
    couch_menu_model::pairing::{Panel, SIZE, hit_test},
    pairing_popup::{
        Direction, PinPopupState, PopupFocus, PopupInput, PopupOutcome, decode_xinput,
        xinput_bits as bits,
    },
};
use sdl3_sys::everything::*;
use std::{
    collections::HashMap,
    ffi::{c_char, c_void},
    ptr::null,
    time::{Duration, Instant},
};

// Check each symbol against the headers in sdl3-sys without linking SDL into
// the streaming host. All these entry points are available since SDL 3.2.
macro_rules! api {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        $(const _: unsafe extern "C" fn($($arg),*) $(-> $ret)? = $name;)*
        #[allow(non_snake_case)]
        struct Sdl {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            _lib: libloading::Library,
        }
        impl Sdl {
            fn load() -> Result<Self> {
                // SAFETY: the declarations are checked above. The library
                // lives through SDL_Quit and the final use of every pointer.
                unsafe {
                    let lib = libloading::Library::new("libSDL3.so.0")?;
                    Ok(Self {
                        $($name: *lib.get(concat!(stringify!($name), "\0").as_bytes())?,)*
                        _lib: lib,
                    })
                }
            }
        }
    };
}

api! {
    SDL_Init(SDL_InitFlags) -> bool;
    SDL_Quit();
    SDL_GetPrimaryDisplay() -> SDL_DisplayID;
    SDL_GetDisplayBounds(SDL_DisplayID, *mut SDL_Rect) -> bool;
    SDL_CreateWindow(*const c_char, i32, i32, SDL_WindowFlags) -> *mut SDL_Window;
    SDL_PumpEvents();
    SDL_GetKeyboardFocus() -> *mut SDL_Window;
    SDL_GetWindowFlags(*mut SDL_Window) -> SDL_WindowFlags;
    SDL_CreateRenderer(*mut SDL_Window, *const c_char) -> *mut SDL_Renderer;
    SDL_SetRenderLogicalPresentation(*mut SDL_Renderer, i32, i32, SDL_RendererLogicalPresentation) -> bool;
    SDL_CreateTexture(*mut SDL_Renderer, SDL_PixelFormat, SDL_TextureAccess, i32, i32) -> *mut SDL_Texture;
    SDL_UpdateTexture(*mut SDL_Texture, *const SDL_Rect, *const c_void, i32) -> bool;
    SDL_RenderClear(*mut SDL_Renderer) -> bool;
    SDL_RenderTexture(*mut SDL_Renderer, *mut SDL_Texture, *const SDL_FRect, *const SDL_FRect) -> bool;
    SDL_RenderPresent(*mut SDL_Renderer) -> bool;
    SDL_WaitEventTimeout(*mut SDL_Event, i32) -> bool;
    SDL_ConvertEventToRenderCoordinates(*mut SDL_Renderer, *mut SDL_Event) -> bool;
    SDL_OpenGamepad(SDL_JoystickID) -> *mut SDL_Gamepad;
    SDL_CloseGamepad(*mut SDL_Gamepad);
    SDL_GetGamepadButton(*mut SDL_Gamepad, SDL_GamepadButton) -> bool;
    SDL_GetGamepadAxis(*mut SDL_Gamepad, SDL_GamepadAxis) -> i16;
}

impl Drop for Sdl {
    fn drop(&mut self) {
        // SAFETY: the helper owns this one SDL lifetime and all its resources.
        unsafe { (self.SDL_Quit)() }
    }
}

const BORDER: i32 = 32;

pub(super) fn available() -> bool {
    // The host never initializes SDL or opens a display on a status query.
    // SAFETY: load the same fixed local soname as the helper, call no symbols.
    unsafe { libloading::Library::new("libSDL3.so.0").is_ok() }
}

pub(super) struct Screen {
    sdl: Sdl,
    window: *mut SDL_Window,
    renderer: *mut SDL_Renderer,
    texture: *mut SDL_Texture,
    bounds: SDL_FRect,
    login: zbus::blocking::Proxy<'static>,
    opened: Instant,
    pub focused: bool,
}

impl Screen {
    pub fn open(title: &std::ffi::CStr, [w, h]: [i32; 2]) -> Result<Self> {
        let login = crate::process::login_session()?;
        // Populate the proxy cache and listen for changes before drawing. The
        // event loop below never waits on the bus and treats invalidation as loss.
        ensure!(
            login.get_property::<bool>("Active")? && !login.get_property::<bool>("LockedHint")?
        );
        let sdl = Sdl::load()?;

        let bounds = SDL_FRect {
            x: BORDER as f32,
            y: BORDER as f32,
            w: w as f32,
            h: h as f32,
        };
        // SAFETY: run only in the foreground helper. SDL owns these non-null
        // handles until SDL_Quit. Read each event union member only for its tag.
        unsafe {
            ensure!((sdl.SDL_Init)(SDL_INIT_VIDEO));
            // An unmanaged X11 screen may have no window manager to resize us.
            let mut screen = SDL_Rect::default();
            ensure!((sdl.SDL_GetDisplayBounds)(
                (sdl.SDL_GetPrimaryDisplay)(),
                &mut screen
            ));
            let window =
                (sdl.SDL_CreateWindow)(title.as_ptr(), screen.w, screen.h, SDL_WINDOW_FULLSCREEN);
            ensure!(!window.is_null());
            let renderer = (sdl.SDL_CreateRenderer)(window, null());
            ensure!(!renderer.is_null());
            ensure!((sdl.SDL_SetRenderLogicalPresentation)(
                renderer,
                w + 2 * BORDER,
                h + 2 * BORDER,
                SDL_LOGICAL_PRESENTATION_LETTERBOX
            ));
            let texture = (sdl.SDL_CreateTexture)(
                renderer,
                SDL_PIXELFORMAT_RGBA32,
                SDL_TEXTUREACCESS_STATIC,
                w,
                h,
            );
            ensure!(!texture.is_null());

            Ok(Self {
                sdl,
                window,
                renderer,
                texture,
                bounds,
                login,
                opened: Instant::now(),
                focused: false,
            })
        }
    }

    pub fn draw(&self, rgba: &[u8]) -> Result<()> {
        let w = self.bounds.w as i32;
        ensure!(rgba.len() == (w * self.bounds.h as i32 * 4) as usize);
        let sdl = &self.sdl;
        // SAFETY: the pixel buffer has the checked full texture size. All
        // pointers belong to this helper's live SDL instance.
        unsafe {
            ensure!(
                (sdl.SDL_UpdateTexture)(self.texture, null(), rgba.as_ptr().cast(), w * 4)
                    && (sdl.SDL_RenderClear)(self.renderer)
                    && (sdl.SDL_RenderTexture)(self.renderer, self.texture, null(), &self.bounds)
                    && (sdl.SDL_RenderPresent)(self.renderer)
            );
        }
        Ok(())
    }

    pub fn still_focused(&self) -> bool {
        // SAFETY: refresh the compositor state before consuming a local
        // confirmation. The screen and its SDL instance are both live.
        unsafe {
            (self.sdl.SDL_PumpEvents)();
        }
        self.focused && self.visible_focus()
    }

    fn visible_focus(&self) -> bool {
        // SAFETY: the screen owns this window until SDL_Quit.
        unsafe {
            let flags = (self.sdl.SDL_GetWindowFlags)(self.window);
            (self.sdl.SDL_GetKeyboardFocus)() == self.window
                && flags.0 & (SDL_WINDOW_HIDDEN | SDL_WINDOW_MINIMIZED | SDL_WINDOW_OCCLUDED).0 == 0
        }
    }

    pub fn next(&mut self, timeout: i32) -> Result<(SDL_EventType, SDL_Event)> {
        let mut event = SDL_Event::default();
        // SAFETY: the event queue is read on the SDL main thread.
        let kind = unsafe {
            if (self.sdl.SDL_WaitEventTimeout)(&mut event, timeout) {
                SDL_EventType(event.r#type)
            } else {
                SDL_EventType(0)
            }
        };
        let active = self.visible_focus();
        if self.login.cached_property::<bool>("Active")? != Some(true)
            || self.login.cached_property::<bool>("LockedHint")? != Some(false)
            || (self.focused && !active)
            || (!self.focused && self.opened.elapsed() > Duration::from_secs(5))
            || matches!(
                kind,
                SDL_EVENT_QUIT
                    | SDL_EVENT_WINDOW_CLOSE_REQUESTED
                    | SDL_EVENT_WINDOW_MINIMIZED
                    | SDL_EVENT_WINDOW_FOCUS_LOST
            )
        {
            return Ok((SDL_EVENT_QUIT, event));
        }
        if active && kind == SDL_EVENT_WINDOW_FOCUS_GAINED {
            self.focused = true;
        }
        Ok((kind, event))
    }
}

pub(super) fn run(state: &mut PinPopupState) -> Result<PopupOutcome> {
    let mut screen = Screen::open(c"Rubylight Pairing", SIZE)?;
    let mut panel = Panel::new(&state.device_name, &state.source);
    let mut pointer = Pointer::default();
    let mut pads = HashMap::<SDL_JoystickID, Pad>::new();
    let mut frame = None;
    // SAFETY: all handles are owned by this screen. Each event union
    // member is read only after checking its corresponding event type.
    unsafe {
        // A missing controller subsystem must not prevent keyboard or touch use.
        (screen.sdl.SDL_Init)(SDL_INIT_GAMEPAD);
        loop {
            let now = Instant::now();
            if let Some(outcome) = state.handle(PopupInput::Tick(now)) {
                return Ok(outcome);
            }
            let view = (state.focus, state.len(), state.remaining_seconds(now));

            if frame != Some(view) {
                screen.draw(panel.draw(view.0, view.1, view.2))?;
                frame = Some(view);
            }
            let (kind, mut event) = screen.next(150)?;
            let sdl = &screen.sdl;
            let input = match kind {
                SDL_EVENT_QUIT => return Ok(PopupOutcome::Cancelled),
                SDL_EVENT_WINDOW_EXPOSED | SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED => {
                    frame = None;
                    continue;
                }
                SDL_EVENT_WINDOW_FOCUS_GAINED if screen.focused => {
                    for pad in pads.values_mut() {
                        pad.sample(sdl, false);
                    }
                    continue;
                }
                SDL_EVENT_GAMEPAD_ADDED => {
                    let id = event.gdevice.which;
                    let raw = (sdl.SDL_OpenGamepad)(id);
                    if !raw.is_null() {
                        let mut pad = Pad {
                            raw,
                            buttons: 0,
                            stick: None,
                        };
                        pad.sample(sdl, false);
                        pads.insert(id, pad);
                    }
                    continue;
                }
                SDL_EVENT_GAMEPAD_REMOVED => {
                    if let Some(pad) = pads.remove(&event.gdevice.which) {
                        (sdl.SDL_CloseGamepad)(pad.raw);
                    }
                    continue;
                }
                _ if !screen.focused => continue,
                SDL_EVENT_KEY_DOWN => keyboard(event.key, state),
                SDL_EVENT_GAMEPAD_BUTTON_DOWN
                | SDL_EVENT_GAMEPAD_BUTTON_UP
                | SDL_EVENT_GAMEPAD_AXIS_MOTION => {
                    let id = if kind == SDL_EVENT_GAMEPAD_AXIS_MOTION {
                        event.gaxis.which
                    } else {
                        event.gbutton.which
                    };
                    pads.get_mut(&id)
                        .and_then(|pad| pad.sample(sdl, !state.is_empty()))
                }
                SDL_EVENT_MOUSE_BUTTON_DOWN
                | SDL_EVENT_MOUSE_BUTTON_UP
                | SDL_EVENT_FINGER_DOWN
                | SDL_EVENT_FINGER_UP
                | SDL_EVENT_FINGER_CANCELED => {
                    ensure!((sdl.SDL_ConvertEventToRenderCoordinates)(
                        screen.renderer,
                        &mut event
                    ));
                    pointer.input(&event, kind)
                }
                _ => None,
            };
            if let Some(input) = input
                && let Some(outcome) = state.handle(input)
            {
                return Ok(outcome);
            }
        }
    }
}

fn keyboard(key: SDL_KeyboardEvent, state: &PinPopupState) -> Option<PopupInput> {
    if key.repeat || key.r#mod.0 & (SDL_KMOD_CTRL | SDL_KMOD_ALT | SDL_KMOD_GUI).0 != 0 {
        return None;
    }
    use PopupInput::*;
    Some(match key.key {
        k if (SDLK_0..=SDLK_9).contains(&k) => Digit((k.0 - SDLK_0.0) as u8),
        k if (SDLK_KP_1..=SDLK_KP_9).contains(&k) => Digit((k.0 - SDLK_KP_1.0 + 1) as u8),
        SDLK_KP_0 => Digit(0),
        SDLK_BACKSPACE => Backspace,
        SDLK_DELETE => Clear,
        SDLK_ESCAPE => Cancel,
        SDLK_RETURN | SDLK_KP_ENTER if state.len() == 4 && state.focus != PopupFocus::Deny => {
            Submit
        }
        SDLK_SPACE | SDLK_RETURN | SDLK_KP_ENTER => Activate,
        SDLK_UP => Move(Direction::Up),
        SDLK_DOWN => Move(Direction::Down),
        SDLK_LEFT => Move(Direction::Left),
        SDLK_RIGHT => Move(Direction::Right),
        _ => return None,
    })
}

#[derive(Default)]
struct Pointer(Option<(Option<SDL_FingerID>, PopupFocus)>);

impl Pointer {
    unsafe fn input(&mut self, event: &SDL_Event, kind: SDL_EventType) -> Option<PopupInput> {
        // SAFETY: the caller checked the event tag and converted its coordinates.
        let (id, x, y, down) = unsafe {
            match kind {
                SDL_EVENT_MOUSE_BUTTON_DOWN | SDL_EVENT_MOUSE_BUTTON_UP => {
                    let button = event.button;
                    if button.button != SDL_BUTTON_LEFT as u8 || button.which == SDL_TOUCH_MOUSEID {
                        return None;
                    }
                    (None, button.x, button.y, button.down)
                }
                SDL_EVENT_FINGER_CANCELED => {
                    self.0 = None;
                    return None;
                }
                _ => {
                    let finger = event.tfinger;
                    (
                        Some(finger.fingerID),
                        finger.x,
                        finger.y,
                        kind == SDL_EVENT_FINGER_DOWN,
                    )
                }
            }
        };
        let target = hit_test(x - BORDER as f32, y - BORDER as f32).map(|key| (id, key));
        if down {
            self.0 = target;
            return None;
        }
        let pressed = self.0.take()?;
        (target == Some(pressed)).then_some(PopupInput::Tap(pressed.1))
    }
}

struct Pad {
    raw: *mut SDL_Gamepad,
    buttons: u16,
    stick: Option<Direction>,
}

impl Pad {
    // Snapshot once on attachment and focus gain to ignore already-held buttons.
    fn sample(&mut self, sdl: &Sdl, has_digits: bool) -> Option<PopupInput> {
        let mut buttons = 0;
        // SAFETY: this pad is open until its removal event or SDL_Quit.
        let (x, y) = unsafe {
            for (button, bit) in [
                (SDL_GAMEPAD_BUTTON_DPAD_UP, bits::DPAD_UP),
                (SDL_GAMEPAD_BUTTON_DPAD_DOWN, bits::DPAD_DOWN),
                (SDL_GAMEPAD_BUTTON_DPAD_LEFT, bits::DPAD_LEFT),
                (SDL_GAMEPAD_BUTTON_DPAD_RIGHT, bits::DPAD_RIGHT),
                (SDL_GAMEPAD_BUTTON_SOUTH, bits::A),
                (SDL_GAMEPAD_BUTTON_EAST, bits::B),
                (SDL_GAMEPAD_BUTTON_WEST, bits::X),
                (SDL_GAMEPAD_BUTTON_BACK, bits::BACK),
                (SDL_GAMEPAD_BUTTON_START, bits::START),
            ] {
                if (sdl.SDL_GetGamepadButton)(self.raw, button) {
                    buttons |= bit;
                }
            }
            (
                (sdl.SDL_GetGamepadAxis)(self.raw, SDL_GAMEPAD_AXIS_LEFTX),
                (sdl.SDL_GetGamepadAxis)(self.raw, SDL_GAMEPAD_AXIS_LEFTY).saturating_neg(),
            )
        };
        let (events, stick) = decode_xinput(self.buttons, buttons, x, y, self.stick, has_digits);
        self.buttons = buttons;
        self.stick = stick;
        events.first().copied()
    }
}
