//! Module: lightning.display.tests
//! Purpose: Comprehensive pure-Rust verification suite for all display, cursor, receipt,
//!          GTK damage, GDI protocol/damage/controller/runtime, and GL boundary contracts.
//! Created: 2026-12-25

use crate::cadence::{DEFAULT_PERIOD_NS, MAXIMUM_CLOCK_NS, advance_deadline, refresh_period};
use crate::cursor_policy::{
    CursorFormat, CursorLayout, OverlayInput, exact_shape, overlay_placement, straight_channel,
    viewport_axis,
};
use crate::gdi_controller::{GdiGpuOps, LightningGdiController};
use crate::gdi_damage::{DamageRegion, PUBLICATION_SLOTS, PublicationHistory, batch_covers};
use crate::gdi_protocol::{
    CanvasState, Command, FillBatch, GdiStatus, LeasePhase, Mode, StripeCursor, TransferLease,
    coloroncolor_clip_mapping, decode_command, metadata_size, normalize_pattern_origin,
    packed_transfer_size, raster_clip_mapping, raster_source_view, rop3_uses_destination,
    rop3_uses_pattern, rop3_uses_source, surface_selectors, validate_clip_batch, validate_command,
    validate_external_image, validate_gradient_inputs, validate_raster_inputs,
    validate_rop3_inputs,
};
use crate::gdi_runtime::{GdiPublicationOps, GdiRuntime};
use crate::gtk_damage::LightningGtkDamage;
use crate::present::{
    LightningCursorHost, cursor_exact_slice, decode_cursor_position,
    lightning_cursor_canvas_point, lightning_cursor_host_copy, lightning_cursor_host_fault,
    lightning_cursor_host_set_faults, lightning_cursor_rgba, lightning_cursor_scaled_shape,
    lightning_cursor_viewport, lightning_display_host_complete, lightning_display_host_copy,
    lightning_display_host_diagnostics, lightning_display_host_free, lightning_display_host_new,
    lightning_display_host_submit, lightning_display_host_view, lightning_display_host_write,
};
use crate::receipts::LightningPresentationReceipts;
use crate::types::*;
use core::ffi::{c_char, c_void};

fn put_u32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn put_u64(buf: &mut [u8], off: usize, val: u64) {
    buf[off..off + 8].copy_from_slice(&val.to_le_bytes());
}

fn put_rect(buf: &mut [u8], off: usize, r: LightningDisplayRect) {
    put_u32(buf, off, r.x);
    put_u32(buf, off + 4, r.y);
    put_u32(buf, off + 8, r.width);
    put_u32(buf, off + 12, r.height);
}

fn encode_command(cmd: &Command) -> Vec<u8> {
    let h = &cmd.header;
    let total = metadata_size(h.opcode, h.clip_count).unwrap() as usize;
    let mut out = vec![0u8; total];
    put_u32(&mut out, 0, h.magic);
    put_u32(&mut out, 4, h.version);
    put_u32(&mut out, 8, h.opcode);
    put_u32(&mut out, 12, h.flags);
    put_u32(&mut out, 16, h.mode_generation);
    put_u32(&mut out, 20, h.epoch);
    put_u32(&mut out, 24, h.sequence);
    put_u32(&mut out, 28, h.reference);
    put_rect(&mut out, 32, h.destination);
    put_u32(&mut out, 48, h.source_x);
    put_u32(&mut out, 52, h.source_y);
    put_u32(&mut out, 56, h.color);
    put_u32(&mut out, 60, h.constant_alpha);
    put_u32(&mut out, 64, h.clip_count);
    put_u32(&mut out, 68, h.pixel_bytes);
    put_rect(&mut out, 72, h.batch);
    put_u32(&mut out, 88, total as u32);
    put_u32(&mut out, 92, h.surfaces);

    if h.opcode == LIGHTNING_GDI_RASTER {
        let r = &cmd.raster;
        let words: [u32; 36] = [
            r.size,
            r.version,
            r.source_kind,
            r.pattern_kind,
            r.source_rect.x,
            r.source_rect.y,
            r.source_rect.width,
            r.source_rect.height,
            r.source_offset,
            r.source_bytes,
            r.source_stride,
            r.mask_kind,
            r.mask_space,
            r.mask_offset,
            r.mask_bytes,
            r.mask_stride,
            r.mask_width,
            r.mask_height,
            r.pattern_width,
            r.pattern_height,
            r.pattern_origin_x as u32,
            r.pattern_origin_y as u32,
            r.pattern_offset,
            r.pattern_bytes,
            r.pattern_stride,
            r.solid_color,
            r.foreground_rop,
            r.background_rop,
            r.stretch_mode,
            r.raster_flags,
            r.color_key,
            r.constant_alpha,
            r.original_destination.x as u32,
            r.original_destination.y as u32,
            r.original_destination.width,
            r.original_destination.height,
        ];
        for (i, w) in words.into_iter().enumerate() {
            put_u32(&mut out, LIGHTNING_GDI_COMMAND_BYTES + i * 4, w);
        }
    } else if h.opcode == LIGHTNING_GDI_GRADIENT {
        let g = &cmd.gradient;
        put_u32(&mut out, 96, g.size);
        put_u32(&mut out, 100, g.version);
        put_u32(&mut out, 104, g.mode);
        put_u32(&mut out, 108, g.reserved);
        for (i, v) in g.vertices.iter().enumerate() {
            let base = 112 + i * 16;
            put_u32(&mut out, base, v.x as u32);
            put_u32(&mut out, base + 4, v.y as u32);
            put_u32(&mut out, base + 8, v.red_green);
            put_u32(&mut out, base + 12, v.blue);
        }
        put_u32(&mut out, 160, g.origin_x as u32);
        put_u32(&mut out, 164, g.origin_y as u32);
        put_u32(&mut out, 168, g.extents.x as u32);
        put_u32(&mut out, 172, g.extents.y as u32);
        put_u32(&mut out, 176, g.extents.width);
        put_u32(&mut out, 180, g.extents.height);
    } else if h.opcode == LIGHTNING_GDI_EXTERNAL_IMAGE {
        let e = &cmd.external;
        put_u32(&mut out, 96, e.size);
        put_u32(&mut out, 100, e.version);
        put_u64(&mut out, 104, e.context);
        put_u64(&mut out, 112, e.resource);
        put_u64(&mut out, 120, e.lease);
        put_u32(&mut out, 128, e.width);
        put_u32(&mut out, 132, e.height);
        put_u32(&mut out, 136, e.stride);
        put_u32(&mut out, 140, e.offset);
    }

    let clip_off = total - h.clip_count as usize * LIGHTNING_GDI_CLIP_BYTES;
    for i in 0..h.clip_count as usize {
        put_rect(&mut out, clip_off + i * LIGHTNING_GDI_CLIP_BYTES, cmd.clips[i]);
    }
    out
}

fn make_header(opcode: u32, mode: Mode, seq: u32) -> LightningGdiCommand {
    LightningGdiCommand {
        magic: LIGHTNING_GDI_MAGIC,
        version: LIGHTNING_GDI_VERSION,
        opcode,
        mode_generation: mode.generation,
        epoch: mode.epoch,
        sequence: seq,
        metadata_bytes: metadata_size(opcode, 0).unwrap(),
        ..LightningGdiCommand::default()
    }
}

