//! Module: lightning.manager.tests.viewer
//! Purpose: Check the accelerated display connection with shared memory.
//! Created: 2026-12-25
//! Architecture: Plays QEMU's side of the viewer protocol on a socket pair of threads.
use crate::display::{
    engine::{Button, Change, Guest, Input, Key},
    picture::Area,
    viewer::Viewer,
};
use lightning_protocol::viewer_wire::{self as wire, ViewerHeader};
use lightning_viewer::ipc::send_with_fds;
use std::{
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::net::UnixStream,
    },
    time::{Duration, Instant},
};

const WIDTH: u32 = 16;
const HEIGHT: u32 = 8;
const PATIENCE: Duration = Duration::from_secs(5);

struct Server(UnixStream);

impl Server {
    fn send<T: Copy>(&self, kind: u16, payload: &T, fds: &[RawFd]) {
        let payload = wire::pod_to_bytes(payload);
        let header = ViewerHeader::new(kind, payload.len(), fds.len()).unwrap();
        let mut message = header.to_bytes().to_vec();
        message.extend(payload);
        send_with_fds(self.0.as_raw_fd(), &message, fds).unwrap();
    }

    fn receive(&mut self) -> (u16, Vec<u8>) {
        // Responses are sent synchronously before receive() is called.
        self.0.set_nonblocking(true).unwrap();
        let mut head = [0; ViewerHeader::SIZE];
        self.0.read_exact(&mut head).unwrap();
        let header = ViewerHeader::from_bytes(&head).unwrap();
        let mut payload = vec![0; header.payload_len as usize];
        self.0.read_exact(&mut payload).unwrap();
        (header.msg_type, payload)
    }
}

fn pair() -> (Viewer, Server) {
    let (client, stream) = UnixStream::pair().unwrap();
    let viewer = Viewer::from_client(lightning_viewer::ipc::ViewerClient::from_stream(client).unwrap());
    (viewer, Server(stream))
}

/// Shared memory whose bytes all have one value.
fn memory(length: usize, value: u8) -> File {
    // SAFETY: a terminated name; the new descriptor belongs to the returned file.
    let mut file = unsafe {
        let fd = libc::memfd_create(c"frame".as_ptr(), 0);
        assert!(fd >= 0);
        File::from_raw_fd(fd)
    };
    file.write_all(&vec![value; length]).unwrap();
    file
}

fn read(viewer: &mut Viewer) -> Vec<Change> {
    let deadline = Instant::now() + PATIENCE;
    let mut changes = Vec::new();

    while changes.is_empty() && Instant::now() < deadline {
        viewer.read(&mut changes).unwrap();
    }
    changes
}

fn show(server: &Server, value: u8) {
    let stride = WIDTH * 4;
    let size = u64::from(stride * HEIGHT);
    let file = memory(size as usize, value);
    let meta = wire::ScanoutShmPayload {
        width: WIDTH,
        height: HEIGHT,
        stride,
        size,
        ..Default::default()
    };
    server.send(wire::MSG_SCANOUT_SHM, &meta, &[file.as_raw_fd()]);
}

#[test]
fn frames_are_shown_and_answered() {
    let (mut viewer, mut server) = pair();
    show(&server, 7);
    assert!(matches!(read(&mut viewer)[..], [Change::Resized]));
    let source = viewer.source().unwrap();
    assert_eq!((source.width, source.height), (WIDTH, HEIGHT));
    assert!(source.bytes.iter().all(|byte| *byte == 7));

    let update = wire::FrameUpdatePayload {
        serial: 42,
        x: 4,
        y: 2,
        w: 100,
        h: 1,
    };
    server.send(wire::MSG_FRAME_UPDATE, &update, &[]);
    let expected = Area {
        x: 4,
        y: 2,
        width: WIDTH - 4,
        height: 1,
    };
    let changes = read(&mut viewer);
    assert!(matches!(&changes[..], [Change::Damage(area), Change::Frame] if *area == expected));
    viewer.shown().unwrap();
    let (kind, payload) = server.receive();
    let done: wire::FrameDonePayload = wire::pod_from_bytes(&payload).unwrap();
    assert_eq!((kind, done.serial), (wire::MSG_FRAME_DONE, 42));
}

