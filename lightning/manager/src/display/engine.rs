//! Module: lightning.manager.display.engine
//! Purpose: Run one guest connection on its own thread and hand finished pictures to the window.
//! Created: 2026-12-25
//! Architecture: The thread owns the socket and the guest pixels. At most one unseen picture waits
//! in the outbox, so a slow window slows the guest's frames instead of building a queue.
use super::{
    bell::{Bell, Signal},
    picture::{self, Area, Source, Strip, StripCache, Target},
    sound::Speaker,
    viewer::Viewer,
    vnc::Vnc,
};
use anyhow::Result;
use hextk::DmabufFrame;
use std::{
    collections::BTreeMap,
    os::fd::RawFd,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    thread::JoinHandle,
    time::{Duration, Instant},
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_RETRY: Duration = Duration::from_millis(100);
/// CPU fallback pacing cap when the window has not yet drawn the previous strip frame.
const UNSEEN: Duration = Duration::from_millis(16);
/// The interface waits at most this long for a copy of the picture.
const STILL_TIMEOUT: Duration = Duration::from_millis(250);
const IDLE: Duration = Duration::from_millis(500);

/// Pointer positions use this range in both directions, whatever the guest's size is.
pub const COORDINATES: u32 = 32767;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    Side,
    Extra,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub evdev: u32,
    pub symbol: u32,
    pub down: bool,
}

#[derive(Clone, Debug)]
pub enum Input {
    Key(Key),
    Pointer {
        x: u32,
        y: u32,
    },
    Button {
        button: Button,
        down: bool,
    },
    Wheel {
        horizontal: bool,
        steps: i32,
    },
    /// A host drag may start from the guest while its button is held.
    Armed(bool),
}

enum Command {
    Input(Input),
    Target(Target),
    ResizeGuest(u32, u32),
    Direct(bool),
    Covered(bool),
    Still(mpsc::Sender<Vec<Strip>>),
    Muted(bool),
    Seen,
    Stop,
}

/// A pointer shape with straight alpha, as red, green, blue and alpha bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub width: u32,
    pub height: u32,
    pub hot: (u32, u32),
    pub pixels: Vec<[u8; 4]>,
}

/// What a guest connection reports after reading its socket.
pub enum Change {
    Resized,
    Damage(Area),
    /// The frame is complete and the guest waits for an answer.
    Frame,
    Blank,
    Cursor(Option<Cursor>),
    /// Files the guest user is dragging out of its window.
    Files(Vec<PathBuf>),
    Sound(Vec<u8>),
}

/// One kind of guest connection.
pub trait Guest {
    fn fd(&self) -> RawFd;
    /// Read what is available. An error or `Ok(false)` ends the connection.
    fn read(&mut self, changes: &mut Vec<Change>) -> Result<bool>;
    fn source(&mut self) -> Option<Source<'_>>;
    fn size(&self) -> Option<(u32, u32)>;

    /// VNC and pre-mode-flag servers expose only a raster. Limit inference to
    /// legacy character grids, never generic graphics modes like 640x480.
    fn text_mode(&self) -> bool {
        legacy_text_size(self.size())
    }

    /// The current frame, if the window's GPU can draw it without a copy.
    fn direct(&self) -> Option<DmabufFrame> {
        None
    }

    /// Say whether the window can draw GPU frames without a copy (and with DRM modifiers).
    fn set_direct(&mut self, _direct: bool, _modifiers: bool) -> Result<()> {
        Ok(())
    }

    /// Synchronize or read back the damaged part right before presenting it.
    fn prepare(&mut self, _area: Area) -> Result<()> {
        Ok(())
    }

    /// Pull-based connections (VNC) pause asking for updates while a dialog hides the display.
    fn pause_when_covered(&self) -> bool {
        false
    }

    /// Make the pixels of a direct frame readable through `source` until `still_done`.
    fn still(&mut self) -> Result<()> {
        Ok(())
    }

    fn still_done(&mut self) {}

    /// The last damage was drawn, so the guest may send more.
    fn shown(&mut self) -> Result<()>;
    fn input(&mut self, input: &Input) -> Result<()>;
    /// Ask the guest to use this many pixels.
    fn resize(&mut self, width: u32, height: u32) -> Result<()>;
}

#[derive(Clone)]
pub enum Address {
    Viewer(PathBuf),
    /// Compression saves a remote link and only costs time on a local one.
    Vnc {
        path: PathBuf,
        compress: bool,
        latency_ms: Option<u32>,
    },
}