// ── 1. Cadence tests ────────────────────────────────────────────────────────

#[test]
fn cadence_refresh_and_deadline_bounds() {
    assert_eq!(refresh_period(0), DEFAULT_PERIOD_NS);
    assert_eq!(refresh_period(999), DEFAULT_PERIOD_NS);
    assert_eq!(refresh_period(360_001), DEFAULT_PERIOD_NS);
    assert_eq!(refresh_period(60_000), 16_666_667);
    assert_eq!(refresh_period(120_000), 8_333_334);
    assert_eq!(refresh_period(1_000), 1_000_000_000);

    let p = refresh_period(60_000);
    assert_eq!(advance_deadline(1_000, 1_000, p), 1_000 + p as u64);
    assert_eq!(advance_deadline(1_000, 500, p), 1_000 + p as u64);
    assert_eq!(
        advance_deadline(1_000, 1_000 + 3 * p as u64 + 5, p),
        1_000 + 4 * p as u64
    );
    assert_eq!(advance_deadline(0, u64::MAX, p), MAXIMUM_CLOCK_NS);
    assert_eq!(advance_deadline(100, 100, 0), 100 + DEFAULT_PERIOD_NS as u64);
}

// ── 2. CPU display host & cursor policy/host tests ──────────────────────────

#[test]
fn display_host_full_damage_aliasing_and_epochs() {
    let host = lightning_display_host_new();
    assert!(!host.is_null());
    let (w, h) = (16u32, 8u32);
    let stride = w * 4;
    let mut source = vec![0x22u8; (stride * h) as usize];
    let mut target = vec![0u8; (stride * h) as usize];

    unsafe {
        // Bad command rejected
        assert_eq!(
            lightning_display_host_submit(
                host,
                99,
                w,
                h,
                stride,
                0,
                source.as_ptr(),
                source.len(),
                core::ptr::null(),
                0,
                1000
            ),
            LIGHTNING_DISPLAY_BAD_COMMAND
        );

        // Epoch 1, seq 1 FULL
        assert!(lightning_display_host_write(
            host,
            LIGHTNING_DISPLAY_REG_EPOCH,
            1
        ));
        assert!(lightning_display_host_write(
            host,
            LIGHTNING_DISPLAY_REG_SUBMITTED_SEQ,
            1
        ));
        assert_eq!(
            lightning_display_host_submit(
                host,
                LIGHTNING_DISPLAY_FULL,
                w,
                h,
                stride,
                0,
                source.as_ptr(),
                source.len(),
                core::ptr::null(),
                0,
                1000
            ),
            LIGHTNING_DISPLAY_OK
        );

        let mut view = LightningDisplayView {
            pixels: core::ptr::null(),
            width: 0,
            height: 0,
            damage: LightningDisplayRect::default(),
            blank: false,
        };
        assert!(lightning_display_host_view(host, &mut view));
        assert_eq!(view.width, w);
        assert_eq!(view.height, h);
        assert!(!view.blank);

        // Aliasing copy back into host staging buffer is rejected.
        let mut copied = LightningDisplayRect::default();
        assert!(!lightning_display_host_copy(
            host,
            view.pixels as *mut u8,
            target.len(),
            w,
            h,
            stride as usize,
            false,
            &mut copied
        ));

        // Coalesced partial damage before completion.
        source[0..4].copy_from_slice(&[1, 2, 3, 4]);
        let mut desc = [0u8; LIGHTNING_DISPLAY_RECT_BYTES * 2];
        put_rect(
            &mut desc,
            0,
            LightningDisplayRect {
                x: 0,
                y: 0,
                width: 4,
                height: 2,
            },
        );
        put_rect(
            &mut desc,
            LIGHTNING_DISPLAY_RECT_BYTES,
            LightningDisplayRect {
                x: 8,
                y: 4,
                width: 4,
                height: 2,
            },
        );
        assert!(lightning_display_host_write(
            host,
            LIGHTNING_DISPLAY_REG_RECT_COUNT,
            2
        ));
        assert!(lightning_display_host_write(
            host,
            LIGHTNING_DISPLAY_REG_SUBMITTED_SEQ,
            2
        ));
        assert_eq!(
            lightning_display_host_submit(
                host,
                LIGHTNING_DISPLAY_DAMAGE,
                w,
                h,
                stride,
                0,
                source.as_ptr(),
                source.len(),
                desc.as_ptr(),
                desc.len(),
                2000
            ),
            LIGHTNING_DISPLAY_OK
        );

        assert!(lightning_display_host_copy(
            host,
            target.as_mut_ptr(),
            target.len(),
            w,
            h,
            stride as usize,
            false,
            &mut copied
        ));
        assert_eq!(
            copied,
            LightningDisplayRect {
                x: 0,
                y: 0,
                width: w,
                height: h
            }
        );
        assert_eq!(&target[0..4], &[1, 2, 3, 4]);
        lightning_display_host_complete(host, true, 3000);

        let mut diag = LightningDisplayDiagnostics::default();
        assert!(lightning_display_host_diagnostics(host, &mut diag));
        assert_eq!(diag.accepted_submissions, 2);
        assert_eq!(diag.accepted_partial_submissions, 1);
        assert_eq!(diag.rejected_submissions, 1);
        assert_eq!(diag.published_frames, 1);

        // Next epoch 2 starts at seq 1 FULL.
        assert!(lightning_display_host_write(
            host,
            LIGHTNING_DISPLAY_REG_EPOCH,
            2
        ));
        assert!(lightning_display_host_write(
            host,
            LIGHTNING_DISPLAY_REG_SUBMITTED_SEQ,
            1
        ));
        assert!(lightning_display_host_write(
            host,
            LIGHTNING_DISPLAY_REG_RECT_COUNT,
            0
        ));
        assert_eq!(
            lightning_display_host_submit(
                host,
                LIGHTNING_DISPLAY_FULL,
                w,
                h,
                stride,
                0,
                source.as_ptr(),
                source.len(),
                core::ptr::null(),
                0,
                4000
            ),
            LIGHTNING_DISPLAY_OK
        );
        // Failed publication invalidates baseline.
        lightning_display_host_complete(host, false, 5000);
        assert!(lightning_display_host_write(
            host,
            LIGHTNING_DISPLAY_REG_SUBMITTED_SEQ,
            2
        ));
        assert!(lightning_display_host_write(
            host,
            LIGHTNING_DISPLAY_REG_RECT_COUNT,
            1
        ));
        assert_eq!(
            lightning_display_host_submit(
                host,
                LIGHTNING_DISPLAY_DAMAGE,
                w,
                h,
                stride,
                0,
                source.as_ptr(),
                source.len(),
                desc.as_ptr(),
                desc.len(),
                6000
            ),
            LIGHTNING_DISPLAY_MODE_REQUIRES_FULL
        );
        lightning_display_host_free(host);
    }
}

