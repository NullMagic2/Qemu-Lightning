//! Module: lightning.manager.transfers.drag_broker
//! Purpose: Coordinate Host <-> Guest file and folder drag-and-drop gestures.
//! Created: 2026-12-24
//! Architecture: Pure-Rust broker operating over Inbox, drag::State, and QmpExecutor.

use super::{inbox::Inbox, stream_store::HostStreamStore, QmpExecutor};
use anyhow::{ensure, Context, Result};
use lightning_protocol::wire;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Duration,
};

pub fn queue_drop(
    streams: &HostStreamStore,
    drag: &crate::drag::State,
    paths: &[PathBuf],
    x: u64,
    y: u64,
) -> Result<()> {
    ensure!(
        !paths.is_empty() && paths.len() <= wire::MAX_QUEUE_FILES as usize,
        "Invalid drop file count"
    );
    ensure!(
        x <= wire::COORDINATE_MAX && y <= wire::COORDINATE_MAX,
        "Invalid drop coordinates"
    );
    ensure!(
        drag.incoming
            .lock()
            .map_err(|_| anyhow::anyhow!("Drag state unavailable"))?
            .len()
            < wire::MAX_QUEUE_FILES as usize,
        "Drop queue is full"
    );
    // Register metadata only (zero disk copy on host) so drops of any size start instantaneously.
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        files.push(streams.register(std::slice::from_ref(path))?);
    }
    drag.incoming
        .lock()
        .map_err(|_| anyhow::anyhow!("Drag state unavailable"))?
        .push(crate::drag::Drop { files, x, y });
    Ok(())
}

pub fn sync_display_drag(
    socket: &Path,
    qmp: &dyn QmpExecutor,
    streams: &HostStreamStore,
    drag: &crate::drag::State,
) -> Result<()> {
    let mut offer = drag
        .outgoing
        .lock()
        .map_err(|_| anyhow::anyhow!("Drag state unavailable"))?;
    // The manager that owns this VM already has the button state and
    // a waiting HexTk source. Do not race it through QMP and back.
    if drag.local_gesture.load(Ordering::Acquire) {
        return Ok(());
    }
    let paths = offer.offer.take()
        .filter(|(when, _)| when.elapsed() < Duration::from_secs(5))
        .map(|(_, paths)| paths)
        .unwrap_or_default();
    drop(offer);
    let reply = qmp.execute(
        socket,
        "x-lightning-file-drag",
        serde_json::json!({"offer": paths}),
    )?;
    drag.set_armed(reply["armed"].as_bool().unwrap_or(false));
    let paths: Vec<PathBuf> = serde_json::from_value(reply["paths"].clone())?;
    if !paths.is_empty() {
        let x = reply["x"].as_u64().context("Missing drop x")?;
        let y = reply["y"].as_u64().context("Missing drop y")?;
        queue_drop(streams, drag, &paths, x, y)?;
    }
    Ok(())
}

pub fn serve_poll(
    stream: &mut impl Write,
    streams: &HostStreamStore,
    drag: &crate::drag::State,
    qmp: &dyn QmpExecutor,
) -> Result<()> {
    if let Some(socket) = drag
        .console
        .lock()
        .map_err(|_| anyhow::anyhow!("Drag state unavailable"))?
        .clone()
    {
        sync_display_drag(&socket, qmp, streams, drag)?;
    }
    stream.write_all(&[wire::SUCCESS])?;
    wire::u64_write(stream, drag.armed.load(Ordering::Acquire) as u64)?;
    let mut incoming = drag
        .incoming
        .lock()
        .map_err(|_| anyhow::anyhow!("Drag state unavailable"))?;
    wire::u64_write(stream, incoming.len() as u64)?;
    for drop in incoming.iter() {
        wire::u64_write(stream, drop.x)?;
        wire::u64_write(stream, drop.y)?;
        wire::u64_write(stream, drop.files.len() as u64)?;
        for (id, name) in &drop.files {
            wire::text_write(stream, id)?;
            wire::text_write(stream, name)?;
        }
    }
    incoming.clear();
    Ok(())
}

