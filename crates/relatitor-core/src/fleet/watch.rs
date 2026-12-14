//! Poll only the configured roots. Native directory events miss advisory
//! lock changes, so this crosses all three desktop platforms without a
//! second event source. Repeated scans share the checkpoint cache.

use std::io;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::{Registry, Snapshot, Sources};

const POLL: Duration = Duration::from_millis(350);
const DEBOUNCE: Duration = Duration::from_millis(300);
const MAX_DELAY: Duration = Duration::from_secs(2);

/// One background scan at a time, with at most one published snapshot.
/// Dropping the handle wakes the worker and stops further scans.
pub struct Watcher {
    updates: mpsc::Sender<Sources>,
    latest: Arc<Mutex<Option<Snapshot>>>,
}

impl Watcher {
    pub fn start(sources: Sources) -> io::Result<Self> {
        let (updates, receiver) = mpsc::channel();
        let latest = Arc::new(Mutex::new(None));
        let output = latest.clone();
        thread::Builder::new()
            .name("relatitor-fleet".into())
            .spawn(move || {
                watch(sources, receiver, |snapshot| {
                    *output.lock().unwrap_or_else(PoisonError::into_inner) = Some(snapshot);
                });
            })?;
        Ok(Self { updates, latest })
    }

    /// Replace all sources, including app-owned Serve ports.
    pub fn update(&self, sources: Sources) -> bool {
        self.updates.send(sources).is_ok()
    }

    /// The initial scan, then only changed snapshots. Never waits for a scan.
    pub fn take_changed(&self) -> Option<Snapshot> {
        self.latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

fn watch(
    mut sources: Sources,
    updates: mpsc::Receiver<Sources>,
    mut publish: impl FnMut(Snapshot),
) {
    let mut registry = Registry::default();
    let mut shown = registry.scan(&sources);
    publish(shown.clone());
    let mut pending = None;
    let mut since = Instant::now();
    let mut last = since;
    loop {
        match updates.recv_timeout(POLL) {
            Ok(next) => {
                sources = next;
                for version in updates.try_iter() {
                    sources = version;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let current = registry.scan(&sources);
        if current == shown {
            pending = None;
            continue;
        }
        let now = Instant::now();
        if pending.is_none() {
            since = now;
        }
        if pending.as_ref() != Some(&current) {
            last = now;
        }
        if now.duration_since(last) >= DEBOUNCE || now.duration_since(since) >= MAX_DELAY {
            shown = current;
            publish(shown.clone());
            pending = None;
        } else {
            pending = Some(current);
        }
    }
}
