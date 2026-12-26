//! Integration and mock-trait tests for lightning.manager.transfers.
use super::{
    clipboard_broker::ClipboardBroker, wire, Bridge, NullPhotoDecoder, PhotoDecoder,
};
use crate::clipboard::{ClipboardContent, InMemoryClipboard};
use anyhow::Result;
use std::{
    fs,
    io::{Cursor, Write},
    net::TcpStream,
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

const TEST_EPOCH: &str = "1752fe79-6ad5-45a2-a712-5f6603069d84";

fn connect(bridge: &Bridge, operation: u8) -> TcpStream {
    let mut stream = TcpStream::connect(("127.0.0.1", bridge.port())).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(wire::IO_SECONDS)))
        .unwrap();
    wire::authenticate(&mut stream, bridge.token(), operation).unwrap();
    stream
}

struct StubDecoder(Result<Vec<u8>, &'static str>);
impl PhotoDecoder for StubDecoder {
    fn decode_to_png(&self, _: &[u8]) -> Result<Vec<u8>> {
        self.0.clone().map_err(|e| anyhow::anyhow!(e))
    }
}
struct Duplex(Cursor<Vec<u8>>, Vec<u8>);
impl std::io::Read for Duplex {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> { self.0.read(buf) }
}
impl Write for Duplex {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> { self.1.write(buf) }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

#[test]
fn clipboard_broker_serves_host_files_without_qemu() {
    let root = tempfile::tempdir().unwrap();
    let host_file = root.path().join("photo.txt");
    fs::write(&host_file, b"copied host file").unwrap();
    let host_cb = Arc::new(InMemoryClipboard::with_epoch(TEST_EPOCH));
    host_cb.set_host_content(ClipboardContent {
        text: Some(host_file.to_string_lossy().into_owned()),
        html: None,
        png: None,
        files: vec![host_file],
    });
    let broker = ClipboardBroker::new(host_cb);
    assert!(broker.set_enabled(true));

    let mut req = Vec::new();
    wire::ClipboardVersion { epoch: TEST_EPOCH.into(), revision: 1 }.write(&mut req).unwrap();
    wire::clipboard_bundle_write(&mut req, None).unwrap();
    let mut duplex = Duplex(Cursor::new(req), Vec::new());
    broker.serve_formats(&mut duplex, &StubDecoder(Err("unused")), true).unwrap();

    let mut resp = Cursor::new(duplex.1);
    wire::check_status(&mut resp).unwrap();
    let reply = wire::ClipboardBundleReply::read(&mut resp).unwrap();
    let bundle = reply.bundle.unwrap();
    assert!(bundle.text.is_none() && bundle.files.len() == 1);
    assert_eq!(bundle.files[0].relative_path, "photo.txt");

    let mut get_req = Vec::new();
    wire::text_write(&mut get_req, &bundle.files[0].id).unwrap();
    let mut get_duplex = Duplex(Cursor::new(get_req), Vec::new());
    broker.serve_get_file(&mut get_duplex).unwrap();
    let mut get_resp = Cursor::new(get_duplex.1);
    wire::check_status(&mut get_resp).unwrap();
    let size = wire::u64_read(&mut get_resp).unwrap();
    let mut content = Vec::new();
    wire::receive_file(&mut get_resp, &mut content, size).unwrap();
    assert_eq!(content, b"copied host file");

    let store = super::stream_store::HostStreamStore::default();
    let mut range_req = Vec::new();
    wire::text_write(&mut range_req, &bundle.files[0].id).unwrap();
    wire::u64_write(&mut range_req, 0).unwrap();
    wire::u64_write(&mut range_req, 7).unwrap();
    wire::u64_write(&mut range_req, 4).unwrap();
    let mut range_stream = Duplex(Cursor::new(range_req), Vec::new());
    store.serve_read(&broker, &mut range_stream).unwrap();
    let mut range_resp = Cursor::new(range_stream.1);
    wire::check_status(&mut range_resp).unwrap();
    assert_eq!(wire::u64_read(&mut range_resp).unwrap(), 4);
    let mut slice = [0u8; 4];
    std::io::Read::read_exact(&mut range_resp, &mut slice).unwrap();
    assert_eq!(&slice, b"host");
}

#[test]
fn clipboard_is_opt_in_and_authenticates_before_accessing_host_clipboard() {
    let root = tempfile::tempdir().unwrap();
    let host_cb = Arc::new(InMemoryClipboard::with_epoch(TEST_EPOCH));
    let rev = host_cb.set_host_content(ClipboardContent {
        text: Some("Καλημέρα 🌈".into()),
        ..Default::default()
    });
    let bridge = Bridge::open_with_backends(
        root.path().join("bridge"),
        Arc::new(NullPhotoDecoder),
        host_cb.clone(),
    )
    .unwrap();
    let mut disabled = connect(&bridge, wire::CLIPBOARD_SYNC);
    assert!(wire::check_status(&mut disabled).is_err());

    bridge.set_clipboard_enabled(true);
    let mut unauthorized = TcpStream::connect(("127.0.0.1", bridge.port())).unwrap();
    unauthorized.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    wire::authenticate(&mut unauthorized, &"x".repeat(wire::TOKEN_BYTES), wire::CLIPBOARD_SYNC).unwrap();
    assert!(wire::check_status(&mut unauthorized).is_err());

    // Guest polls with stale revision -> receives host text directly without QMP.
    let mut request = connect(&bridge, wire::CLIPBOARD_SYNC);
    wire::ClipboardVersion { epoch: TEST_EPOCH.into(), revision: 1 }.write(&mut request).unwrap();
    wire::clipboard_write(&mut request, Some("Café 🌈")).unwrap();
    wire::check_status(&mut request).unwrap();
    let reply = wire::ClipboardReply::read(&mut request).unwrap();
    assert_eq!(reply.version.revision, rev);
    assert_eq!(reply.text.as_deref(), Some("Καλημέρα 🌈"));
    assert!(!reply.accepted && !reply.waiting);

    // Guest publishes with current revision -> host clipboard updates directly!
    let mut publish = connect(&bridge, wire::CLIPBOARD_SYNC);
    wire::ClipboardVersion { epoch: TEST_EPOCH.into(), revision: rev }.write(&mut publish).unwrap();
    wire::clipboard_write(&mut publish, Some("Café 🌈")).unwrap();
    wire::check_status(&mut publish).unwrap();
    let pub_reply = wire::ClipboardReply::read(&mut publish).unwrap();
    assert!(pub_reply.accepted && pub_reply.version.revision == rev + 1);
    assert_eq!(host_cb.current_content().text.as_deref(), Some("Café 🌈"));
}

#[test]
fn drag_protocol_requires_gesture_and_publishes_complete_batches() {
    let root = tempfile::tempdir().unwrap();
    let bridge = Bridge::open(root.path().join("bridge")).unwrap();
    let mut rejected = connect(&bridge, wire::DRAG_EXPORT);
    wire::u64_write(&mut rejected, 1).unwrap();
    assert!(wire::check_status(&mut rejected).is_err());
    assert!(bridge.drag.outgoing.lock().unwrap().is_none());
    bridge.drag.armed.store(true, Ordering::Release);
    let mut export = connect(&bridge, wire::DRAG_EXPORT);
    wire::u64_write(&mut export, 2).unwrap();
    for name in ["café.txt", "second.bin"] {
        wire::text_write(&mut export, name).unwrap();
        wire::u64_write(&mut export, 3).unwrap();
        export.write_all(b"abc").unwrap();
    }
    wire::check_status(&mut export).unwrap();
    let (_, files) = bridge.drag.outgoing.lock().unwrap().take().unwrap();
    assert_eq!(files.len(), 2);
    for path in files {
        assert_eq!(fs::read(path).unwrap(), b"abc");
    }
    bridge.drag.incoming.lock().unwrap().push(crate::drag::Drop {
        files: vec![("0123456789abcdef0123456789abcdef".into(), "file.txt".into())],
        x: 123,
        y: 456,
    });
    let mut poll = connect(&bridge, wire::DRAG_POLL);
    wire::check_status(&mut poll).unwrap();
    assert_eq!(wire::u64_read(&mut poll).unwrap(), 1);
    assert_eq!(wire::u64_read(&mut poll).unwrap(), 1);
    assert_eq!(wire::u64_read(&mut poll).unwrap(), 123);
    assert_eq!(wire::u64_read(&mut poll).unwrap(), 456);
    assert_eq!(wire::u64_read(&mut poll).unwrap(), 1);
    assert_eq!(wire::text_read(&mut poll).unwrap(), "0123456789abcdef0123456789abcdef");
    assert_eq!(wire::text_read(&mut poll).unwrap(), "file.txt");
    assert!(bridge.drag.incoming.lock().unwrap().is_empty());
}

#[test]
fn bidirectional_transfer_and_invalid_token() {
    let root = tempfile::tempdir().unwrap();
    let bridge = Bridge::open(root.path().join("bridge")).unwrap();
    let payload = b"transfer payload\0with binary data";
    let source = root.path().join("from host.txt");
    fs::write(&source, payload).unwrap();
    bridge.queue(&source).unwrap();
    let mut list = connect(&bridge, wire::LIST);
    wire::check_status(&mut list).unwrap();
    assert_eq!(wire::u64_read(&mut list).unwrap(), 1);
    let id = wire::text_read(&mut list).unwrap();
    assert_eq!(wire::text_read(&mut list).unwrap(), "from host.txt");
    assert_eq!(wire::u64_read(&mut list).unwrap(), payload.len() as u64);
    let mut get = connect(&bridge, wire::GET);
    wire::text_write(&mut get, &id).unwrap();
    wire::check_status(&mut get).unwrap();
    let size = wire::u64_read(&mut get).unwrap();
    let mut received = Vec::new();
    wire::receive_file(&mut get, &mut received, size).unwrap();
    assert_eq!(received, payload);
    let mut ack = connect(&bridge, wire::ACK);
    wire::text_write(&mut ack, &id).unwrap();
    wire::check_status(&mut ack).unwrap();
    let mut put = connect(&bridge, wire::PUT);
    wire::text_write(&mut put, "from guest.txt").unwrap();
    wire::u64_write(&mut put, payload.len() as u64).unwrap();
    put.write_all(payload).unwrap();
    wire::check_status(&mut put).unwrap();
    let (connected, files, queued) = bridge.status().unwrap();
    assert!(connected && queued == 0 && files.len() == 1);
    assert_eq!(fs::read(&files[0]).unwrap(), payload);
    let mut rejected = TcpStream::connect(("127.0.0.1", bridge.port())).unwrap();
    rejected.set_read_timeout(Some(Duration::from_secs(wire::IO_SECONDS))).unwrap();
    wire::authenticate(&mut rejected, &"0".repeat(wire::TOKEN_BYTES), wire::LIST).unwrap();
    assert!(wire::check_status(&mut rejected).is_err());
}

#[test]
fn incomplete_transfers_are_hidden_from_guest_and_host() {
    let root = tempfile::tempdir().unwrap();
    let bridge = Bridge::open(root.path().join("bridge")).unwrap();
    let outgoing = tempfile::tempdir_in(bridge.root().join("pending")).unwrap();
    let incoming = tempfile::tempdir_in(bridge.root().join("received")).unwrap();
    fs::write(outgoing.path().join("partial.txt"), b"incomplete").unwrap();
    fs::write(incoming.path().join("partial.txt"), b"incomplete").unwrap();
    let (_, files, queued) = bridge.status().unwrap();
    assert!(files.is_empty() && queued == 0);
    let mut list = connect(&bridge, wire::LIST);
    wire::check_status(&mut list).unwrap();
    assert_eq!(wire::u64_read(&mut list).unwrap(), 0);
    let source = root.path().join("complete.txt");
    fs::write(&source, b"complete").unwrap();
    bridge.queue(&source).unwrap();
    let mut list = connect(&bridge, wire::LIST);
    wire::check_status(&mut list).unwrap();
    assert_eq!(wire::u64_read(&mut list).unwrap(), 1);
    assert!(wire::valid_token_id(&wire::text_read(&mut list).unwrap()));
    assert_eq!(wire::text_read(&mut list).unwrap(), "complete.txt");
}

#[test]
fn traversal_oversize_and_interrupted_upload_are_rejected() {
    let root = tempfile::tempdir().unwrap();
    let bridge = Bridge::open(root.path().join("bridge")).unwrap();
    for name in ["../escape", "C:\\file", "CON.txt", "bad."] {
        assert!(wire::filename(name).is_err());
    }
    let mut put = connect(&bridge, wire::PUT);
    wire::text_write(&mut put, "safe.txt").unwrap();
    wire::u64_write(&mut put, wire::MAX_FILE_BYTES + 1).unwrap();
    assert!(wire::check_status(&mut put).is_err());
    let mut interrupted = connect(&bridge, wire::PUT);
    wire::text_write(&mut interrupted, "unfinished.txt").unwrap();
    wire::u64_write(&mut interrupted, wire::MAX_FILE_BYTES).unwrap();
    interrupted.shutdown(std::net::Shutdown::Write).unwrap();
    assert!(wire::check_status(&mut interrupted).is_err());
    assert!(bridge.status().unwrap().1.is_empty());
    fs::write(root.path().join("bridge/connection.json"), br#"{"port":12345,"token":""}"#).unwrap();
    assert!(Bridge::open(root.path().join("bridge")).is_err());
}

#[test]
fn guest_to_host_file_and_folder_clipboard_stages_and_publishes_directly() {
    let root = tempfile::tempdir().unwrap();
    let host_cb = Arc::new(InMemoryClipboard::with_epoch(TEST_EPOCH));
    let bridge = Bridge::open_with_backends(
        root.path().join("bridge"),
        Arc::new(NullPhotoDecoder),
        host_cb.clone(),
    )
    .unwrap();
    bridge.set_clipboard_enabled(true);
    let guest_src = root.path().join("guest_src");
    fs::create_dir_all(guest_src.join("Project/docs")).unwrap();
    fs::create_dir_all(guest_src.join("Project/empty")).unwrap();
    fs::write(guest_src.join("Project/docs/readme.md"), b"# Project\n").unwrap();
    fs::write(guest_src.join("notes.txt"), b"top-level note").unwrap();

    let roots = vec![guest_src.join("Project"), guest_src.join("notes.txt")];
    let (entries, _) = wire::collect_local_tree(&roots, wire::MAX_CLIPBOARD_FILES, wire::MAX_CLIPBOARD_TOTAL_BYTES).unwrap();
    let mut request = connect(&bridge, wire::CLIPBOARD_PUT_FILES);
    wire::ClipboardVersion { epoch: TEST_EPOCH.into(), revision: 1 }.write(&mut request).unwrap();
    wire::clipboard_bundle_write(&mut request, None).unwrap();
    wire::write_collected_tree(&mut request, &entries, wire::MAX_CLIPBOARD_TOTAL_BYTES).unwrap();
    wire::check_status(&mut request).unwrap();
    let reply = wire::ClipboardBundleReply::read(&mut request).unwrap();
    assert!(reply.accepted && reply.version.revision == 2);

    let staged: Vec<PathBuf> = host_cb.current_content().files;
    assert_eq!(staged.len(), 2);
    assert!(staged[0].join("empty").is_dir());
    assert_eq!(fs::read(staged[0].join("docs/readme.md")).unwrap(), b"# Project\n");
    assert_eq!(fs::read(&staged[1]).unwrap(), b"top-level note");
}

#[test]
fn bidirectional_folder_drag_and_drop_preserves_nested_trees_and_empty_dirs() {
    let root = tempfile::tempdir().unwrap();
    let bridge = Bridge::open(root.path().join("bridge")).unwrap();
    let guest_folder = root.path().join("FromGuest/Sub");
    fs::create_dir_all(&guest_folder).unwrap();
    fs::create_dir_all(root.path().join("FromGuest/Empty")).unwrap();
    fs::write(guest_folder.join("hello.txt"), b"from guest folder").unwrap();
    bridge.drag.armed.store(true, Ordering::Release);
    let (entries, _) = wire::collect_local_tree(&[root.path().join("FromGuest")], wire::MAX_CLIPBOARD_FILES, wire::MAX_FILE_BYTES).unwrap();
    let mut export = connect(&bridge, wire::DRAG_EXPORT_TREE);
    wire::write_collected_tree(&mut export, &entries, wire::MAX_FILE_BYTES).unwrap();
    wire::check_status(&mut export).unwrap();
    let (_, outgoing) = bridge.drag.outgoing.lock().unwrap().take().unwrap();
    assert_eq!(outgoing.len(), 1);
    assert!(outgoing[0].join("Empty").is_dir());
    assert_eq!(fs::read(outgoing[0].join("Sub/hello.txt")).unwrap(), b"from guest folder");
    let (_, received_items, _) = bridge.status().unwrap();
    assert!(received_items.len() == 1 && received_items[0].is_dir());

    let host_folder = root.path().join("FromHost/Nested");
    fs::create_dir_all(&host_folder).unwrap();
    fs::write(host_folder.join("data.bin"), [9u8, 8, 7]).unwrap();
    let host_file = root.path().join("plain.txt");
    fs::write(&host_file, b"plain").unwrap();
    bridge.queue_drop(&[root.path().join("FromHost"), host_file], 1000, 2000).unwrap();
    let mut poll = connect(&bridge, wire::DRAG_POLL);
    wire::check_status(&mut poll).unwrap();
    let _armed = wire::u64_read(&mut poll).unwrap();
    assert_eq!(wire::u64_read(&mut poll).unwrap(), 1);
    assert_eq!(wire::u64_read(&mut poll).unwrap(), 1000);
    assert_eq!(wire::u64_read(&mut poll).unwrap(), 2000);
    assert_eq!(wire::u64_read(&mut poll).unwrap(), 2);
    let guest_downloads = root.path().join("guest_downloads");
    for expected_name in ["FromHost", "plain.txt"] {
        let id = wire::text_read(&mut poll).unwrap();
        assert_eq!(wire::text_read(&mut poll).unwrap(), expected_name);
        let mut get_tree = connect(&bridge, wire::GET_TREE);
        wire::text_write(&mut get_tree, &id).unwrap();
        wire::check_status(&mut get_tree).unwrap();
        let dst = guest_downloads.join(&id);
        fs::create_dir_all(&dst).unwrap();
        let top = wire::read_tree(&mut get_tree, &dst, wire::MAX_CLIPBOARD_FILES, wire::MAX_FILE_BYTES, |_| Ok(())).unwrap();
        assert_eq!(top, vec![expected_name]);
        let mut ack = connect(&bridge, wire::ACK);
        wire::text_write(&mut ack, &id).unwrap();
        wire::check_status(&mut ack).unwrap();
    }
    assert_eq!(bridge.status().unwrap().2, 0);
}

#[test]
#[ignore = "Requires an isolated Wine prefix and QL_WINDOWS_TEST pointing to QemuTransfers-test.exe"]
fn windows_folder_batch() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("selection");
    fs::create_dir_all(folder.join("empty")).unwrap();
    for n in 0..1024u32 {
        fs::write(folder.join(n.to_string()), n.to_le_bytes()).unwrap();
    }
    fs::write(folder.join("large"), vec![42;32*1024*1024]).unwrap();
    let clipboard = Arc::new(InMemoryClipboard::with_epoch(TEST_EPOCH));
    clipboard.set_host_content(ClipboardContent { files: vec![folder], ..Default::default() });
    let bridge = Bridge::open_with_backends(root.path().join("bridge"), Arc::new(NullPhotoDecoder), clipboard).unwrap();
    bridge.set_clipboard_enabled(true);
    fs::write(root.path().join("fixture.conf"),format!("127.0.0.1:{}\n{}\n",bridge.port(),bridge.token())).unwrap();
    let result = std::process::Command::new("wine")
        .arg(std::env::var_os("QL_WINDOWS_TEST").unwrap())
        .args(["--ignored","--exact","download::tests::receive_fixture","--nocapture"])
        .current_dir(root.path()).status().unwrap();
    assert!(result.success());
    assert_eq!(fs::read_dir(root.path().join("guest/Clipboard")).unwrap().count(),1);
}

#[test]
#[ignore = "Requires Wine, QL_WINDOWS_TEST, and 8 GiB of temporary space"]
fn windows_folder_resume() {
    use std::io::{Seek, SeekFrom};
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("selection");
    fs::create_dir_all(folder.join("empty")).unwrap();
    let source = folder.join("large");
    let mut file = fs::File::create(&source).unwrap();
    for i in 0..3720u64 {
        file.seek(SeekFrom::Start(i * 1024 * 1024)).unwrap();
        file.write_all(&i.to_le_bytes()).unwrap();
    }
    file.set_len(3720 * 1024 * 1024).unwrap();
    drop(file);
    let bridge = Bridge::open_with_backends(root.path().join("bridge"), Arc::new(NullPhotoDecoder),
        Arc::new(InMemoryClipboard::with_epoch(TEST_EPOCH))).unwrap();
    let inbox = super::inbox::Inbox::queue_only(bridge.root().to_owned()).unwrap();
    let (id, _) = inbox.queue_tree_item(&folder).unwrap();
    fs::write(root.path().join("fixture.id"), &id).unwrap();
    // Proxy cuts the actual TCP stream, including once inside the first
    // header, once in the data and again at 2291.7 MiB (61%).
    let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = proxy.local_addr().unwrap().port();
    let host = bridge.port();
    fs::write(root.path().join("fixture.conf"),format!("127.0.0.1:{port}\n{}\n",bridge.token())).unwrap();
    let relay = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let mut cursor = 0;
        for end in [13u64, 2097169, 2403021620, u64::MAX] {
            let mut guest = proxy.accept().unwrap().0;
            let mut server = TcpStream::connect(("127.0.0.1", host)).unwrap();
            let mut from = guest.try_clone().unwrap();
            let mut to = server.try_clone().unwrap();
            let reverse = std::thread::spawn(move || {
                let _ = std::io::copy(&mut from, &mut to);
                let _ = to.shutdown(std::net::Shutdown::Write);
            });
            if end == u64::MAX {
                std::io::copy(&mut server, &mut guest).unwrap();
            } else {
                // Operation acceptance, snapshot acceptance, payload size.
                let n = 10 + end - cursor;
                assert_eq!(std::io::copy(&mut server.take(n), &mut guest).unwrap(), n);
                guest.flush().unwrap();
                guest.shutdown(std::net::Shutdown::Both).unwrap();
                eprintln!("Interrupted at {end} bytes");
                cursor = end;
            }
            reverse.join().unwrap();
        }
    });
    let result = std::process::Command::new("wine")
        .arg(std::env::var_os("QL_WINDOWS_TEST").unwrap())
        .args(["--ignored","--exact","range::tests::resume_fixture","--nocapture"])
        .current_dir(root.path()).status().unwrap();
    assert!(result.success());
    relay.join().unwrap();
    assert!(root.path().join("guest/selection/empty").is_dir());
    assert!(std::process::Command::new("cmp").arg(&source)
        .arg(root.path().join("guest/selection/large")).status().unwrap().success());
}