#[test]
fn a_picture_larger_than_its_memory_is_refused() {
    let (mut viewer, server) = pair();
    let file = memory(64, 0);
    let meta = wire::ScanoutShmPayload {
        width: 4096,
        height: 4096,
        stride: 4096 * 4,
        size: 64,
        ..Default::default()
    };
    server.send(wire::MSG_SCANOUT_SHM, &meta, &[file.as_raw_fd()]);
    let deadline = Instant::now() + PATIENCE;
    let mut changes = Vec::new();

    while viewer.read(&mut changes).is_ok() {
        assert!(Instant::now() < deadline);
    }
    assert!(viewer.source().is_none());
}

#[test]
fn input_reaches_the_guest() {
    let (mut viewer, mut server) = pair();
    let key = Key {
        evdev: 30,
        symbol: 0x61,
        down: true,
    };
    viewer.input(&Input::Key(key)).unwrap();
    viewer.input(&Input::Pointer { x: 1, y: 2 }).unwrap();
    let button = Button::Right;
    viewer.input(&Input::Button { button, down: true }).unwrap();
    let (horizontal, steps) = (false, -2);
    viewer.input(&Input::Wheel { horizontal, steps }).unwrap();
    viewer.resize(1280, 720).unwrap();
    let messages: Vec<(u16, Vec<u8>)> = (0..5).map(|_| server.receive()).collect();
    let kinds: Vec<u16> = messages.iter().map(|(k, _)| *k).collect();
    let expected = [
        wire::MSG_KEY_EVENT,
        wire::MSG_POINTER_ABS,
        wire::MSG_POINTER_BTN,
        wire::MSG_POINTER_WHEEL,
        wire::MSG_RESIZE_HINT,
    ];
    assert_eq!(kinds, expected);
    let wheel: wire::PointerWheelPayload = wire::pod_from_bytes(&messages[3].1).unwrap();
    assert_eq!(wheel.axis, 0);
    assert_eq!(wheel.delta, -2);
}

#[test]
fn a_closed_connection_ends_the_display() {
    let (mut viewer, server) = pair();
    drop(server);
    let deadline = Instant::now() + PATIENCE;

    while viewer.read(&mut Vec::new()).unwrap_or(false) {
        assert!(Instant::now() < deadline);
    }
}

#[test]
fn cursor_motion_without_visibility_change_emits_no_cursor_update() {
    let (mut viewer, server) = pair();
    let hidden = wire::CursorPosPayload {
        x: 10,
        y: 20,
        visible: 0,
        _pad: 0,
    };
    let visible = wire::CursorPosPayload {
        x: 15,
        y: 25,
        visible: 1,
        _pad: 0,
    };
    // Before any guest CursorImage arrives (e.g. reconnecting to an active GL VM),
    // CursorPos(visible=1) must never emit Change::Cursor(None) and blank the host pointer.
    server.send(wire::MSG_CURSOR_POS, &hidden, &[]);
    server.send(wire::MSG_CURSOR_POS, &visible, &[]);
    show(&server, 2);
    let initial = read(&mut viewer);
    assert!(!initial.iter().any(|c| matches!(c, Change::Cursor(_))));

    // Once a visible guest cursor shape is defined, hide -> show -> move emits only on visibility change.
    let cur_mem = memory(2 * 2 * 4, 0xff);
    let cur_meta = wire::CursorImagePayload {
        width: 2,
        height: 2,
        hot_x: 0,
        hot_y: 0,
        stride: 8,
        format: 0,
        is_dmabuf: 0,
        visible: 1,
        modifier: 0,
    };
    server.send(wire::MSG_CURSOR_IMAGE, &cur_meta, &[cur_mem.as_raw_fd()]);
    assert!(matches!(&read(&mut viewer)[..], [Change::Cursor(Some(_))]));

    server.send(wire::MSG_CURSOR_POS, &hidden, &[]);
    assert!(matches!(&read(&mut viewer)[..], [Change::Cursor(None)]));

    server.send(wire::MSG_CURSOR_POS, &visible, &[]);
    let moved = wire::CursorPosPayload {
        x: 80,
        y: 90,
        visible: 1,
        _pad: 0,
    };
    server.send(wire::MSG_CURSOR_POS, &moved, &[]);
    // Emit a frame update as a fence so we know all preceding cursor events were drained.
    show(&server, 3);
    let changes = read(&mut viewer);
    let cursor_events: Vec<_> = changes
        .iter()
        .filter(|change| matches!(change, Change::Cursor(_)))
        .collect();
    assert_eq!(cursor_events.len(), 1);
    assert!(matches!(cursor_events[0], Change::Cursor(Some(_))));
}