pub(super) fn legacy_text_size(size: Option<(u32, u32)>) -> bool {
    matches!(
        size,
        Some((640 | 720, 350 | 400))
            | Some((720, 348 | 480))
            | Some((1056 | 1188, 350 | 400 | 480))
    )
}

/// A frame that the window draws from the guest's own memory.
pub struct Direct {
    pub frame: DmabufFrame,
    pub linear_filter: bool,
    pub size: (u32, u32),
    /// The changed part, in guest pixels.
    pub damage: Area,
}

/// Results waiting for the interface thread. Newer strips replace older ones.
#[derive(Default)]
pub struct Outbox {
    pub strips: BTreeMap<u32, Strip>,
    pub direct: Option<Direct>,
    /// A new layout makes every strip on screen obsolete.
    pub placed: Option<Area>,
    pub source_size: Option<(u32, u32)>,
    pub blank: bool,
    pub cursor: Option<Option<Cursor>>,
    pub files: Option<Vec<PathBuf>>,
    pub sound: bool,
    pub ended: Option<String>,
}

pub struct Engine {
    commands: mpsc::Sender<Command>,
    signal: Arc<Signal>,
    outbox: Arc<Mutex<Outbox>>,
    pub bell: Arc<Bell>,
    worker: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(
        address: Address,
        target: Target,
        direct: bool,
        modifiers: bool,
    ) -> std::io::Result<Self> {
        let (commands, inbox) = mpsc::channel();
        let signal = Arc::new(Signal::new()?);
        let outbox = Arc::<Mutex<Outbox>>::default();
        let bell = Arc::<Bell>::default();
        let mut worker = Worker {
            inbox,
            signal: signal.clone(),
            outbox: outbox.clone(),
            bell: bell.clone(),
            target,
            seamless_floor: None,
            direct,
            modifiers,
            covered: false,
            strip_cache: StripCache::default(),
            size: (0, 0),
            placed: Area::default(),
            damage: Area::default(),
            pending: false,
            unseen: None,
            speaker: None,
            latency_ms: None,
            muted: false,
        };
        let worker = std::thread::Builder::new()
            .name("vm-display".into())
            .spawn(move || {
                let reason = match worker.run(address) {
                    Ok(()) => String::new(),
                    Err(error) => format!("{error:#}"),
                };
                worker.publish(|outbox| outbox.ended = Some(reason));
            })?;
        Ok(Self {
            commands,
            signal,
            outbox,
            bell,
            worker: Some(worker),
        })
    }

    pub fn take(&self) -> Outbox {
        std::mem::take(&mut *lock(&self.outbox))
    }

    pub fn input(&self, input: Input) {
        self.send(Command::Input(input));
    }

    pub fn set_target(&self, target: Target) {
        self.send(Command::Target(target));
    }

    pub fn resize_guest(&self, width: u32, height: u32) {
        self.send(Command::ResizeGuest(width, height));
    }

    /// The window refused a GPU frame, so the guest's pictures must be copied from now on.
    pub fn refuse_direct(&self) {
        self.send(Command::Direct(false));
    }

    /// Pause frame building and UI wakeups while a dialog covers the display.
    pub fn set_covered(&self, covered: bool) {
        self.send(Command::Covered(covered));
    }

    /// A copy of the whole picture, for drawing it anywhere but in the window.
    pub fn still(&self) -> Vec<Strip> {
        let (answer, strips) = mpsc::channel();
        self.send(Command::Still(answer));
        strips.recv_timeout(STILL_TIMEOUT).unwrap_or_default()
    }

    pub fn set_muted(&self, muted: bool) {
        self.send(Command::Muted(muted));
    }

    /// The taken strips are on screen.
    pub fn seen(&self) {
        self.send(Command::Seen);
    }

