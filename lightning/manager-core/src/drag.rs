//! Module: lightning.manager.drag
//! Purpose: Share explicit display drag gestures with the authenticated guest service.
//! Created: 2026-10-09
//! Architecture: Per-VM copy-only state; the interface and the backend share no native pointers.
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, Weak,
    },
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct State {
    pub console: Mutex<Option<PathBuf>>,
    pub armed: AtomicBool,
    pub incoming: Mutex<Vec<Drop>>,
    pub outgoing: Mutex<Option<(Instant, Vec<PathBuf>)>>,
    pub outgoing_ready: Condvar,
}

impl State {
    /// Update armed state and wake any UI waiter immediately on disarm.
    pub fn set_armed(&self, armed: bool) {
        let _guard = self.outgoing.lock();
        self.armed.store(armed, Ordering::Release);
        if !armed {
            self.outgoing_ready.notify_all();
        }
    }

    /// Publish exported guest files and wake any waiting display drag task immediately.
    pub fn publish_outgoing(&self, paths: Vec<PathBuf>) -> Result<(), &'static str> {
        let mut slot = self.outgoing.lock().map_err(|_| "Drag state unavailable")?;
        *slot = Some((Instant::now(), paths));
        self.outgoing_ready.notify_all();
        Ok(())
    }

    /// Block off the UI thread until exported files arrive, the gesture disarms, or `keep_waiting`
    /// returns `false` (checked on each wake or `slice` interval).
    pub fn wait_outgoing(
        &self,
        slice: Duration,
        keep_waiting: impl Fn() -> bool,
    ) -> Option<(Instant, Vec<PathBuf>)> {
        let Ok(mut guard) = self.outgoing.lock() else {
            return None;
        };
        loop {
            if !self.armed.load(Ordering::Acquire) || !keep_waiting() {
                return None;
            }
            if let Some(offer) = guard.take() {
                return Some(offer);
            }
            let Ok((next, _)) = self.outgoing_ready.wait_timeout(guard, slice) else {
                return None;
            };
            guard = next;
        }
    }
}

pub struct Drop {
    pub files: Vec<(String, String)>,
    pub x: u64,
    pub y: u64,
}
pub type Registry = Arc<Mutex<HashMap<uuid::Uuid, Weak<State>>>>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn wait_outgoing_wakes_on_publish_and_disarm() {
        let state = Arc::new(State::default());
        state.set_armed(true);
        let waiter = Arc::clone(&state);
        let handle = thread::spawn(move || waiter.wait_outgoing(Duration::from_secs(5), || true));
        thread::sleep(Duration::from_millis(10));
        state
            .publish_outgoing(vec![PathBuf::from("/tmp/guest.txt")])
            .unwrap();
        let (_, paths) = handle.join().unwrap().expect("expected published offer");
        assert_eq!(paths, vec![PathBuf::from("/tmp/guest.txt")]);

        let waiter = Arc::clone(&state);
        let handle = thread::spawn(move || waiter.wait_outgoing(Duration::from_secs(5), || true));
        thread::sleep(Duration::from_millis(10));
        state.set_armed(false);
        assert!(handle.join().unwrap().is_none());
    }
}