#[test]
fn sealed_shm_exports_zero_copy_dmabuf_when_udmabuf_is_available() {
    let (mut viewer, server) = pair();
    viewer.set_direct(true, false).unwrap();

    let stride = (WIDTH * 4).div_ceil(256) * 256;
    let size = (stride * HEIGHT) as usize;
    let pixels = crate::display::direct::SharedPixels::new(size);
    let has_udmabuf = pixels.export_dmabuf(WIDTH, HEIGHT, stride).is_some();

    if let crate::display::direct::SharedPixels::Mapped { ref memfd, .. } = pixels {
        let meta = wire::ScanoutShmPayload {
            width: WIDTH,
            height: HEIGHT,
            stride,
            format: 0x3432_5258,
            size: size as u64,
        };
        server.send(wire::MSG_SCANOUT_SHM, &meta, &[memfd.as_raw_fd()]);
        assert!(matches!(read(&mut viewer)[..], [Change::Resized]));
        assert_eq!(viewer.direct().is_some(), has_udmabuf);
        // Refusing direct cleanly drops back to CPU strips.
        viewer.set_direct(false, false).unwrap();
        assert!(viewer.direct().is_none());
        assert!(viewer.source().is_some());
    }
}

#[test]
fn vga_character_grid_stays_text_mode_even_when_hello_lacks_vga_text_flag() {
    let (mut viewer, server) = pair();
    let hello = wire::HelloPayload {
        width: 720,
        height: 400,
        console_count: 1,
        flags: wire::HELLO_FLAG_MODE_KNOWN,
    };
    server.send(wire::MSG_HELLO, &hello, &[]);
    let stride = 720 * 4;
    let size = (stride * 400) as usize;
    let pixels = crate::display::direct::SharedPixels::new(size);
    if let crate::display::direct::SharedPixels::Mapped { ref memfd, .. } = pixels {
        let meta = wire::ScanoutShmPayload {
            width: 720,
            height: 400,
            stride,
            format: 0x3432_5258,
            size: size as u64,
        };
        server.send(wire::MSG_SCANOUT_SHM, &meta, &[memfd.as_raw_fd()]);
        let _ = read(&mut viewer);
        assert!(
            viewer.text_mode(),
            "720x400 SHM surface must stretch as text mode in fullscreen even before QEMU_VGA_TEXT_FLAG arrives"
        );
    }
}