    fn send(&self, command: Command) {
        if self.commands.send(command).is_ok() {
            self.signal.raise();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.send(Command::Stop);
        // The thread leaves within one poll; waiting here would hold the interface.
        drop(self.worker.take());
    }
}

fn lock(outbox: &Mutex<Outbox>) -> std::sync::MutexGuard<'_, Outbox> {
    outbox
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn whole((width, height): (u32, u32)) -> Area {
    Area {
        x: 0,
        y: 0,
        width,
        height,
    }
}

struct Worker {
    inbox: mpsc::Receiver<Command>,
    signal: Arc<Signal>,
    outbox: Arc<Mutex<Outbox>>,
    bell: Arc<Bell>,
    target: Target,
    seamless_floor: Option<(u32, u32)>,
    direct: bool,
    modifiers: bool,
    covered: bool,
    strip_cache: StripCache,
    /// The guest's size when the last picture was drawn.
    size: (u32, u32),
    placed: Area,
    damage: Area,
    /// The guest waits for an answer to its last frame.
    pending: bool,
    unseen: Option<Instant>,
    speaker: Option<Speaker>,
    latency_ms: Option<u32>,
    muted: bool,
}

impl Worker {
    fn desired_guest_size(&self) -> (u32, u32) {
        let (mut w, mut h) = (self.target.width, self.target.height);
        if let Some((fw, fh)) = self.seamless_floor {
            w = w.max(fw);
            h = h.max(fh);
        }
        (w, h)
    }

    fn publish(&self, change: impl FnOnce(&mut Outbox)) {
        change(&mut lock(&self.outbox));
        self.bell.ring();
    }

    fn run(&mut self, address: Address) -> Result<()> {
        if let Address::Vnc { latency_ms, .. } = &address {
            self.latency_ms = *latency_ms;
        }
        let mut guest = self.connect(&address)?;
        guest.set_direct(self.direct, self.modifiers)?;
        guest.resize(self.target.width, self.target.height)?;

        let result = self.drive(guest.as_mut());
        match result {
            Err(error) if is_peer_disconnect(&error) => Ok(()),
            other => other,
        }
    }

    fn drive(&mut self, guest: &mut dyn Guest) -> Result<()> {
        loop {
            self.wait(guest.fd())?;

            if !self.commands(guest)? {
                return Ok(());
            }
            let mut changes = Vec::new();
            let open = guest.read(&mut changes)?;

            for change in changes {
                self.apply(change);
            }
            self.present(guest)?;
            if !open {
                return Ok(());
            }
        }
    }

    /// QEMU opens its socket shortly after it starts.
    fn connect(&self, address: &Address) -> Result<Box<dyn Guest>> {
        let started = Instant::now();

        loop {
            let guest: Result<Box<dyn Guest>> = match address {
                Address::Viewer(path) => Viewer::connect(path).map(|guest| Box::new(guest) as _),
                Address::Vnc { path, compress, latency_ms } => {
                    Vnc::connect(path, *compress, latency_ms.is_some()).map(|guest| Box::new(guest) as _)
                }
            };

            if guest.is_ok() || started.elapsed() > CONNECT_TIMEOUT {
                return guest;
            }
            std::thread::sleep(CONNECT_RETRY);
        }
    }

