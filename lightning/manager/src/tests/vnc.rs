//! Module: lightning.manager.tests.vnc
//! Purpose: Check the compatibility display connection.
//! Created: 2026-12-25
//! Architecture: A stand-in RFB server plays QEMU's side on another thread.
use crate::display::{
    engine::{Button, Change, Guest, Input, Key, COORDINATES},
    picture::Area,
    sound::newest,
    vnc::Vnc,
};
use flate2::{write::ZlibEncoder, Compression};
use std::{
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    thread,
    time::{Duration, Instant},
};

const WIDTH: u16 = 4;
const HEIGHT: u16 = 3;
const PATIENCE: Duration = Duration::from_secs(5);
const RAW: i32 = 0;
const COPY: i32 = 1;
const ZLIB: i32 = 6;
const DESKTOP_SIZE: i32 = -223;
const SCAN_CODES: i32 = -258;
const FORMAT_MESSAGE: usize = 20;
const UPDATE_REQUEST: usize = 10;

fn exactly(stream: &mut UnixStream, length: usize) -> Vec<u8> {
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).unwrap();
    bytes
}

/// Greet the client, then swallow its settings and first update request.
fn greet(mut stream: UnixStream) -> UnixStream {
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    stream.write_all(b"RFB 003.008\n").unwrap();
    assert_eq!(exactly(&mut stream, 12), b"RFB 003.008\n");
    stream.write_all(&[1, 1]).unwrap();
    assert_eq!(exactly(&mut stream, 1), [1]);
    stream.write_all(&[0; 4]).unwrap();
    exactly(&mut stream, 1);
    let mut head = Vec::new();
    head.extend(WIDTH.to_be_bytes());
    head.extend(HEIGHT.to_be_bytes());
    head.extend([0; 16]);
    head.extend(4u32.to_be_bytes());
    head.extend(b"QEMU");
    stream.write_all(&head).unwrap();
    exactly(&mut stream, FORMAT_MESSAGE);
    let encodings = exactly(&mut stream, 4);
    let count = usize::from(u16::from_be_bytes([encodings[2], encodings[3]]));
    exactly(&mut stream, count * 4);
    exactly(&mut stream, UPDATE_REQUEST);
    stream
}

fn pair(compress: bool) -> (Vnc, UnixStream) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("vnc");
    let listener = UnixListener::bind(&path).unwrap();
    let server = thread::spawn(move || greet(listener.accept().unwrap().0));
    let vnc = Vnc::connect(&path, compress, true).unwrap();
    (vnc, server.join().unwrap())
}

fn update(count: u16) -> Vec<u8> {
    let mut message = vec![0, 0];
    message.extend(count.to_be_bytes());
    message
}

fn rectangle(place: [u16; 4], encoding: i32, body: &[u8]) -> Vec<u8> {
    let mut message: Vec<u8> = place.iter().flat_map(|value| value.to_be_bytes()).collect();
    message.extend(encoding.to_be_bytes());
    message.extend(body);
    message
}

/// Read until a whole frame has arrived.
fn frame(vnc: &mut Vnc) -> Vec<Change> {
    let deadline = Instant::now() + PATIENCE;
    let mut changes = Vec::new();

    while !matches!(changes.last(), Some(Change::Frame)) {
        assert!(Instant::now() < deadline);
        vnc.read(&mut changes).unwrap();
    }
    changes
}

fn pixel(vnc: &mut Vnc, x: usize, y: usize) -> u8 {
    let source = vnc.source().unwrap();
    source.bytes[y * source.stride + x * 4]
}

