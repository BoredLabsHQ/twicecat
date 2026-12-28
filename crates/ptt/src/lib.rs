//! Push-to-talk: turns a held key or button into "transmit on/off". Any one of
//! these held means transmit:
//! - a global key: watched on X11 and Windows (other applications still get it),
//!   grabbed on macOS, the GlobalShortcuts portal on Wayland;
//! - a global mouse button on X11, Windows and macOS (other applications still
//!   get its clicks);
//! - a gamepad button;
//! - the key or mouse button in Twicecat's own window, forwarded by the app: the
//!   only keyboard source in gamescope's game mode, and the only mouse source on
//!   Wayland.

use std::sync::{Arc, Mutex};

mod binding;
mod gamepad;
#[cfg(any(test, target_os = "windows"))]
mod held_poll;
mod hotkey;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod keys;
mod merge;
mod mouse;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "windows")]
mod win_hook;
#[cfg(target_os = "linux")]
mod x11_raw;

pub use binding::{BindingError, GamepadButton, Held, KeyBinding, MouseButton};
pub use merge::Source;

use merge::Merger;

/// Must match the desktop entry's file name (`packaging/linux`) and the window's
/// Wayland app ID.
pub const APP_ID: &str = "io.github.ga_lep.Twicecat";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PttEvent {
    Transmit(bool),
    /// `trigger` is what to press: the binding, or the key the user confirmed
    /// in the portal's dialog.
    Ready {
        source: Source,
        trigger: String,
    },
    /// A source could not start; the others still work.
    Unavailable {
        source: Source,
        reason: String,
    },
}

/// Receives the service's events. Called from the service's threads, in
/// order, with an internal lock held: keep it short (send on a channel).
pub type Sink = Arc<dyn Fn(PttEvent) + Send + Sync>;

/// The global keyboard mechanism of a session. Only `Hotkey` also has global
/// mouse buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardBackend {
    /// Wayland.
    Portal,
    /// X11, Windows and macOS.
    Hotkey,
    /// gamescope, or no display: only the window's own key and mouse button,
    /// and gamepads.
    WindowOnly,
}

impl KeyboardBackend {
    pub fn detect() -> Self {
        Self::for_session(|name| std::env::var(name).ok())
    }