#[test]
fn cursor_policy_host_and_adapters() {
    assert_eq!(straight_channel(0, 0), 0);
    assert_eq!(straight_channel(128, 255), 128);
    assert_eq!(straight_channel(255, 128), 255);

    // Monochrome XOR pixel rejected.
    let layout = CursorLayout {
        width: 8,
        height: 1,
        pitch: 4,
        hot_x: 0,
        hot_y: 0,
        format: CursorFormat::Monochrome,
    };
    let xor_mono = [0x80u8, 0, 0, 0, 0x80, 0, 0, 0];
    assert!(!exact_shape(layout, 48, &xor_mono));
    let clean_mono = [0x80u8, 0, 0, 0, 0x00, 0, 0, 0];
    assert!(exact_shape(layout, 48, &clean_mono));
    let mut converted = [0u32; 8];
    assert!(cursor_exact_slice(
        LIGHTNING_SCANOUT_CURSOR_MONOCHROME,
        8,
        1,
        4,
        0,
        0,
        &clean_mono,
        &mut converted
    ));

    // Masked color XOR rejected vs transparent ok.
    let mut masked_xor = [0u8; 4];
    masked_xor[3] = 0x80;
    masked_xor[0] = 1;
    assert!(!exact_shape(
        CursorLayout {
            width: 1,
            height: 1,
            pitch: 4,
            hot_x: 0,
            hot_y: 0,
            format: CursorFormat::MaskedColor,
        },
        48,
        &masked_xor
    ));

    // Signed 16-bit packed position.
    let packed = (((-5i16) as u16 as u32) << 16) | ((-3i16) as u16 as u32);
    assert_eq!(decode_cursor_position(packed, 2, 1), Some((-1, -4)));
    assert_eq!(decode_cursor_position(packed, 48, 0), None);

    // Viewport / canvas / overlay placement.
    assert_eq!(viewport_axis(10, 100, 200, 1.0), Some(60));
    let mut wx = 0;
    let mut wy = 0;
    assert!(unsafe { lightning_cursor_viewport(10, 20, 100, 100, 200, 200, 1.0, 1.0, &mut wx, &mut wy) });
    assert_eq!((wx, wy), (60, 70));
    let mut cx = 0;
    let mut cy = 0;
    assert!(unsafe {
        lightning_cursor_canvas_point(60.0, 70.0, 100, 100, 200, 200, 1.0, 1.0, &mut cx, &mut cy)
    });
    assert_eq!((cx, cy), (10, 20));

    let placement = overlay_placement(&OverlayInput {
        hotspot_x: 10,
        hotspot_y: 10,
        shape_width: 16,
        shape_height: 16,
        hot_x: 4,
        hot_y: 4,
        canvas_width: 100,
        canvas_height: 100,
        widget_width: 100,
        widget_height: 100,
        device_scale: 2,
        scale_x: 1.0,
        scale_y: 1.0,
        texture_top_at_v0: true,
    })
    .unwrap();
    assert!(placement.visible);
    assert_eq!(placement.framebuffer_width, 200);
    assert_eq!(placement.x0, 12.0);
    assert_eq!(placement.x1, 44.0);

    // RGBA + scaled shape.
    let argb = [0x8011_2233u32];
    let mut rgba = [0u8; 4];
    assert!(unsafe { lightning_cursor_rgba(argb.as_ptr(), 1, rgba.as_mut_ptr(), 4) });
    assert_eq!(rgba, [0x11, 0x22, 0x33, 0x80]);

    let (mut sw, mut sh, mut shx, mut shy) = (0, 0, 0, 0);
    assert!(unsafe {
        lightning_cursor_scaled_shape(
            16, 16, 4, 8, 2.0, 2.0, 64, 64, &mut sw, &mut sh, &mut shx, &mut shy,
        )
    });
    assert_eq!((sw, sh, shx, shy), (32, 32, 8, 16));

    // Cursor host lifecycle & fault injection.
    let mut host = LightningCursorHost::new();
    let color_px = [0x01u8, 0x02, 0x03, 0xff];
    assert!(host.write(LIGHTNING_SCANOUT_REG_CURSOR_WIDTH, 1, None));
    assert!(host.write(LIGHTNING_SCANOUT_REG_CURSOR_HEIGHT, 1, None));
    assert!(host.write(LIGHTNING_SCANOUT_REG_CURSOR_PITCH, 4, None));
    assert!(host.write(LIGHTNING_SCANOUT_REG_CURSOR_HOT_X, 0, None));
    assert!(host.write(LIGHTNING_SCANOUT_REG_CURSOR_HOT_Y, 0, None));
    assert!(host.write(
        LIGHTNING_SCANOUT_REG_CURSOR_FORMAT,
        LIGHTNING_SCANOUT_CURSOR_COLOR,
        None
    ));
    assert!(host.write(
        LIGHTNING_SCANOUT_REG_CURSOR_COMMAND,
        LIGHTNING_SCANOUT_CURSOR_DEFINE,
        Some(&color_px)
    ));
    let raw: *mut LightningCursorHost = &mut host;
    unsafe {
        assert!(lightning_cursor_host_set_faults(raw, 1));
        assert!(!lightning_cursor_host_set_faults(raw, 3));
    }
    host.write(LIGHTNING_SCANOUT_REG_CURSOR_POSITION, 0x0002_0003, None);
    let view = host.view().unwrap();
    assert!(!view.visible); // canvas not enabled yet
    assert!(host.complete(view.serial));

    unsafe { crate::present::lightning_cursor_host_canvas(raw, true) };
    host.write(LIGHTNING_SCANOUT_REG_CURSOR_POSITION, 0x0004_0005, None);
    let view = host.view().unwrap();
    assert!(view.visible);
    let mut out_px = [0u32; 1];
    assert!(unsafe { lightning_cursor_host_copy(raw, view.serial, out_px.as_mut_ptr(), 1) });
    assert_eq!(out_px[0], 0xff03_0201);
    assert!(unsafe { lightning_cursor_host_fault(raw, view.serial) });
    assert_eq!(
        host.read(LIGHTNING_SCANOUT_REG_CURSOR_STATUS),
        Some(LIGHTNING_SCANOUT_INVALID)
    );
}

// ── 3. Presentation receipts tests ──────────────────────────────────────────

#[test]
fn presentation_receipts_lifecycle_and_wrap() {
    let mut r = LightningPresentationReceipts::new();
    let c1 = r.join();
    let c2 = r.join();
    assert_eq!((c1, c2), (1, 2));

    assert!(r.begin(1, &[c1, c2]));
    assert!(!r.begin(1, &[c1])); // duplicate serial
    assert!(r.consumed(1, c1, true));
    assert_eq!(r.status().consumed_serial, 0); // not committed yet
    assert!(r.commit(1, true));
    assert_eq!(r.status().accepted_serial, 1);
    assert!(r.consumed(1, c2, true));
    assert_eq!(r.status().consumed_serial, 1);
    assert_eq!(r.status().pending_frames, 0);

    // Replay current accepted frame for new listener.
    let c3 = r.join();
    assert!(r.replay(1, &[c3]));
    assert!(r.consumed(1, c3, false));
    assert_eq!(r.status().rejected_serial, 1);

    // Leaving consumer cancels pending frame.
    assert!(r.begin(2, &[c1]));
    r.leave(c1);
    assert_eq!(r.status().cancelled_serial, 2);
    assert!(r.commit(2, true));
    assert_eq!(r.status().pending_frames, 0);

    // Overflow history supersedes oldest.
    for s in 3..(3 + LIGHTNING_PRESENTATION_HISTORY as u64 + 2) {
        assert!(r.begin(s, &[c2]));
    }
    assert_eq!(r.status().superseded_frames, 2);
    r.cancel();
    assert_eq!(r.status().pending_frames, 0);
}

// ── 4. GTK damage planner tests ─────────────────────────────────────────────