    fn wait(&self, guest: RawFd) -> Result<()> {
        let mut files = [guest, self.signal.fd()].map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        let limit = if self.covered {
            IDLE
        } else {
            self.unseen.map_or(IDLE, |since| {
                UNSEEN.saturating_sub(since.elapsed()) + Duration::from_millis(1)
            })
        };
        // SAFETY: the array outlives the call and both descriptors are open.
        let ready = unsafe { libc::poll(files.as_mut_ptr(), 2, limit.as_millis() as i32) };

        if ready < 0 {
            let error = std::io::Error::last_os_error();

            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error.into());
            }
        }
        self.signal.clear();
        Ok(())
    }

    /// Returns false when the display is no longer wanted.
    fn commands(&mut self, guest: &mut dyn Guest) -> Result<bool> {
        let mut moved = None;
        let mut wheel: Option<(bool, i32)> = None;

        let flush_wheel = |wheel: &mut Option<(bool, i32)>, guest: &mut dyn Guest| -> Result<()> {
            if let Some((horizontal, steps)) = wheel.take() {
                if steps != 0 {
                    guest.input(&Input::Wheel { horizontal, steps })?;
                }
            }
            Ok(())
        };

        loop {
            match self.inbox.try_recv() {
                // Only the last of several waiting positions matters.
                Ok(Command::Input(input @ Input::Pointer { .. })) => moved = Some(input),
                // Coalesce consecutive wheel steps on the same axis into one guest event.
                Ok(Command::Input(Input::Wheel { horizontal, steps })) => {
                    if let Some(moved) = moved.take() {
                        flush_wheel(&mut wheel, guest)?;
                        guest.input(&moved)?;
                    }
                    match &mut wheel {
                        Some((axis, total)) if *axis == horizontal => {
                            *total = total.saturating_add(steps);
                        }
                        _ => {
                            flush_wheel(&mut wheel, guest)?;
                            wheel = Some((horizontal, steps));
                        }
                    }
                }
                Ok(Command::Input(input)) => {
                    flush_wheel(&mut wheel, guest)?;
                    if let Some(moved) = moved.take() {
                        guest.input(&moved)?;
                    }
                    guest.input(&input)?;
                }
                Ok(Command::Target(target)) => {
                    let prev = self.desired_guest_size();
                    self.target = target;
                    let next = self.desired_guest_size();
                    if next != prev && next.0 > 0 && next.1 > 0 {
                        guest.resize(next.0, next.1)?;
                    }
                    self.strip_cache.clear();
                    self.redraw(guest);
                }
                Ok(Command::ResizeGuest(width, height)) => {
                    let prev = self.desired_guest_size();
                    self.seamless_floor = if width == 0 || height == 0 {
                        None
                    } else {
                        Some(match self.seamless_floor {
                            Some((fw, fh)) => (fw.max(width), fh.max(height)),
                            None => (width, height),
                        })
                    };
                    let next = self.desired_guest_size();
                    if (next != prev || self.size != next) && next.0 > 0 && next.1 > 0 {
                        guest.resize(next.0, next.1)?;
                    }
                }
                Ok(Command::Direct(direct)) => {
                    self.direct = direct;
                    guest.set_direct(direct, self.modifiers && direct)?;
                    self.strip_cache.clear();
                    self.redraw(guest);
                }
                Ok(Command::Covered(covered)) => {
                    if self.covered != covered {
                        self.covered = covered;
                        if !covered {
                            self.unseen = None;
                            self.redraw(guest);
                            if guest.pause_when_covered() && !self.pending {
                                self.pending = true;
                            }
                        }
                    }
                }
                Ok(Command::Still(answer)) => {
                    // Without an answer the caller draws no picture, which only affects a still.
                    let _ = answer.send(self.still(guest).unwrap_or_default());
                }
                Ok(Command::Muted(muted)) => {
                    self.muted = muted;
                    self.speaker = None;
                }
                Ok(Command::Seen) => self.unseen = None,
                Ok(Command::Stop) | Err(mpsc::TryRecvError::Disconnected) => return Ok(false),
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        flush_wheel(&mut wheel, guest)?;
        if let Some(moved) = moved {
            guest.input(&moved)?;
        }
        Ok(true)
    }

    fn redraw(&mut self, guest: &dyn Guest) {
        if let Some(size) = guest.size() {
            self.damage = whole(size);
        }
    }

    fn still(&self, guest: &mut dyn Guest) -> Result<Vec<Strip>> {
        let target = self.target.for_mode(guest.text_mode());
        guest.still()?;
        let strips = guest.source().map(|source| {
            let area = whole((source.width, source.height));
            picture::strips(&source, area, target)
        });
        guest.still_done();
        Ok(strips.unwrap_or_default())
    }

    fn apply(&mut self, change: Change) {
        match change {
            Change::Resized => {
                self.damage = Area::default();
                self.strip_cache.clear();
            }
            Change::Damage(area) => self.damage = self.damage.union(area),
            Change::Frame => self.pending = true,
            Change::Blank => {
                self.damage = Area::default();
                self.placed = Area::default();
                self.strip_cache.clear();
                self.publish(|outbox| {
                    outbox.strips.clear();
                    outbox.direct = None;
                    outbox.placed = None;
                    outbox.source_size = None;
                    outbox.blank = true;
                });
            }
            Change::Cursor(cursor) => self.publish(|outbox| outbox.cursor = Some(cursor)),
            Change::Files(files) => self.publish(|outbox| outbox.files = Some(files)),
            Change::Sound(samples) => self.play(samples),
        }
    }

    fn play(&mut self, samples: Vec<u8>) {
        if self.muted {
            return;
        }
        let Some(latency_ms) = self.latency_ms else {
            return;
        };
        if self.speaker.is_none() {
            self.speaker = Some(Speaker::open(latency_ms));
            self.publish(|outbox| outbox.sound = true);
        }
        if let Some(speaker) = &self.speaker {
            speaker.play(samples);
        }
    }

    /// Draw collected damage once the window has shown the previous picture.
    fn present(&mut self, guest: &mut dyn Guest) -> Result<()> {
        if self.covered {
            self.unseen = None;
            if !guest.pause_when_covered() && std::mem::take(&mut self.pending) {
                guest.shown()?;
            }
            return Ok(());
        }
        if self.unseen.is_some_and(|since| since.elapsed() < UNSEEN) {
            return Ok(());
        }
        self.unseen = None;

        if !self.damage.is_empty() {
            self.draw(guest);
        }
        if std::mem::take(&mut self.pending) {
            guest.shown()?;
        }
        Ok(())
    }

    /// Hand the damaged part to the window, as the guest's own buffer or as copied strips.
    fn draw(&mut self, guest: &mut dyn Guest) {
        let Some(size) = guest.size() else {
            return;
        };
        let target = self.target.for_mode(guest.text_mode());
        let placed = picture::place(size.0, size.1, target);
        if placed.is_empty() {
            return;
        }
        let moved = placed != self.placed || size != self.size;

        if moved {
            self.damage = whole(size);
            self.strip_cache.clear();
        }
        let damage = self.damage;
        if guest.prepare(damage).is_err() {
            return;
        }
        let mut strips = Vec::new();
        let direct = guest.direct();

        if direct.is_none() {
            let Some(source) = guest.source() else {
                return;
            };
            strips = picture::strips_cached(&source, damage, target, &mut self.strip_cache);
        } else {
            self.strip_cache.clear();
        }
        self.damage = Area::default();
        self.placed = placed;
        self.size = size;

        if direct.is_none() && strips.is_empty() {
            return;
        }
        // Only pace CPU strip production on `unseen`; zero-copy direct frames just swap an Arc
        // in `Outbox` (which already coalesces damage) and never need a UI-thread Seen round-trip.
        if direct.is_none() {
            self.unseen = Some(Instant::now());
        } else {
            self.unseen = None;
        }
        self.publish(|outbox| {
            if moved {
                outbox.strips.clear();
                outbox.placed = Some(placed);
                outbox.source_size = Some(size);
            }
            outbox.blank = false;
            // An older frame that the window has not taken yet adds its changes to this one.
            let earlier = outbox.direct.take().map(|direct| direct.damage);
            outbox.direct = direct.map(|frame| Direct {
                frame,
                size,
                linear_filter: !target.nearest(size.0, size.1),
                damage: earlier.unwrap_or_default().union(damage),
            });
            outbox
                .strips
                .extend(strips.into_iter().map(|strip| (strip.area.y, strip)));
        });
    }
}

fn is_peer_disconnect(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
            matches!(
                io.kind(),
                std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::NotConnected
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::picture::{Order, PIXEL_BYTES};

    #[test]
    fn legacy_text_hint_is_limited_to_typical_character_grids() {
        for grid in [
            (720, 400),
            (640, 350),
            (640, 400),
            (720, 348),
            (720, 480),
            (1056, 400),
            (1188, 480),
        ] {
            assert!(legacy_text_size(Some(grid)));
        }
        for size in [None, Some((640, 480)), Some((800, 600)), Some((1920, 1080))] {
            assert!(!legacy_text_size(size));
        }
    }

    struct FakeGuest {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        shown_count: usize,
        resizes: Vec<(u32, u32)>,
    }

    impl FakeGuest {
        fn new(width: u32, height: u32) -> Self {
            Self {
                width,
                height,
                pixels: vec![0x7f; width as usize * height as usize * PIXEL_BYTES],
                shown_count: 0,
                resizes: Vec::new(),
            }
        }
    }

    impl Guest for FakeGuest {
        fn fd(&self) -> RawFd {
            -1
        }
        fn read(&mut self, _changes: &mut Vec<Change>) -> Result<bool> {
            Ok(true)
        }
        fn source(&mut self) -> Option<Source<'_>> {
            Some(Source {
                width: self.width,
                height: self.height,
                stride: self.width as usize * PIXEL_BYTES,
                order: Order::Blue,
                flipped: false,
                bytes: &self.pixels,
            })
        }
        fn size(&self) -> Option<(u32, u32)> {
            Some((self.width, self.height))
        }
        fn shown(&mut self) -> Result<()> {
            self.shown_count += 1;
            Ok(())
        }
        fn input(&mut self, _input: &Input) -> Result<()> {
            Ok(())
        }
        fn resize(&mut self, width: u32, height: u32) -> Result<()> {
            self.resizes.push((width, height));
            Ok(())
        }
    }

    fn worker(target: Target) -> (Worker, mpsc::Sender<Command>, Arc<Mutex<Outbox>>) {
        let (tx, inbox) = mpsc::channel();
        let outbox = Arc::<Mutex<Outbox>>::default();
        let worker = Worker {
            inbox,
            signal: Arc::new(Signal::new().unwrap()),
            outbox: outbox.clone(),
            bell: Arc::default(),
            target,
            seamless_floor: None,
            direct: false,
            modifiers: false,
            covered: false,
            strip_cache: StripCache::default(),
            size: (0, 0),
            placed: Area::default(),
            damage: Area::default(),
            pending: false,
            unseen: None,
            speaker: None,
            latency_ms: None,
            muted: false,
        };
        (worker, tx, outbox)
    }

    #[test]
    fn uncovering_redraws_existing_frame_even_when_damage_was_cleared() {
        let target = Target {
            width: 32,
            height: 16,
            radius: 0,
            step: 1,
            fill_text: false,
        };
        let (mut worker, tx, outbox) = worker(target);
        let mut guest = FakeGuest::new(32, 16);

        tx.send(Command::Covered(true)).unwrap();
        assert!(worker.commands(&mut guest).unwrap());
        worker.apply(Change::Resized);
        worker.apply(Change::Frame);
        worker.present(&mut guest).unwrap();
        assert_eq!(guest.shown_count, 1);
        assert!(lock(&outbox).strips.is_empty());

        tx.send(Command::Covered(false)).unwrap();
        assert!(worker.commands(&mut guest).unwrap());
        worker.present(&mut guest).unwrap();
        assert!(
            !lock(&outbox).strips.is_empty(),
            "uncovering must present the current guest frame immediately"
        );
    }

    #[test]
    fn frame_received_with_zero_target_renders_once_sized() {
        let (mut worker, tx, outbox) = worker(Target::default());
        let mut guest = FakeGuest::new(32, 16);

        worker.apply(Change::Damage(whole((32, 16))));
        worker.apply(Change::Frame);
        worker.present(&mut guest).unwrap();
        assert!(lock(&outbox).strips.is_empty());
        assert!(
            !worker.damage.is_empty(),
            "damage must not be discarded while target size is zero"
        );

        tx.send(Command::Target(Target {
            width: 32,
            height: 16,
            radius: 0,
            step: 1,
            fill_text: false,
        }))
        .unwrap();
        assert!(worker.commands(&mut guest).unwrap());
        worker.present(&mut guest).unwrap();
        assert!(
            !lock(&outbox).strips.is_empty(),
            "first non-zero target must publish the waiting frame"
        );
    }

    #[test]
    fn peer_disconnect_classifies_socket_teardown_cleanly() {
        let reset = anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "peer closed",
        ));
        let pipe = anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "broken pipe",
        ));
        let other = anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        ));
        assert!(is_peer_disconnect(&reset));
        assert!(is_peer_disconnect(&pipe));
        assert!(!is_peer_disconnect(&other));
    }

    #[test]
    fn seamless_floor_prevents_main_window_target_from_shrinking_guest_display() {
        let (mut worker, tx, _outbox) = worker(Target {
            width: 1920,
            height: 1080,
            radius: 0,
            step: 2,
            fill_text: false,
        });
        let mut guest = FakeGuest::new(1920, 1080);

        // Shared window raises the seamless virtual monitor floor to 3360x1862.
        tx.send(Command::ResizeGuest(3360, 1862)).unwrap();
        assert!(worker.commands(&mut guest).unwrap());
        assert_eq!(guest.resizes, vec![(3360, 1862)]);

        // Main window resizing to a smaller canvas must NOT shrink the guest virtual monitor.
        tx.send(Command::Target(Target {
            width: 1600,
            height: 900,
            radius: 0,
            step: 2,
            fill_text: false,
        }))
        .unwrap();
        assert!(worker.commands(&mut guest).unwrap());
        assert_eq!(guest.resizes, vec![(3360, 1862)]);

        // Clearing the seamless floor when all shared windows close restores the target canvas size.
        tx.send(Command::ResizeGuest(0, 0)).unwrap();
        assert!(worker.commands(&mut guest).unwrap());
        assert_eq!(guest.resizes, vec![(3360, 1862), (1600, 900)]);
    }
}