#[test]
#[ignore]
fn bench_ordinary_memory_gpu_and_cpu_paths() {
    use crate::display::{
        direct::{finish_cpu_write, SharedPixels},
        picture::{strips, strips_cached, Area, Order, Source, StripCache, Target},
    };
    use hextk::{
        application::ApplicationRuntime, toolkit_init::GtkInitialization, GdkNativeDisplayManager,
        Window,
    };

    fn cpu_seconds() -> f64 {
        // SAFETY: `getrusage` fills a POD struct for `RUSAGE_SELF`.
        unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_SELF, &mut usage);
            let u = usage.ru_utime.tv_sec as f64 + usage.ru_utime.tv_usec as f64 * 1e-6;
            let s = usage.ru_stime.tv_sec as f64 + usage.ru_stime.tv_usec as f64 * 1e-6;
            u + s
        }
    }

    // 1) Verify live Vulkan try_import_dmabuf on AMD/Intel GPU via /dev/udmabuf.
    let manager = GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let mut args = vec!["bench".to_owned()];
    let toolkit = GtkInitialization::new(&runtime);
    let ready = runtime
        .context()
        .wait_future(toolkit.init_check(&mut args), Duration::from_secs(5))
        .unwrap_or(false);
    println!("Wayland ready: {ready}");
    if ready {
        use hextk::{geometry::PixelRect, widget_object::OwnedWidget, DmabufSurface};
        use std::{cell::Cell, rc::Rc};

        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        window.widget().set_app_paintable(true).unwrap();
        window.set_default_size(1280, 720);
        let surface = DmabufSurface::new();
        window
            .set_child(Some(&OwnedWidget::new(surface.clone())))
            .unwrap();
        window.widget().show_all().unwrap();

        let (w, h) = (1920u32, 1080u32);
        let stride = (w * 4).div_ceil(256) * 256;
        let pixels = Rc::new(std::cell::RefCell::new(SharedPixels::new(
            stride as usize * h as usize,
        )));
        let (frame, dmabuf_fd) = pixels
            .borrow()
            .export_dmabuf(w, h, stride)
            .expect("udmabuf export");

        let ml = runtime.main_loop();
        let win = window.clone();
        let surf = surface.clone();
        let frame_for_draw = frame.clone();
        let drawn = Rc::new(Cell::new(0u32));
        let drawn_cb = drawn.clone();
        surface
            .widget()
            .connect_draw(move |draw| {
                let alloc = draw.widget.allocation();
                if let Ok(rect) = PixelRect::new(
                    alloc.x.into(),
                    alloc.y.into(),
                    alloc.width.max(1) as u32,
                    alloc.height.max(1) as u32,
                ) {
                    let _ = draw
                        .context
                        .paint_dmabuf_rounded(&frame_for_draw, rect, [12.0; 4], true);
                    drawn_cb.set(drawn_cb.get() + 1);
                }
                true
            })
            .unwrap();

        let ml_quit = ml.clone();
        ml.timeout_add(250, move || {
            let caps = win.dmabuf_capabilities();
            println!("GPU dmabuf caps: {caps:?}");
            let res = win.try_import_dmabuf(&frame);
            println!("udmabuf {w}x{h} (stride {stride}): try_import_dmabuf = {res:?}");
            // Also verify non-256-aligned width (1366x768 -> stride 5632).
            let stride2 = (1366u32 * 4).div_ceil(256) * 256;
            let p2 = SharedPixels::new(stride2 as usize * 768);
            if let Some((f2, _)) = p2.export_dmabuf(1366, 768, stride2) {
                println!(
                    "udmabuf 1366x768 (stride {stride2}): try_import_dmabuf = {:?}",
                    win.try_import_dmabuf(&f2)
                );
            }
            if res.is_err() {
                let _ = ml_quit.main_quit();
                return false;
            }

            // Drive 120 live frames (~2s @ 60 fps) mutating ordinary RAM + syncing + painting.
            drawn.set(0);
            let start_wall = Instant::now();
            let start_cpu = cpu_seconds();
            let ticks = Cell::new(0u32);
            let pixels = pixels.clone();
            let dmabuf_fd = dmabuf_fd.clone();
            let surf = surf.clone();
            let drawn = drawn.clone();
            let ml_done = ml_quit.clone();
            let _ = ml_quit.timeout_add(16, move || {
                let n = ticks.get();
                if n >= 120 {
                    let wall = start_wall.elapsed().as_secs_f64();
                    let cpu = cpu_seconds() - start_cpu;
                    let fps = drawn.get() as f64 / wall;
                    println!(
                        "LIVE 60fps ordinary-memory via udmabuf: {} frames in {:.2}s ({:.1} fps), cpu={:.3}s => {:.2}% CPU",
                        drawn.get(),
                        wall,
                        fps,
                        cpu,
                        (cpu / wall) * 100.0
                    );
                    let _ = ml_done.main_quit();
                    return false;
                }
                ticks.set(n + 1);
                // Touch pixels in ordinary RAM (simulating dirty-rect write) + DMA-BUF sync + queue_draw.
                {
                    let mut guard = pixels.borrow_mut();
                    let slice = guard.as_mut_slice();
                    let row = (n as usize * 16) % (h as usize);
                    slice[row * stride as usize..(row + 1) * stride as usize].fill(n as u8);
                }
                finish_cpu_write(&dmabuf_fd);
                let _ = surf.widget().queue_draw();
                true
            });
            false
        })
        .unwrap();
        ml.main().unwrap();
    }

    // 2) Benchmark CPU strip fallback (60 frames @ 1920x1080).
    let (w, h) = (1920u32, 1080u32);
    let stride = w as usize * 4;
    let mut buf = vec![0x42u8; stride * h as usize];
    let all = Area {
        x: 0,
        y: 0,
        width: w,
        height: h,
    };
    let cases = [
        ("1:1 unscaled 1920x1080 (radius=12)", Target { width: 1920, height: 1080, radius: 12, step: 1, fill_text: false }),
        ("125% scaled 1536x864 (radius=15)", Target { width: 1536, height: 864, radius: 15, step: 5, fill_text: false }),
    ];

    for (label, target) in cases {
        // Worst case: 100% changing pixels every frame (no cache hit)
        let t0 = Instant::now();
        let c0 = cpu_seconds();
        for frame in 0..60u8 {
            buf[0] = frame;
            let src = Source { width: w, height: h, stride, order: Order::Blue, flipped: false, bytes: &buf };
            let out = strips(&src, all, target);
            assert!(!out.is_empty());
        }
        let dt = t0.elapsed().as_secs_f64();
        let dc = cpu_seconds() - c0;
        println!(
            "CPU fallback [{label}] 60 FULL frames: wall={:.1}ms ({:.2}ms/f) cpu={:.1}ms => {:.1}% of 1 core @ 60fps",
            dt * 1e3,
            dt * 1e3 / 60.0,
            dc * 1e3,
            dc * 100.0
        );

        // Partial change (2 strips changed per frame despite full-frame damage) with StripCache
        let mut cache = StripCache::default();
        let src = Source { width: w, height: h, stride, order: Order::Blue, flipped: false, bytes: &buf };
        let _ = strips_cached(&src, all, target, &mut cache);
        let t0 = Instant::now();
        let c0 = cpu_seconds();
        for frame in 1..=60u8 {
            buf[200 * stride] = frame;
            buf[264 * stride] = frame;
            let src = Source { width: w, height: h, stride, order: Order::Blue, flipped: false, bytes: &buf };
            let out = strips_cached(&src, all, target, &mut cache);
            assert!(!out.is_empty());
        }
        let dt = t0.elapsed().as_secs_f64();
        let dc = cpu_seconds() - c0;
        println!(
            "CPU fallback [{label}] 60 PARTIAL (2-strip) frames w/ StripCache: wall={:.1}ms ({:.2}ms/f) cpu={:.1}ms => {:.1}% of 1 core @ 60fps",
            dt * 1e3,
            dt * 1e3 / 60.0,
            dc * 1e3,
            dc * 100.0
        );
    }
}