#[test]
fn gtk_damage_coalescing_buffer_age_and_recovery() {
    let mut dmg = LightningGtkDamage::new();
    let layout = LightningGtkDamageLayout {
        source_width: 1000,
        source_height: 800,
        widget_width: 1000,
        widget_height: 800,
        device_scale: 1,
        dest_x: 0,
        dest_y: 0,
        dest_width: 1000,
        dest_height: 800,
        source_y_0_top: true,
    };
    let mut queue = LightningGtkDamageRegion::default();
    let mut plan = LightningGtkDamagePlan::default();

    // First frame must be full.
    assert!(dmg.add_source(&layout, 10, 10, 20, 20, &mut queue));
    assert!(queue.full);
    assert!(dmg.plan(&layout, LIGHTNING_GTK_DAMAGE_RETAINED_BUFFER_AGE, &[], &mut plan));
    assert!(plan.draw && plan.repaint.full && plan.swap.full);
    dmg.commit(true);

    // Nothing pending -> no draw.
    assert!(dmg.plan(&layout, LIGHTNING_GTK_DAMAGE_RETAINED_BUFFER_AGE, &[], &mut plan));
    assert!(!plan.draw);

    // Bounded partial source damage.
    assert!(dmg.add_source(&layout, 100, 100, 20, 20, &mut queue));
    assert!(!queue.full && queue.count == 1);
    assert!(dmg.plan(&layout, LIGHTNING_GTK_DAMAGE_RETAINED_BUFFER_AGE, &[], &mut plan));
    assert!(plan.draw && !plan.repaint.full && !plan.swap.full);
    assert!(plan.swap_pixels < plan.framebuffer_pixels / 100);
    dmg.commit(true);

    // Second partial damage with buffer_age=2 repaints union of both frames.
    assert!(dmg.add_source(&layout, 500, 500, 20, 20, &mut queue));
    assert!(dmg.plan(&layout, 2, &[], &mut plan));
    assert!(!plan.repaint.full && plan.repaint.count == 2);
    assert!(!plan.swap.full && plan.swap.count == 1);
    dmg.commit(true);

    // Unknown buffer age forces full repaint but preserves partial swap.
    assert!(dmg.add_source(&layout, 200, 200, 10, 10, &mut queue));
    assert!(dmg.plan(&layout, LIGHTNING_GTK_DAMAGE_UNKNOWN_BUFFER_AGE, &[], &mut plan));
    assert!(plan.repaint.full && !plan.swap.full);
    // Failed commit invalidates retained history.
    dmg.commit(false);
    assert!(dmg.plan(&layout, LIGHTNING_GTK_DAMAGE_RETAINED_BUFFER_AGE, &[], &mut plan));
    assert!(plan.draw && plan.repaint.full && plan.swap.full);
    dmg.commit(true);

    // >75% coverage upgrades to full widget.
    assert!(dmg.add_source(&layout, 0, 0, 900, 700, &mut queue));
    assert!(queue.full);
}

// ── 5. GDI protocol tests ───────────────────────────────────────────────────