pub fn serve_export(
    stream: &mut (impl Read + Write),
    inbox: &Inbox,
    drag: &crate::drag::State,
) -> Result<()> {
    ensure!(
        drag.armed.load(Ordering::Acquire),
        "No display drag gesture active"
    );
    let paths = inbox.receive_batch_into_received(stream)?;
    drag.publish_outgoing(paths)
        .map_err(anyhow::Error::msg)?;
    stream.write_all(&[wire::SUCCESS])?;
    Ok(())
}

pub fn serve_export_tree(
    stream: &mut (impl Read + Write),
    inbox: &Inbox,
    drag: &crate::drag::State,
) -> Result<()> {
    ensure!(
        drag.armed.load(Ordering::Acquire),
        "No display drag gesture active"
    );
    let paths = inbox.receive_tree_into_received(stream)?;
    drag.publish_outgoing(paths)
        .map_err(anyhow::Error::msg)?;
    stream.write_all(&[wire::SUCCESS])?;
    Ok(())
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use std::{sync::Mutex, time::Instant};

    struct MockQmp {
        reply: serde_json::Value,
        seen_offers: Mutex<Vec<Vec<String>>>,
    }

    impl QmpExecutor for MockQmp {
        fn execute(
            &self,
            _socket: &Path,
            command: &str,
            arguments: serde_json::Value,
        ) -> Result<serde_json::Value> {
            assert_eq!(command, "x-lightning-file-drag");
            let offer: Vec<String> = serde_json::from_value(arguments["offer"].clone())?;
            self.seen_offers.lock().unwrap().push(offer);
            Ok(self.reply.clone())
        }
    }

    #[test]
    fn a_local_gesture_keeps_its_offer_until_release() {
        let drag = crate::drag::State::default();
        let qmp = MockQmp { reply: serde_json::Value::Null, seen_offers: Mutex::default() };
        drag.set_gesture(true, true);
        drag.publish_outgoing(vec![PathBuf::from("file.txt")]).unwrap();
        sync_display_drag(Path::new("unused"), &qmp, &HostStreamStore::default(), &drag).unwrap();
        assert!(qmp.seen_offers.lock().unwrap().is_empty());
        drag.set_armed(false);
        assert!(drag.outgoing.lock().unwrap().offer.is_some());
        drag.set_gesture(false, true);
        assert!(drag.outgoing.lock().unwrap().offer.is_none());
        assert!(drag.publish_outgoing(vec![PathBuf::from("late.txt")]).is_err());
    }

    #[test]
    fn sync_display_drag_offers_guest_files_and_queues_host_drop_without_qemu() {
        let dir = tempfile::tempdir().unwrap();
        let host_file = dir.path().join("drop.txt");
        std::fs::write(&host_file, b"hello").unwrap();
        let streams = HostStreamStore::default();
        let drag = crate::drag::State::default();
        drag.outgoing.lock().unwrap().offer = Some((Instant::now(), vec![PathBuf::from("/tmp/out.txt")]));
        let qmp = MockQmp {
            reply: serde_json::json!({
                "armed": true,
                "paths": [host_file],
                "x": 500,
                "y": 750,
            }),
            seen_offers: Mutex::new(Vec::new()),
        };

        sync_display_drag(Path::new("/tmp/mock.qmp"), &qmp, &streams, &drag).unwrap();
        assert!(drag.armed.load(Ordering::Acquire));
        assert!(drag.outgoing.lock().unwrap().offer.is_none());
        assert_eq!(
            *qmp.seen_offers.lock().unwrap(),
            vec![vec!["/tmp/out.txt".to_owned()]]
        );
        let drops = drag.incoming.lock().unwrap();
        assert_eq!(drops.len(), 1);
        assert_eq!((drops[0].x, drops[0].y), (500, 750));
        assert_eq!(drops[0].files.len(), 1);
        assert_eq!(drops[0].files[0].1, "drop.txt");
    }
}