#[test]
fn mode_switch_redraws_even_when_the_surface_is_reused() {
    let (mut viewer, server) = pair();
    show(&server, 9);
    assert!(matches!(read(&mut viewer)[..], [Change::Resized]));
    assert!(!viewer.text_mode());

    for text in [true, false, true] {
        let hello = wire::HelloPayload {
            flags: wire::HELLO_FLAG_MODE_KNOWN | if text { wire::HELLO_FLAG_VGA_TEXT } else { 0 },
            ..Default::default()
        };
        server.send(wire::MSG_HELLO, &hello, &[]);
        let changes = read(&mut viewer);
        assert!(matches!(&changes[..], [Change::Resized, Change::Damage(area)]
            if *area == Area { x: 0, y: 0, width: WIDTH, height: HEIGHT }));
        assert_eq!(viewer.text_mode(), text);
    }
}

#[test]
fn ramfb_800x600_boot_text_fills_fullscreen_until_native_mode_takes_over() {
    let (mut viewer, server) = pair();
    let hello_text = wire::HelloPayload {
        width: 800,
        height: 600,
        console_count: 1,
        flags: wire::HELLO_FLAG_MODE_KNOWN | wire::HELLO_FLAG_VGA_TEXT,
    };
    server.send(wire::MSG_HELLO, &hello_text, &[]);
    let stride = 800 * 4;
    let file = tempfile::tempfile().unwrap();
    file.set_len((stride * 600) as u64).unwrap();
    let shm = wire::ScanoutShmPayload {
        width: 800,
        height: 600,
        stride,
        format: 0,
        size: (stride * 600) as u64,
    };
    server.send(wire::MSG_SCANOUT_SHM, &shm, &[std::os::fd::AsRawFd::as_raw_fd(&file)]);
    let _ = read(&mut viewer);
    assert!(viewer.text_mode(), "800x600 UEFI/SeaBIOS ramfb boot console must enable fullscreen text fill");

    let fullscreen = crate::display::picture::Target {
        width: 1920,
        height: 1080,
        radius: 0,
        step: 1,
        fill_text: true,
    };
    assert_eq!(
        crate::display::picture::place(800, 600, fullscreen.for_mode(viewer.text_mode())),
        Area { x: 0, y: 0, width: 1920, height: 1080 }
    );

    let hello_native = wire::HelloPayload {
        width: 800,
        height: 600,
        console_count: 1,
        flags: wire::HELLO_FLAG_MODE_KNOWN,
    };
    server.send(wire::MSG_HELLO, &hello_native, &[]);
    let _ = read(&mut viewer);
    assert!(!viewer.text_mode(), "native graphics surface must restore aspect-ratio placement");
}