#[test]
fn gdi_protocol_wire_rop3_raster_gradient_and_state() {
    let mode = Mode {
        generation: 1,
        epoch: 1,
        width: 128,
        height: 128,
    };

    // Wire round-trip.
    let mut cmd = Command {
        header: make_header(LIGHTNING_GDI_FILL, mode, 1),
        ..Command::default()
    };
    cmd.header.destination = LightningDisplayRect {
        x: 4,
        y: 8,
        width: 16,
        height: 12,
    };
    cmd.header.color = 0xff11_2233;
    let bytes = encode_command(&cmd);
    let decoded = decode_command(&bytes).unwrap();
    assert_eq!(decoded.header, cmd.header);
    assert_eq!(validate_command(&decoded, mode, None), GdiStatus::Validated);

    // ROP3 dependency queries.
    assert!(rop3_uses_source(0xcc));
    assert!(!rop3_uses_pattern(0xcc));
    assert!(!rop3_uses_destination(0xcc));
    assert!(rop3_uses_pattern(0xf0));
    assert!(rop3_uses_destination(0x55));
    assert!(validate_rop3_inputs(
        128,
        128,
        LightningDisplayRect {
            x: 0,
            y: 0,
            width: 8,
            height: 8
        },
        0,
        0,
        LIGHTNING_GDI_ROP_SOURCE_NONE,
        0xff00ff00,
        0xf0,
        0,
        128,
        128
    ));

    // Guarded mirrored raster + stretch mapping + pattern origin normalization.
    assert_eq!(normalize_pattern_origin(-1, 8), Some(7));
    assert_eq!(normalize_pattern_origin(i32::MIN, 8), Some(0));
    let mut raster = LightningGdiRasterOperands {
        size: LIGHTNING_GDI_RASTER_BYTES as u32,
        version: LIGHTNING_GDI_RASTER_VERSION,
        source_kind: LIGHTNING_GDI_ROP_SOURCE_SCREEN,
        pattern_kind: LIGHTNING_GDI_PATTERN_NONE,
        source_rect: LightningDisplayRect {
            x: 1,
            y: 1,
            width: 10,
            height: 10,
        },
        foreground_rop: 0xcc,
        background_rop: 0xcc,
        stretch_mode: LIGHTNING_GDI_STRETCH_COLORONCOLOR,
        raster_flags: LIGHTNING_GDI_RASTER_MIRROR_X | LIGHTNING_GDI_RASTER_GUARDED_SOURCE,
        original_destination: LightningGdiSignedRect {
            x: 0,
            y: 0,
            width: 20,
            height: 20,
        },
        ..LightningGdiRasterOperands::default()
    };
    let view = raster_source_view(&raster, 128, 128).unwrap();
    assert_eq!(view.physical_width, 11);
    assert_eq!(view.screen_rect.x, 0);
    assert!(validate_raster_inputs(
        128,
        128,
        LightningDisplayRect {
            x: 0,
            y: 0,
            width: 20,
            height: 20
        },
        &raster,
        0,
        128,
        128
    ));
    let mapped = raster_clip_mapping(
        &raster,
        LightningDisplayRect {
            x: 2,
            y: 2,
            width: 10,
            height: 10,
        },
    )
    .unwrap();
    assert_eq!(mapped.source.x, 2);
    assert!(
        coloroncolor_clip_mapping(
            raster.original_destination,
            LightningDisplayRect {
                x: 0,
                y: 0,
                width: 10,
                height: 10
            },
            LightningDisplayRect {
                x: 0,
                y: 0,
                width: 10,
                height: 10
            }
        )
        .is_some()
    );
    raster.version = LIGHTNING_GDI_RASTER_LEGACY_VERSION;
    assert!(!validate_raster_inputs(
        128,
        128,
        LightningDisplayRect {
            x: 0,
            y: 0,
            width: 20,
            height: 20
        },
        &raster,
        0,
        128,
        128
    ));

    // Gradient validation.
    let grad = LightningGdiGradientOperands {
        size: LIGHTNING_GDI_GRADIENT_BYTES as u32,
        version: LIGHTNING_GDI_GRADIENT_VERSION,
        mode: LIGHTNING_GDI_GRADIENT_RECT_H,
        reserved: 0,
        vertices: [
            LightningGdiGradientVertex {
                x: 0,
                y: 0,
                red_green: 0,
                blue: 0,
            },
            LightningGdiGradientVertex {
                x: 32,
                y: 32,
                red_green: 0xffff_ffff,
                blue: 0xffff,
            },
            LightningGdiGradientVertex::default(),
        ],
        origin_x: 0,
        origin_y: 0,
        extents: LightningGdiSignedRect {
            x: 0,
            y: 0,
            width: 32,
            height: 32,
        },
    };
    assert!(validate_gradient_inputs(
        128,
        128,
        LightningDisplayRect {
            x: 0,
            y: 0,
            width: 32,
            height: 32
        },
        &grad
    ));

    // External image validation.
    let ext = LightningGdiExternalImage {
        size: LIGHTNING_GDI_EXTERNAL_IMAGE_BYTES as u32,
        version: LIGHTNING_GDI_EXTERNAL_IMAGE_VERSION,
        context: 1,
        resource: 2,
        lease: 3,
        width: 64,
        height: 64,
        stride: 256,
        offset: 0,
    };
    assert!(validate_external_image(
        128,
        128,
        LightningDisplayRect {
            x: 0,
            y: 0,
            width: 64,
            height: 64
        },
        0,
        0,
        &ext
    ));

    // CanvasState + FillBatch + TransferLease + StripeCursor + Surfaces.
    let mut state = CanvasState::default();
    assert_eq!(state.configure(mode), GdiStatus::Validated);
    let mut bind = Command {
        header: make_header(LIGHTNING_GDI_BIND, mode, 1),
        ..Command::default()
    };
    bind.header.destination = LightningDisplayRect {
        x: 0,
        y: 0,
        width: 128,
        height: 128,
    };
    assert_eq!(state.accepted(&bind, 1), GdiStatus::Validated);

    let mut upload = Command {
        header: make_header(LIGHTNING_GDI_UPLOAD, mode, 2),
        ..Command::default()
    };
    upload.header.flags = LIGHTNING_GDI_UPLOAD_BEGIN | LIGHTNING_GDI_UPLOAD_END;
    upload.header.reference = 2;
    upload.header.destination = bind.header.destination;
    upload.header.batch = bind.header.destination;
    upload.header.pixel_bytes = packed_transfer_size(128, 128).unwrap().1;
    assert_eq!(state.accepted(&upload, 2), GdiStatus::Validated);
    assert_eq!(state.completed(1, 1), GdiStatus::Validated);
    assert_eq!(state.completed(2, 2), GdiStatus::Validated);
    assert!(state.publication_ready());

    // Create & destroy surface 1.
    let mut create = Command {
        header: make_header(LIGHTNING_GDI_SURFACE_CREATE, mode, 3),
        ..Command::default()
    };
    create.header.surfaces = surface_selectors(1, 0);
    create.header.destination = LightningDisplayRect {
        x: 0,
        y: 0,
        width: 32,
        height: 32,
    };
    assert_eq!(state.accepted(&create, 3), GdiStatus::Validated);
    assert!(state.surface_live(1));
    assert_eq!(state.surface_count(), 1);
    assert_eq!(state.surface_bytes(), 32 * 32 * 4);

    let mut batch = FillBatch::default();
    assert!(batch.configure(mode));
    let mut f1 = Command {
        header: make_header(LIGHTNING_GDI_FILL, mode, 4),
        ..Command::default()
    };
    f1.header.destination = LightningDisplayRect {
        x: 0,
        y: 0,
        width: 10,
        height: 10,
    };
    f1.header.color = 0x1234;
    let mut f2 = f1;
    f2.header.sequence = 5;
    f2.header.destination.x = 20;
    assert!(batch.append(&f1));
    assert!(batch.append(&f2));
    assert_eq!(batch.command_count(), 2);
    assert_eq!(batch.clips().len(), 2);

    let mut lease = TransferLease::default();
    assert!(lease.reserve(mode, 1, true));
    assert!(lease.accepted(mode, 1));
    assert_eq!(lease.phase(), LeasePhase::AwaitingCompletion);
    assert!(lease.completed(mode, 1));
    assert!(lease.copied(mode, 1));
    assert_eq!(lease.phase(), LeasePhase::Free);

    let mut cursor = StripeCursor::default();
    assert!(cursor.begin(
        LightningDisplayRect {
            x: 0,
            y: 0,
            width: 128,
            height: 64
        },
        128,
        128
    ));
    let first = cursor.current().unwrap();
    assert!(cursor.advance(first));
    assert!(cursor.done());
    assert!(validate_clip_batch(
        128,
        128,
        LightningDisplayRect {
            x: 0,
            y: 0,
            width: 64,
            height: 64
        },
        &[
            LightningDisplayRect {
                x: 0,
                y: 0,
                width: 10,
                height: 10
            },
            LightningDisplayRect {
                x: 10,
                y: 0,
                width: 10,
                height: 10
            }
        ]
    ));
}

// ── 6. GDI damage & 3-slot publication history tests ────────────────────────

#[test]
fn gdi_damage_exact_union_chooser_and_batch_covers() {
    let mut region = DamageRegion::default();
    assert!(region.configure(200, 200));
    assert!(region.add(LightningDisplayRect {
        x: 0,
        y: 0,
        width: 50,
        height: 50
    }));
    assert!(region.add(LightningDisplayRect {
        x: 50,
        y: 0,
        width: 50,
        height: 50
    }));
    // Whole-edge merge into one 100x50 rect.
    assert_eq!(region.slices().len(), 1);
    assert_eq!(region.pixels(), 5000);

    // Overlapping rect subtracted cleanly -> exact union area.
    assert!(region.add(LightningDisplayRect {
        x: 25,
        y: 25,
        width: 50,
        height: 50
    }));
    assert_eq!(region.pixels(), 5000 + 50 * 25);

    // Cheapest-free-slot chooser picks slot with smallest deficit.
    let mut history = PublicationHistory::new();
    let frame1 = LightningGdiFrame {
        mode_generation: 1,
        epoch: 1,
        revision: 1,
        width: 200,
        height: 200,
        damage: LightningDisplayRect {
            x: 0,
            y: 0,
            width: 200,
            height: 200,
        },
        damage_count: 1,
        damage_rects: {
            let mut a = [LightningDisplayRect::default(); LIGHTNING_GDI_MAX_RECTS];
            a[0] = LightningDisplayRect {
                x: 0,
                y: 0,
                width: 200,
                height: 200,
            };
            a
        },
    };
    let (p0, s0) = history.choose([true; PUBLICATION_SLOTS], 0, &frame1).unwrap();
    assert_eq!(s0, 0);
    assert!(p0.full);
    assert!(history.accepted(&p0));
    assert!(history.complete(0));

    let mut frame2 = frame1;
    frame2.revision = 2;
    frame2.damage = LightningDisplayRect {
        x: 0,
        y: 0,
        width: 10,
        height: 10,
    };
    frame2.damage_rects[0] = frame2.damage;
    // Slot 0 has valid baseline with 0 deficit, slots 1 & 2 have no baseline (full 40000 px).
    let (p2, s2) = history.choose([true; PUBLICATION_SLOTS], 1, &frame2).unwrap();
    assert_eq!(s2, 0);
    assert!(!p2.full);
    assert_eq!(p2.damage.pixels(), 100);

    // batch_covers
    assert!(batch_covers(
        100,
        100,
        LightningDisplayRect {
            x: 0,
            y: 0,
            width: 20,
            height: 20
        },
        &[],
        LightningDisplayRect {
            x: 5,
            y: 5,
            width: 10,
            height: 10
        },
        &[]
    ));
    assert!(!batch_covers(
        100,
        100,
        LightningDisplayRect {
            x: 0,
            y: 0,
            width: 10,
            height: 10
        },
        &[],
        LightningDisplayRect {
            x: 5,
            y: 5,
            width: 10,
            height: 10
        },
        &[]
    ));
}

