//! Workers publish counters only. The native UI samples them on its own thread.
//! Weak registrations let failed, cancelled and completed transfers disappear on drop.
use std::{
    io::{self, Read, Write},
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};

static ACTIVE: Mutex<Vec<Weak<CopyProgress>>> = Mutex::new(Vec::new());
const DELAY: Duration = Duration::from_millis(650);
const MIB: u64 = 1024 * 1024;

pub struct CopyProgress {
    start: Instant,
    total: Option<u64>,
    files: usize,
    completed: AtomicU64,
    bytes: AtomicU64,
}

impl CopyProgress {
    pub fn start(total: Option<u64>, files: usize) -> Arc<Self> {
        let copy = Arc::new(Self {
            start: Instant::now(),
            total,
            files,
            completed: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        });
        if let Ok(mut active) = ACTIVE.lock() {
            active.retain(|item| item.strong_count() != 0);
            active.push(Arc::downgrade(&copy));
        }
        copy
    }

    pub fn copy(&self, from: &mut impl Read, to: &mut impl Write, size: u64) -> io::Result<()> {
        // Keep the standard file/socket fast path while reporting large files in chunks.
        let mut remaining = size;
        while remaining != 0 {
            let n = remaining.min(MIB);
            crate::wire::receive_file(from, to, n)?;
            self.bytes.fetch_add(n, Relaxed);
            remaining -= n;
        }
        self.finish_item();
        Ok(())
    }

    pub fn finish_item(&self) {
        self.completed.fetch_add(1, Relaxed);
    }

    fn caption(&self, elapsed: Duration) -> Option<String> {
        if elapsed < DELAY {
            return None;
        }
        let bytes = self.bytes.load(Relaxed);
        let n = self.completed.load(Relaxed);
        let fraction = match self.total {
            Some(total) if total > 0 => {
                format!("{}%", (bytes.saturating_mul(100) / total).min(100))
            }
            _ => format!("{n}/{}", self.files),
        };
        Some(format!(
            "{fraction}  ·  {:.1} MiB",
            bytes as f64 / MIB as f64
        ))
    }
}

pub fn current() -> Option<String> {
    let active = ACTIVE.try_lock().ok()?;
    active
        .iter()
        .filter_map(Weak::upgrade)
        .find_map(|p| p.caption(p.start.elapsed()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_total_counts_directories_and_empty_files() {
        let p = CopyProgress::start(None, 2);
        p.finish_item();
        p.copy(&mut io::empty(), &mut io::sink(), 0).unwrap();
        assert_eq!(p.caption(DELAY).as_deref(), Some("2/2  ·  0.0 MiB"));
    }

    #[test]
    fn progress_is_delayed_and_counts_only_completed_chunks() {
        let p = CopyProgress::start(Some(2 * MIB), 2);
        assert!(p.caption(Duration::ZERO).is_none());
        p.copy(&mut io::repeat(1), &mut io::sink(), MIB).unwrap();
        assert!(p.copy(&mut io::empty(), &mut io::sink(), MIB).is_err());
        assert_eq!(p.caption(DELAY).as_deref(), Some("50%  ·  1.0 MiB"));
        p.copy(&mut io::repeat(2), &mut io::sink(), MIB).unwrap();
        assert_eq!(p.caption(DELAY).as_deref(), Some("100%  ·  2.0 MiB"));
    }
}