    pub fn for_session(env: impl Fn(&str) -> Option<String>) -> Self {
        if !cfg!(target_os = "linux") {
            return Self::Hotkey;
        }
        let set = |name: &str| env(name).is_some_and(|v| !v.is_empty());
        let desktop = env("XDG_CURRENT_DESKTOP").unwrap_or_default();
        if desktop
            .split(':')
            .any(|d| d.eq_ignore_ascii_case("gamescope"))
        {
            // SteamOS game mode: X11 grabs on gamescope's Xwayland only see
            // focused windows.
            Self::WindowOnly
        } else if set("WAYLAND_DISPLAY")
            || env("XDG_SESSION_TYPE").is_some_and(|t| t.eq_ignore_ascii_case("wayland"))
        {
            Self::Portal
        } else if set("DISPLAY") {
            Self::Hotkey
        } else {
            Self::WindowOnly
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PttConfig {
    pub key: Option<KeyBinding>,
    pub mouse: Option<MouseButton>,
    pub gamepad: Option<GamepadButton>,
    pub keyboard: KeyboardBackend,
}

impl Default for PttConfig {
    fn default() -> Self {
        Self {
            key: None,
            mouse: None,
            gamepad: None,
            keyboard: KeyboardBackend::detect(),
        }
    }
}

pub(crate) struct Shared {
    merger: Mutex<Merger>,
    sink: Sink,
}

impl Shared {
    /// Calls the sink under the lock, so transitions reach it in order.
    pub(crate) fn report(&self, source: Source, pressed: bool) {
        let mut merger = self.merger.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(on) = merger.set(source, pressed) {
            (self.sink)(PttEvent::Transmit(on));
        }
    }

    pub(crate) fn notify(&self, event: PttEvent) {
        let _merger = self.merger.lock().unwrap_or_else(|e| e.into_inner());
        (self.sink)(event);
    }
}

/// Dropping it stops the sources and, if it was transmitting, reports
/// `Transmit(false)`.
///
/// Start and drop it on the app's main thread: on macOS global-hotkey and the
/// mouse monitor need it, and on Windows global-hotkey needs a message loop.
pub struct PttService {
    shared: Arc<Shared>,
    hotkeys: Option<hotkey::Hotkeys>,
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    keys: Option<keys::Listener>,
    #[cfg(target_os = "linux")]
    portal: Option<portal::Portal>,
    mouse: Option<mouse::Hook>,
    gamepads: Option<gamepad::Gamepads>,
}

impl PttService {
    /// The portal runs on `runtime`.
    pub fn start(config: PttConfig, runtime: &tokio::runtime::Handle, sink: Sink) -> Self {
        let shared = Arc::new(Shared {
            merger: Mutex::new(Merger::default()),
            sink,
        });
        let mut service = Self {
            shared: shared.clone(),
            hotkeys: None,
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            keys: None,
            #[cfg(target_os = "linux")]
            portal: None,
            mouse: None,
            gamepads: None,
        };
        if let Some(key) = config.key {
            match config.keyboard {
                #[cfg(any(target_os = "windows", target_os = "linux"))]
                KeyboardBackend::Hotkey => match keys::Listener::start(key, shared.clone()) {
                    Ok(listener) => service.keys = Some(listener),
                    Err(reason) => {
                        tracing::warn!(%reason, "cannot watch keys; grabbing the key instead");
                        service.hotkeys = hotkey::Hotkeys::start(key, shared.clone());
                    }
                },
                #[cfg(not(any(target_os = "windows", target_os = "linux")))]
                KeyboardBackend::Hotkey => {
                    service.hotkeys = hotkey::Hotkeys::start(key, shared.clone());
                }
                #[cfg(target_os = "linux")]
                KeyboardBackend::Portal => {
                    service.portal = Some(portal::Portal::start(
                        key.portal_trigger(),
                        shared.clone(),
                        runtime,
                    ));
                }
                #[cfg(not(target_os = "linux"))]
                KeyboardBackend::Portal => {
                    shared.notify(PttEvent::Unavailable {
                        source: Source::Portal,
                        reason: "the shortcuts portal exists on Linux only".into(),
                    });
                }
                KeyboardBackend::WindowOnly => {}
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = runtime;
        if let Some(button) = config.mouse {
            match config.keyboard {
                KeyboardBackend::Hotkey => {
                    service.mouse = mouse::Hook::start(button, shared.clone());
                }
                KeyboardBackend::Portal => {
                    shared.notify(PttEvent::Unavailable {
                        source: Source::Mouse,
                        reason: "Wayland shows an app mouse buttons only over its own windows"
                            .into(),
                    });
                }
                KeyboardBackend::WindowOnly => {}
            }
        }
        if let Some(button) = config.gamepad {
            service.gamepads = Some(gamepad::Gamepads::start(button, shared));
        }
        service
    }

    /// Ignored while the key is watched globally (X11, Windows): that source
    /// sees the window's keys too, and a second report of one tap, late behind
    /// a busy window, would flip toggle-to-talk twice.
    pub fn window_key(&self, pressed: bool) {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        if self.keys.is_some() {
            return;
        }
        self.shared.report(Source::Window, pressed);
    }

    /// Ignored while the button is watched globally, for the same reason. The
    /// macOS monitor does not see the clicks in our own windows.
    pub fn window_mouse(&self, pressed: bool) {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        if self.mouse.is_some() {
            return;
        }
        self.shared.report(Source::WindowMouse, pressed);
    }

    pub fn transmitting(&self) -> bool {
        self.shared
            .merger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .transmitting()
    }
}

impl Drop for PttService {
    fn drop(&mut self) {
        self.hotkeys = None;
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            self.keys = None;
        }
        #[cfg(target_os = "linux")]
        {
            self.portal = None;
        }
        self.mouse = None;
        self.gamepads = None;
        for source in [
            Source::Hotkey,
            Source::Portal,
            Source::Mouse,
            Source::Gamepad,
            Source::Window,
            Source::WindowMouse,
        ] {
            self.shared.report(source, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(vars: &[(&str, &str)]) -> KeyboardBackend {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        KeyboardBackend::for_session(|name| {
            vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
        })
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn each_linux_session_gets_its_keyboard_mechanism() {
        assert_eq!(
            session(&[("WAYLAND_DISPLAY", "wayland-0"), ("DISPLAY", ":0")]),
            KeyboardBackend::Portal,
            "Wayland, even with Xwayland"
        );
        assert_eq!(
            session(&[("XDG_SESSION_TYPE", "wayland")]),
            KeyboardBackend::Portal
        );
        assert_eq!(
            session(&[("XDG_SESSION_TYPE", "x11"), ("DISPLAY", ":0")]),
            KeyboardBackend::Hotkey
        );
        assert_eq!(
            session(&[("XDG_CURRENT_DESKTOP", "gamescope"), ("DISPLAY", ":0")]),
            KeyboardBackend::WindowOnly,
            "SteamOS game mode"
        );
        assert_eq!(
            session(&[("WAYLAND_DISPLAY", ""), ("DISPLAY", "")]),
            KeyboardBackend::WindowOnly
        );
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn other_systems_use_global_hotkeys() {
        assert_eq!(session(&[]), KeyboardBackend::Hotkey);
    }

    /// A service with only the window source (no hotkey, portal or pad is
    /// touched): presses become transitions, and dropping it lets go.
    #[test]
    fn the_window_key_transmits_and_dropping_the_service_lets_go() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let config = PttConfig {
            key: None,
            mouse: None,
            gamepad: None,
            keyboard: KeyboardBackend::WindowOnly,
        };
        let service = PttService::start(
            config,
            runtime.handle(),
            Arc::new(move |e| seen.lock().unwrap().push(e)),
        );
        service.window_key(true);
        service.window_key(true);
        assert!(service.transmitting());
        service.window_key(false);
        service.window_key(true);
        drop(service);
        assert_eq!(
            *events.lock().unwrap(),
            [
                PttEvent::Transmit(true),
                PttEvent::Transmit(false),
                PttEvent::Transmit(true),
                PttEvent::Transmit(false),
            ]
        );
    }

    /// Bindings with no global mechanism start nothing: the window's key and
    /// mouse button are the only sources.
    #[test]
    fn window_only_sessions_start_no_global_shortcut() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let config = PttConfig {
            key: Some("F13".parse().unwrap()),
            mouse: Some(MouseButton::BACK),
            gamepad: None,
            keyboard: KeyboardBackend::WindowOnly,
        };
        let service = PttService::start(
            config,
            runtime.handle(),
            Arc::new(move |e| seen.lock().unwrap().push(e)),
        );
        assert!(service.hotkeys.is_none() && service.mouse.is_none());
        drop(service);
        assert!(events.lock().unwrap().is_empty());
    }
}