// ── 7 & 8. Mock GPU + Publication for controller & runtime tests ────────────

struct MockGpu {
    next_ticket: u64,
    completed_ticket: u64,
    auto_complete: bool,
    busy_next: bool,
    source_gone_next: bool,
    reset_busy: bool,
    fill_calls: u32,
    external_calls: u32,
    readback_pattern: u8,
    diag: LightningGdiGpuDiagnostics,
}

impl Default for MockGpu {
    fn default() -> Self {
        Self {
            next_ticket: 0,
            completed_ticket: 0,
            auto_complete: true,
            busy_next: false,
            source_gone_next: false,
            reset_busy: false,
            fill_calls: 0,
            external_calls: 0,
            readback_pattern: 0xab,
            diag: LightningGdiGpuDiagnostics::default(),
        }
    }
}

impl MockGpu {
    fn issue(&mut self) -> (LightningGdiGpuResult, u64) {
        if self.busy_next {
            self.busy_next = false;
            return (LightningGdiGpuResult::Busy, 0);
        }
        self.next_ticket += 1;
        if self.auto_complete {
            self.completed_ticket = self.next_ticket;
        }
        (LightningGdiGpuResult::Pending, self.next_ticket)
    }
}

impl GdiGpuOps for MockGpu {
    fn set_external_lookup(&mut self, _: LightningGdiExternalLookup, _: *mut c_void) {}
    fn initialize(&mut self, _: u32, _: u32) -> (LightningGdiGpuResult, u64) {
        self.issue()
    }
    fn select(&mut self, target: u32, source: u32) -> bool {
        (target as usize) < LIGHTNING_GDI_MAX_SURFACES
            && (source as usize) < LIGHTNING_GDI_MAX_SURFACES
    }
    fn surface_create(&mut self, _: u32, _: u32, _: u32) -> (LightningGdiGpuResult, u64) {
        self.diag.surface_creates += 1;
        self.issue()
    }
    fn surface_destroy(&mut self, _: u32) -> (LightningGdiGpuResult, u64) {
        self.diag.surface_destroys += 1;
        self.issue()
    }
    fn fill(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: u32,
    ) -> (LightningGdiGpuResult, u64) {
        self.fill_calls += 1;
        self.diag.fill_batches += 1;
        self.issue()
    }
    fn copy(
        &mut self,
        _: LightningDisplayRect,
        _: u32,
        _: u32,
        _: &[LightningDisplayRect],
    ) -> (LightningGdiGpuResult, u64) {
        self.issue()
    }
    fn external_image(
        &mut self,
        _: LightningDisplayRect,
        _: u32,
        _: u32,
        _: &[LightningDisplayRect],
        _: &LightningGdiExternalImage,
    ) -> (LightningGdiGpuResult, u64) {
        if self.source_gone_next {
            self.source_gone_next = false;
            return (LightningGdiGpuResult::SourceGone, 0);
        }
        self.external_calls += 1;
        self.diag.external_image_batches += 1;
        self.issue()
    }
    fn upload(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: &[u8],
    ) -> (LightningGdiGpuResult, u64) {
        self.diag.upload_batches += 1;
        self.issue()
    }
    fn blend(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: &[u8],
        _: u32,
        _: u32,
    ) -> (LightningGdiGpuResult, u64) {
        self.issue()
    }
    fn rop3(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: u32,
        _: u32,
        _: &[u8],
        _: u32,
        _: u32,
        _: u32,
    ) -> (LightningGdiGpuResult, u64) {
        self.issue()
    }
    fn raster(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: &LightningGdiRasterOperands,
        _: &[u8],
    ) -> (LightningGdiGpuResult, u64) {
        self.issue()
    }
    fn gradient(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: &LightningGdiGradientOperands,
    ) -> (LightningGdiGpuResult, u64) {
        self.issue()
    }
    fn readback_begin(&mut self, _: LightningDisplayRect) -> (LightningGdiGpuResult, u64) {
        self.issue()
    }
    fn readback_copy(&mut self, ticket: u64, output: &mut [u8]) -> LightningGdiGpuResult {
        if ticket > self.completed_ticket {
            return LightningGdiGpuResult::Pending;
        }
        output[..16].fill(self.readback_pattern);
        LightningGdiGpuResult::Ready
    }
    fn checkpoint(&mut self) -> (LightningGdiGpuResult, u64) {
        self.issue()
    }
    fn poll(&mut self, ticket: u64) -> LightningGdiGpuResult {
        if ticket <= self.completed_ticket {
            LightningGdiGpuResult::Ready
        } else {
            LightningGdiGpuResult::Pending
        }
    }
    fn reset(&mut self) -> LightningGdiGpuResult {
        if self.reset_busy {
            LightningGdiGpuResult::Busy
        } else {
            LightningGdiGpuResult::Ready
        }
    }
    fn diagnostics(&self) -> LightningGdiGpuDiagnostics {
        self.diag
    }
}

struct MockPublication {
    share_token: usize,
    pending: Option<(LightningGdiGpuImage, LightningGdiFrame)>,
    ready: bool,
    has_current: bool,
    detached: bool,
}

impl Default for MockPublication {
    fn default() -> Self {
        Self {
            share_token: 0x1000,
            pending: None,
            ready: false,
            has_current: false,
            detached: true,
        }
    }
}

impl GdiPublicationOps<MockGpu> for MockPublication {
    fn prepare(&mut self) -> LightningGdiGpuResult {
        LightningGdiGpuResult::Ready
    }
    fn begin(&mut self, _: &mut MockGpu, frame: &LightningGdiFrame) -> LightningGdiGpuResult {
        if self.pending.is_some() {
            return LightningGdiGpuResult::Busy;
        }
        self.pending = Some((
            LightningGdiGpuImage {
                texture: 7,
                framebuffer: 8,
                width: frame.width,
                height: frame.height,
                y_0_top: false,
            },
            *frame,
        ));
        self.ready = false;
        LightningGdiGpuResult::Pending
    }
    fn poll(&mut self) -> LightningGdiGpuResult {
        if self.pending.is_some() {
            self.ready = true;
        }
        LightningGdiGpuResult::Ready
    }
    fn fill_diagnostics(&self, _: &mut LightningGdiGpuDiagnostics) {}
    fn error(&self) -> (u32, u32) {
        (0, 0)
    }
    fn share_fence(&self) -> *mut c_void {
        self.share_token as *mut c_void
    }
    fn ready(&self) -> Option<(LightningGdiGpuImage, LightningGdiFrame)> {
        if self.ready {
            self.pending
        } else {
            None
        }
    }
    fn commit(&mut self, fences: &[*mut c_void], success: bool) -> bool {
        if !self.ready || self.pending.is_none() {
            return false;
        }
        let ok = success && (!self.has_current || !fences.is_empty());
        self.pending = None;
        self.ready = false;
        self.has_current = true;
        self.detached = false;
        ok
    }
    fn detach(&mut self, fences: &[*mut c_void], success: bool) -> bool {
        let ok = success && (!self.has_current || !fences.is_empty());
        self.has_current = false;
        self.detached = ok;
        ok
    }
    fn cancel(&mut self) {
        self.pending = None;
        self.ready = false;
    }
    fn has_current(&self) -> bool {
        self.has_current
    }
    fn needs_poll(&self) -> bool {
        self.pending.is_some() && !self.ready
    }
    fn delete_detached(self) -> Result<(), Self> {
        if self.detached { Ok(()) } else { Err(self) }
    }
}