#[test]
fn raw_and_copied_rectangles_update_the_picture() {
    let (mut vnc, mut server) = pair(false);
    let mut message = update(2);
    message.extend(rectangle([1, 0, 2, 1], RAW, &[9; 8]));
    message.extend(rectangle([0, 2, 2, 1], COPY, &[0, 1, 0, 0]));
    // Split the message to check that partial data waits for the rest.
    let (first, rest) = message.split_at(21);
    server.write_all(first).unwrap();
    let mut early = Vec::new();
    vnc.read(&mut early).unwrap();
    assert!(early.is_empty());
    server.write_all(rest).unwrap();
    let changes = frame(&mut vnc);
    let area = Area {
        x: 1,
        y: 0,
        width: 2,
        height: 1,
    };
    assert!(matches!(changes[0], Change::Damage(damage) if damage == area));
    assert_eq!((pixel(&mut vnc, 0, 0), pixel(&mut vnc, 1, 0)), (0, 9));
    assert_eq!((pixel(&mut vnc, 0, 2), pixel(&mut vnc, 2, 2)), (9, 0));
}

#[test]
fn compressed_rectangles_share_one_stream() {
    let (mut vnc, mut server) = pair(true);
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());

    for value in [5u8, 6] {
        encoder.write_all(&[value; 8]).unwrap();
        encoder.flush().unwrap();
        let data = std::mem::take(encoder.get_mut());
        let mut body = (data.len() as u32).to_be_bytes().to_vec();
        body.extend(data);
        let mut message = update(1);
        message.extend(rectangle([0, 0, 2, 1], ZLIB, &body));
        server.write_all(&message).unwrap();
        frame(&mut vnc);
        assert_eq!(pixel(&mut vnc, 1, 0), value);
    }
}

#[test]
fn a_new_guest_size_replaces_the_picture() {
    let (mut vnc, mut server) = pair(false);
    let mut message = update(1);
    message.extend(rectangle([0, 0, 7, 5], DESKTOP_SIZE, &[]));
    server.write_all(&message).unwrap();
    let changes = frame(&mut vnc);
    assert!(changes
        .iter()
        .any(|change| matches!(change, Change::Resized)));
    let source = vnc.source().unwrap();
    assert_eq!((source.width, source.height), (7, 5));
}

#[test]
fn rectangles_outside_the_picture_end_the_connection() {
    let (mut vnc, mut server) = pair(false);
    let mut message = update(1);
    message.extend(rectangle([3, 0, 2, 1], RAW, &[0; 8]));
    server.write_all(&message).unwrap();
    let deadline = Instant::now() + PATIENCE;

    while vnc.read(&mut Vec::new()).is_ok() {
        assert!(Instant::now() < deadline);
    }
}

#[test]
fn keys_and_pointer_use_the_server_format() {
    let (mut vnc, mut server) = pair(false);
    let key = Key {
        evdev: 103,
        symbol: 0xff52,
        down: true,
    };
    vnc.input(&Input::Key(key)).unwrap();
    assert_eq!(exactly(&mut server, 8), [4, 1, 0, 0, 0, 0, 0xff, 0x52]);

    let mut message = update(1);
    message.extend(rectangle([0; 4], SCAN_CODES, &[]));
    server.write_all(&message).unwrap();
    frame(&mut vnc);
    vnc.input(&Input::Key(key)).unwrap();
    let expected = [255, 0, 0, 1, 0, 0, 0xff, 0x52, 0, 0, 0, 0xc8];
    assert_eq!(exactly(&mut server, 12), expected);

    let (x, y) = (COORDINATES, 0);
    vnc.input(&Input::Pointer { x, y }).unwrap();
    assert_eq!(exactly(&mut server, 6), [5, 0, 0, WIDTH as u8 - 1, 0, 0]);
    let button = Button::Right;
    vnc.input(&Input::Button { button, down: true }).unwrap();
    assert_eq!(exactly(&mut server, 6)[1], 4);
}

#[test]
fn late_sound_loses_its_oldest_whole_frames() {
    let samples: Vec<u8> = (0..20).collect();
    assert_eq!(newest(&samples, 20), &samples[..]);
    assert_eq!(newest(&samples, 10), &samples[12..]);
}
