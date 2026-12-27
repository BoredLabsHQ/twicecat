//! Our own PipeWire client on Linux: streams with the call role, devices and
//! their changes from the registry. cpal remains for systems without a PipeWire
//! daemon.

mod graph;
mod registry;
mod streams;
mod thread;

use std::path::Path;

pub(crate) use registry::{Watcher, list};
pub(crate) use streams::{Streams, open};
pub(crate) use thread::{PwThread, make_current_realtime, spawn as spawn_thread};

/// Whether a daemon's socket exists for this session.
pub(crate) fn available() -> bool {
    let socket = |dir: &str| Path::new(dir).join("pipewire-0").exists();
    let remote = std::env::var("PIPEWIRE_REMOTE").ok();
    if let Some(remote) = remote.as_deref()
        && remote.starts_with('/')
    {
        return Path::new(remote).exists();
    }
    ["PIPEWIRE_RUNTIME_DIR", "XDG_RUNTIME_DIR"]
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .any(|dir| socket(&dir))
}