fn write_cmd_to_bar4(arena: &mut [u8], cmd: &Command, pixels: &[u8]) {
    let encoded = encode_command(cmd);
    let base = LIGHTNING_GDI_TRANSFER_OFFSET;
    arena[base..base + encoded.len()].copy_from_slice(&encoded);
    if !pixels.is_empty() {
        let px_off = base + LIGHTNING_GDI_PIXEL_OFFSET;
        arena[px_off..px_off + pixels.len()].copy_from_slice(pixels);
    }
}

#[test]
fn gdi_controller_fill_batch_source_gone_and_mailbox() {
    let mut arena = vec![0u8; LIGHTNING_MEMORY_ARENA_BYTES as usize];
    let mut ctrl = LightningGdiController::new();
    let mut gpu = MockGpu::default();
    ctrl.set_available(true);
    ctrl.set_external_available(true);
    ctrl.set_mailbox(true);

    let mode = Mode {
        generation: 1,
        epoch: 1,
        width: 32,
        height: 32,
    };
    let full = LightningDisplayRect {
        x: 0,
        y: 0,
        width: 32,
        height: 32,
    };

    // BIND + baseline UPLOAD.
    let mut bind = Command {
        header: make_header(LIGHTNING_GDI_BIND, mode, 1),
        ..Command::default()
    };
    bind.header.destination = full;
    write_cmd_to_bar4(&mut arena, &bind, &[]);
    assert!(ctrl.write(LIGHTNING_GDI_REG_COMMAND, LIGHTNING_GDI_SUBMIT, Some(&arena), 32, 32));

    let mut upload = Command {
        header: make_header(LIGHTNING_GDI_UPLOAD, mode, 2),
        ..Command::default()
    };
    upload.header.flags = LIGHTNING_GDI_UPLOAD_BEGIN | LIGHTNING_GDI_UPLOAD_END;
    upload.header.reference = 2;
    upload.header.destination = full;
    upload.header.batch = full;
    upload.header.pixel_bytes = 32 * 32 * 4;
    let px = vec![0x55u8; 32 * 32 * 4];
    write_cmd_to_bar4(&mut arena, &upload, &px);
    assert!(ctrl.write(LIGHTNING_GDI_REG_COMMAND, LIGHTNING_GDI_SUBMIT, Some(&arena), 32, 32));
    ctrl.pump_holding(&mut gpu, Some(&mut arena), false);
    assert_eq!(ctrl.read(LIGHTNING_GDI_REG_COMPLETED_SEQUENCE), Some(2));

    // Two disjoint same-color fills coalesce into ONE GPU fill call!
    let mut f1 = Command {
        header: make_header(LIGHTNING_GDI_FILL, mode, 3),
        ..Command::default()
    };
    f1.header.destination = LightningDisplayRect {
        x: 0,
        y: 0,
        width: 8,
        height: 8,
    };
    f1.header.color = 0xffaa_bbcc;
    write_cmd_to_bar4(&mut arena, &f1, &[]);
    assert!(ctrl.write(LIGHTNING_GDI_REG_COMMAND, LIGHTNING_GDI_SUBMIT, Some(&arena), 32, 32));

    let mut f2 = f1;
    f2.header.sequence = 4;
    f2.header.destination.x = 16;
    write_cmd_to_bar4(&mut arena, &f2, &[]);
    assert!(ctrl.write(LIGHTNING_GDI_REG_COMMAND, LIGHTNING_GDI_SUBMIT, Some(&arena), 32, 32));

    ctrl.pump_holding(&mut gpu, Some(&mut arena), false);
    assert_eq!(gpu.fill_calls, 1);
    assert_eq!(ctrl.read(LIGHTNING_GDI_REG_COMPLETED_SEQUENCE), Some(4));

    // Mailbox latest-wins supersede: two replaceable full copies -> first superseded in SUBMIT!
    let mut e1 = Command {
        header: make_header(LIGHTNING_GDI_EXTERNAL_IMAGE, mode, 5),
        external: LightningGdiExternalImage {
            size: LIGHTNING_GDI_EXTERNAL_IMAGE_BYTES as u32,
            version: LIGHTNING_GDI_EXTERNAL_IMAGE_VERSION,
            context: 1,
            resource: 1,
            lease: 1,
            width: 32,
            height: 32,
            stride: 128,
            offset: 0,
        },
        ..Command::default()
    };
    e1.header.flags = LIGHTNING_GDI_EXTERNAL_REPLACEABLE;
    e1.header.destination = full;
    write_cmd_to_bar4(&mut arena, &e1, &[]);
    assert!(ctrl.write(LIGHTNING_GDI_REG_COMMAND, LIGHTNING_GDI_SUBMIT, Some(&arena), 32, 32));
    assert_eq!(ctrl.held(), 5);

    let mut e2 = e1;
    e2.header.sequence = 6;
    e2.external.lease = 2;
    write_cmd_to_bar4(&mut arena, &e2, &[]);
    assert!(ctrl.write(LIGHTNING_GDI_REG_COMMAND, LIGHTNING_GDI_SUBMIT, Some(&arena), 32, 32));
    assert_eq!(ctrl.present_counts(), (2, 1));
    assert_eq!(ctrl.read(LIGHTNING_GDI_REG_COMPLETED_SEQUENCE), Some(5));
    assert_eq!(ctrl.held(), 6);

    // SOURCE_GONE on e2 converts to ordered checkpoint no-op instead of canvas loss.
    gpu.source_gone_next = true;
    ctrl.pump_holding(&mut gpu, Some(&mut arena), false);
    assert_eq!(ctrl.read(LIGHTNING_GDI_REG_COMPLETED_SEQUENCE), Some(6));
    assert_eq!(ctrl.read(LIGHTNING_GDI_REG_STATUS), Some(LIGHTNING_GDI_ACCEPTED));
}

struct RuntimeHarness {
    publishes: u32,
    irqs: u32,
    last_irq: bool,
    last_serial: u64,
    clock_paced: bool,
}

