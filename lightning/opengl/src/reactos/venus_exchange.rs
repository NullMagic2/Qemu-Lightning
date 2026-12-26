// Module: qemu_lightning.opengl.reactos.venus_exchange
// Purpose: Pure-Rust NT5 Venus IOCTL packet/batch framing, reply verification, and HeldRequests queue.
// Created: 2026-12-25
// Architecture: Reuses lightning_contracts::transport directly; replaces reactos_venus_exchange.{hpp,cpp}
// and reactos_venus_exchange_tests.cpp.

use lightning_contracts::transport::{
    Header, CLOSE, GET_CAPS, HEADER_BYTES, MAGIC, MAX_PAYLOAD_BYTES, OPEN, STATUS_SUCCESS,
    STATUS_TIMEOUT, SUBMIT, VERSION, WRITE_SYNC,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExchangeLengths {
    pub storage: usize,
    pub input: usize,
    pub output: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameStatus {
    Valid,
    InvalidRequest,
    InsufficientStorage,
    InvalidReply,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchStatus {
    Valid,
    HeldFailed,
    InvalidReply,
}

pub fn framed(header: &Header) -> bool {
    header.magic == MAGIC
        && header.version == VERSION
        && header.reserved == 0
        && (header.payload_bytes as usize) <= MAX_PAYLOAD_BYTES
}

fn header_plus(payload: usize) -> Option<usize> {
    if payload > MAX_PAYLOAD_BYTES {
        return None;
    }
    HEADER_BYTES.checked_add(payload)
}

pub fn header_to_bytes(header: &Header) -> [u8; HEADER_BYTES] {
    // SAFETY: Header is #[repr(C)] with size == HEADER_BYTES (64) and no padding.
    const _: () = assert!(std::mem::size_of::<Header>() == HEADER_BYTES);
    unsafe { std::mem::transmute_copy(header) }
}

pub fn header_from_bytes(bytes: &[u8]) -> Option<Header> {
    let slice: [u8; HEADER_BYTES] = bytes.get(..HEADER_BYTES)?.try_into().ok()?;
    // SAFETY: Header is plain old data with exact size HEADER_BYTES.
    Some(unsafe { std::mem::transmute(slice) })
}

pub fn exchange_lengths(request: &Header, output_capacity: usize) -> Option<ExchangeLengths> {
    if !framed(request) {
        return None;
    }
    let input = header_plus(request.payload_bytes as usize)?;
    let output = header_plus(output_capacity)?;
    Some(ExchangeLengths {
        storage: input.max(output),
        input,
        output,
    })
}

pub fn snapshot_exchange(
    request: &Header,
    payload: Option<&[u8]>,
    output_capacity: usize,
    storage: &mut [u8],
) -> Result<ExchangeLengths, FrameStatus> {
    let lengths = exchange_lengths(request, output_capacity).ok_or(FrameStatus::InvalidRequest)?;
    let payload_len = request.payload_bytes as usize;
    if payload_len != 0 {
        let p = payload.ok_or(FrameStatus::InvalidRequest)?;
        if p.len() < payload_len {
            return Err(FrameStatus::InvalidRequest);
        }
    }
    if storage.len() < lengths.storage {
        return Err(FrameStatus::InsufficientStorage);
    }
    storage[..lengths.storage].fill(0);
    storage[..HEADER_BYTES].copy_from_slice(&header_to_bytes(request));
    if payload_len != 0 {
        if let Some(p) = payload {
            storage[HEADER_BYTES..HEADER_BYTES + payload_len].copy_from_slice(&p[..payload_len]);
        }
    }
    Ok(lengths)
}

pub fn copy_exchange_reply(
    request: &Header,
    packet: &[u8],
    output: &mut [u8],
) -> Result<Header, FrameStatus> {
    if !framed(request) || packet.len() < HEADER_BYTES || output.len() > MAX_PAYLOAD_BYTES {
        return Err(FrameStatus::InvalidReply);
    }
    let candidate = header_from_bytes(packet).ok_or(FrameStatus::InvalidReply)?;
    let payload_len = candidate.payload_bytes as usize;
    let expected = header_plus(payload_len).ok_or(FrameStatus::InvalidReply)?;
    if !framed(&candidate)
        || candidate.operation != request.operation
        || candidate.status < STATUS_SUCCESS
        || candidate.status > STATUS_TIMEOUT
        || (candidate.status != STATUS_SUCCESS && payload_len != 0)
        || payload_len > output.len()
        || packet.len() != expected
    {
        return Err(FrameStatus::InvalidReply);
    }
    if request.operation == OPEN {
        if request.context != 0 || (candidate.status == STATUS_SUCCESS && candidate.context == 0) {
            return Err(FrameStatus::InvalidReply);
        }
    } else if candidate.context != request.context {
        return Err(FrameStatus::InvalidReply);
    }
    if payload_len != 0 {
        output[..payload_len].copy_from_slice(&packet[HEADER_BYTES..HEADER_BYTES + payload_len]);
    }
    Ok(candidate)
}

pub fn deferrable(request: &Header, output_capacity: usize) -> bool {
    framed(request)
        && output_capacity == 0
        && ((request.operation == SUBMIT && request.offset != 0) || request.operation == WRITE_SYNC)
}

pub fn batch_trigger(request: &Header, output_capacity: usize) -> bool {
    framed(request)
        && output_capacity == 0
        && request.operation != OPEN
        && request.operation != CLOSE
        && request.operation != GET_CAPS
}

pub fn held_reply(request: &Header) -> Header {
    let mut reply = *request;
    reply.value = 0;
    reply.status = STATUS_SUCCESS;
    reply.payload_bytes = 0;
    reply
}

pub struct HeldRequests<const PACKETS: usize, const STORAGE: usize> {
    bytes: [u8; STORAGE],
    headers: [Header; PACKETS],
    count: usize,
    size: usize,
}

impl<const PACKETS: usize, const STORAGE: usize> Default for HeldRequests<PACKETS, STORAGE> {
    fn default() -> Self {
        Self {
            bytes: [0u8; STORAGE],
            headers: [Header::default(); PACKETS],
            count: 0,
            size: 0,
        }
    }
}

impl<const PACKETS: usize, const STORAGE: usize> HeldRequests<PACKETS, STORAGE> {
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.size]
    }

    pub fn headers(&self) -> &[Header] {
        &self.headers[..self.count]
    }

    pub fn clear(&mut self) {
        self.count = 0;
        self.size = 0;
    }

    pub fn hold(&mut self, request: &Header, payload: Option<&[u8]>) -> bool {
        if self.count == PACKETS || !deferrable(request, 0) {
            return false;
        }
        let Some(lengths) = exchange_lengths(request, 0) else {
            return false;
        };
        if lengths.input > STORAGE - self.size {
            return false;
        }
        let payload_len = request.payload_bytes as usize;
        if payload_len != 0 {
            let Some(p) = payload else {
                return false;
            };
            if p.len() < payload_len {
                return false;
            }
            self.bytes[self.size + HEADER_BYTES..self.size + HEADER_BYTES + payload_len]
                .copy_from_slice(&p[..payload_len]);
        }
        self.bytes[self.size..self.size + HEADER_BYTES].copy_from_slice(&header_to_bytes(request));
        self.headers[self.count] = *request;
        self.count += 1;
        self.size += lengths.input;
        true
    }
}

pub fn snapshot_batch(
    held: &[u8],
    held_count: usize,
    trigger: Option<(&Header, Option<&[u8]>)>,
    storage: &mut [u8],
) -> Result<ExchangeLengths, FrameStatus> {
    let count = held_count + usize::from(trigger.is_some());
    let max_packet = HEADER_BYTES + MAX_PAYLOAD_BYTES;
    if count == 0 || held.len() < held_count * HEADER_BYTES || held.len() > max_packet {
        return Err(FrameStatus::InvalidRequest);
    }
    let last_input = if let Some((trig, payload)) = trigger {
        if !batch_trigger(trig, 0) {
            return Err(FrameStatus::InvalidRequest);
        }
        let last = exchange_lengths(trig, 0).ok_or(FrameStatus::InvalidRequest)?;
        let plen = trig.payload_bytes as usize;
        if plen != 0 && payload.is_none_or(|p| p.len() < plen) {
            return Err(FrameStatus::InvalidRequest);
        }
        if last.input > max_packet - held.len() {
            return Err(FrameStatus::InvalidRequest);
        }
        last.input
    } else {
        0
    };
    let lengths = ExchangeLengths {
        input: held.len() + last_input,
        output: count * HEADER_BYTES,
        storage: (held.len() + last_input).max(count * HEADER_BYTES),
    };
    if storage.len() < lengths.storage {
        return Err(FrameStatus::InsufficientStorage);
    }
    storage[..lengths.storage].fill(0);
    if !held.is_empty() {
        storage[..held.len()].copy_from_slice(held);
    }
    if let Some((trig, payload)) = trigger {
        let base = held.len();
        storage[base..base + HEADER_BYTES].copy_from_slice(&header_to_bytes(trig));
        let plen = trig.payload_bytes as usize;
        if plen != 0 {
            if let Some(p) = payload {
                storage[base + HEADER_BYTES..base + HEADER_BYTES + plen].copy_from_slice(&p[..plen]);
            }
        }
    }
    Ok(lengths)
}

pub fn copy_batch_reply(
    held: &[Header],
    trigger: Option<&Header>,
    replies: &[u8],
    output: &mut [u8],
) -> Result<Option<Header>, BatchStatus> {
    let count = held.len() + usize::from(trigger.is_some());
    if count == 0 || (replies.len() % HEADER_BYTES) != 0 || replies.len() > count * HEADER_BYTES {
        return Err(BatchStatus::InvalidReply);
    }
    for (idx, req) in held.iter().enumerate() {
        let end = (idx + 1) * HEADER_BYTES;
        if end > replies.len() {
            return Err(BatchStatus::HeldFailed);
        }
        let reply = copy_exchange_reply(req, &replies[idx * HEADER_BYTES..end], &mut [])
            .map_err(|_| BatchStatus::InvalidReply)?;
        if reply.status != STATUS_SUCCESS {
            return Err(BatchStatus::HeldFailed);
        }
    }
    let Some(trig) = trigger else {
        return Ok(None);
    };
    if replies.len() != count * HEADER_BYTES {
        return Err(BatchStatus::InvalidReply);
    }
    let trig_reply = copy_exchange_reply(trig, &replies[held.len() * HEADER_BYTES..], output)
        .map_err(|_| BatchStatus::InvalidReply)?;
    Ok(Some(trig_reply))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lightning_contracts::transport::STATUS_DEVICE_LOST;

    #[test]
    fn exchange_snapshot_reply_and_batch_validation() {
        let mut req = Header::request(SUBMIT, 42);
        req.offset = 1;
        req.payload_bytes = 4;
        let payload = [1u8, 2, 3, 4];
        let mut storage = [0xAAu8; 256];
        let lens = snapshot_exchange(&req, Some(&payload), 8, &mut storage).unwrap();
        assert_eq!(lens.input, HEADER_BYTES + 4);
        assert_eq!(lens.output, HEADER_BYTES + 8);
        assert_eq!(&storage[HEADER_BYTES..HEADER_BYTES + 4], &payload);

        // Valid reply roundtrip
        let mut rep = req;
        rep.status = STATUS_SUCCESS;
        rep.payload_bytes = 2;
        let mut packet = Vec::from(header_to_bytes(&rep));
        packet.extend_from_slice(&[0xDE, 0xAD]);
        let mut out = [0u8; 8];
        let parsed = copy_exchange_reply(&req, &packet, &mut out).unwrap();
        assert_eq!(parsed.status, STATUS_SUCCESS);
        assert_eq!(&out[..2], &[0xDE, 0xAD]);

        // Mismatched context rejected
        rep.context = 99;
        let bad_pkt = header_to_bytes(&rep);
        assert_eq!(
            copy_exchange_reply(&req, &bad_pkt, &mut out),
            Err(FrameStatus::InvalidReply)
        );

        // HeldRequests batching + failure detection
        let mut held = HeldRequests::<3, 512>::default();
        assert!(held.hold(&req, Some(&payload)));
        assert_eq!(held.count(), 1);
        let trig = Header::request(WRITE_SYNC, 42);
        let mut batch_buf = [0u8; 512];
        let blens = snapshot_batch(held.bytes(), held.count(), Some((&trig, None)), &mut batch_buf).unwrap();
        assert_eq!(blens.output, 2 * HEADER_BYTES);

        let mut replies = Vec::new();
        replies.extend_from_slice(&header_to_bytes(&held_reply(&req)));
        replies.extend_from_slice(&header_to_bytes(&held_reply(&trig)));
        let got = copy_batch_reply(held.headers(), Some(&trig), &replies, &mut []).unwrap();
        assert_eq!(got.unwrap().operation, WRITE_SYNC);

        // Failed held item returns HeldFailed
        let mut failed_held = held_reply(&req);
        failed_held.status = STATUS_DEVICE_LOST;
        let mut bad_replies = Vec::new();
        bad_replies.extend_from_slice(&header_to_bytes(&failed_held));
        bad_replies.extend_from_slice(&header_to_bytes(&held_reply(&trig)));
        assert_eq!(
            copy_batch_reply(held.headers(), Some(&trig), &bad_replies, &mut []),
            Err(BatchStatus::HeldFailed)
        );
    }
}