unsafe extern "C" fn ui_true(_: *mut c_void) -> bool {
    true
}
unsafe extern "C" fn ui_sharing(_: *mut c_void, token: *mut c_void) -> bool {
    !token.is_null()
}
unsafe extern "C" fn ui_clock_paced(opaque: *mut c_void) -> bool {
    unsafe { &*(opaque as *const RuntimeHarness) }.clock_paced
}
unsafe extern "C" fn ui_publish(
    opaque: *mut c_void,
    _: *const LightningGdiGpuImage,
    _: *const LightningGdiFrame,
    _: *mut c_void,
    fences: *mut *mut c_void,
    capacity: usize,
    count: *mut usize,
    serial: u64,
) -> bool {
    let h = unsafe { &mut *(opaque as *mut RuntimeHarness) };
    h.publishes += 1;
    h.last_serial = serial;
    if capacity > 0 {
        unsafe {
            *fences = 0x2000 as *mut c_void;
            *count = 1;
        }
    }
    true
}
unsafe extern "C" fn ui_detach(
    _: *mut c_void,
    fences: *mut *mut c_void,
    capacity: usize,
    count: *mut usize,
) -> bool {
    if capacity > 0 {
        unsafe {
            *fences = 0x3000 as *mut c_void;
            *count = 1;
        }
    }
    true
}
unsafe extern "C" fn ui_interrupt(opaque: *mut c_void, asserted: bool, _: bool) {
    let h = unsafe { &mut *(opaque as *mut RuntimeHarness) };
    h.irqs += 1;
    h.last_irq = asserted;
}
unsafe extern "C" fn ui_failure(
    _: *mut c_void,
    _: *const c_char,
    _: u32,
    _: u32,
    _: u32,
) {
}

#[test]
fn gdi_runtime_preflight_irq_receipts_and_release() {
    let mut arena = vec![0u8; LIGHTNING_MEMORY_ARENA_BYTES as usize];
    let mut harness = RuntimeHarness {
        publishes: 0,
        irqs: 0,
        last_irq: false,
        last_serial: 0,
        clock_paced: true,
    };
    let ops = LightningGdiUiOps {
        supported: Some(ui_true),
        make_current: Some(ui_true),
        sharing: Some(ui_sharing),
        publish: Some(ui_publish),
        detach: Some(ui_detach),
        failure: Some(ui_failure),
        interrupt: Some(ui_interrupt),
        presentation_supported: Some(ui_true),
        consumer_paced: Some(ui_clock_paced),
        cancel_presentation: None,
    };
    let mut rt = GdiRuntime::new(
        ops,
        (&mut harness as *mut RuntimeHarness).cast::<c_void>(),
        MockGpu::default(),
        MockPublication::default(),
    )
    .unwrap();

    // Preflight succeeds on first pump.
    assert_eq!(rt.pump(1_000_000, 60_000, Some(&mut arena)), 0);
    let caps = rt.read(LIGHTNING_GDI_REG_CAPABILITIES).unwrap();
    assert_ne!(caps & LIGHTNING_GDI_CAP_COMPLETION_IRQ, 0);
    assert_ne!(caps & LIGHTNING_GDI_CAP_CONSUMER_RECEIPTS, 0);

    // Enable completion IRQ.
    assert!(rt.write(
        LIGHTNING_GDI_REG_IRQ_ENABLE,
        LIGHTNING_GDI_IRQ_COMPLETED,
        None,
        0,
        0
    ));

    let mode = Mode {
        generation: 1,
        epoch: 1,
        width: 16,
        height: 16,
    };
    let full = LightningDisplayRect {
        x: 0,
        y: 0,
        width: 16,
        height: 16,
    };
    let mut bind = Command {
        header: make_header(LIGHTNING_GDI_BIND, mode, 1),
        ..Command::default()
    };
    bind.header.destination = full;
    write_cmd_to_bar4(&mut arena, &bind, &[]);
    assert!(rt.write(
        LIGHTNING_GDI_REG_COMMAND,
        LIGHTNING_GDI_SUBMIT,
        Some(&arena),
        16,
        16
    ));
    let mut upload = Command {
        header: make_header(LIGHTNING_GDI_UPLOAD, mode, 2),
        ..Command::default()
    };
    upload.header.flags = LIGHTNING_GDI_UPLOAD_BEGIN | LIGHTNING_GDI_UPLOAD_END;
    upload.header.reference = 2;
    upload.header.destination = full;
    upload.header.batch = full;
    upload.header.pixel_bytes = 16 * 16 * 4;
    let px = vec![0x77u8; 16 * 16 * 4];
    write_cmd_to_bar4(&mut arena, &upload, &px);
    assert!(rt.write(
        LIGHTNING_GDI_REG_COMMAND,
        LIGHTNING_GDI_SUBMIT,
        Some(&arena),
        16,
        16
    ));

    // Pump 1 executes & begins publication snapshot.
    assert_ne!(rt.pump(2_000_000, 60_000, Some(&mut arena)), 0);
    assert!(harness.last_irq);
    // Pump 2 finishes publication and invokes UI publish.
    assert_eq!(rt.pump(3_000_000, 60_000, Some(&mut arena)), 0);
    assert_eq!(harness.publishes, 1);
    assert_eq!(harness.last_serial, 1);

    // Consumer acknowledges presentation receipt.
    rt.consumed(1, LIGHTNING_GDI_CONSUMER_SUCCESS);
    assert_eq!(rt.read(LIGHTNING_GDI_REG_CONSUMED_SEQUENCE), Some(2));
    assert_eq!(rt.diagnostics().1, 1);
    assert!(rt.release());
}

// ── 9. GL/EGL CPU-boundary checks (no active EGL context required) ──────────

#[cfg(feature = "opengl")]
#[test]
fn gl_owners_reject_null_and_no_context_cleanly() {
    use crate::cursor_gpu::*;
    use crate::gdi_gpu::*;
    use crate::gdi_publication::*;
    use crate::gl_area_bridge::*;

    unsafe {
        // Without a current EGL context, hardware gate returns false.
        let mut diag = LightningGdiGpuDiagnostics::default();
        assert!(!lightning_gdi_gpu_context_hardware(&mut diag));
        assert!(!lightning_gdi_gpu_context_hardware(core::ptr::null_mut()));

        let gpu = lightning_gdi_gpu_new();
        assert!(!gpu.is_null());
        let mut ticket = 99u64;
        assert_eq!(
            lightning_gdi_gpu_initialize(gpu, 16, 16, &mut ticket),
            LightningGdiGpuResult::Unavailable
        );
        assert_eq!(ticket, 0);
        assert_eq!(lightning_gdi_gpu_release(gpu), LightningGdiGpuResult::Ready);

        let pub_pool = lightning_gdi_publication_new();
        assert!(!pub_pool.is_null());
        assert_eq!(
            lightning_gdi_publication_prepare(pub_pool),
            LightningGdiGpuResult::Unavailable
        );
        assert!(lightning_gdi_publication_idle(pub_pool));
        assert!(lightning_gdi_publication_delete_detached(pub_pool));

        let cursor = lightning_cursor_gpu_new();
        assert!(!cursor.is_null());
        assert_eq!(
            lightning_cursor_gpu_prepare(
                cursor,
                1,
                false,
                0,
                0,
                0,
                0,
                core::ptr::null(),
                0
            ),
            LightningCursorGpuResult::Ready
        );
        let px = [0xffff_ffffu32];
        assert_eq!(
            lightning_cursor_gpu_prepare(cursor, 2, true, 1, 1, 0, 0, px.as_ptr(), 1),
            LightningCursorGpuResult::Rejected
        );
        assert!(lightning_cursor_gpu_release(cursor));

        let bridge = lightning_gl_area_bridge_new();
        assert!(!bridge.is_null());
        assert!(!lightning_gl_area_bridge_capture(bridge));
        assert!(!lightning_gl_area_bridge_has_image(bridge));
        assert!(!lightning_gl_area_bridge_has_consumer(bridge));
        assert!(lightning_gl_area_bridge_release_consumer(bridge));
        assert!(lightning_gl_area_bridge_release(bridge));
    }
}
