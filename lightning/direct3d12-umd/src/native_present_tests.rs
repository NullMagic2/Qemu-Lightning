use super::*;

#[test]
fn present_packet_and_primary_info_match_c_abi_sizes() {
    assert_eq!(core::mem::size_of::<PresentPacket>(), 32);
    assert_eq!(core::mem::size_of::<native_images::PrimaryInfo>(), 32);
}

#[test]
fn present_compose_full_surface_sets_present_stretch_convert_and_resolve_flags() {
    // Same format, single-sample: Stretch (4) | Present (8) = 12.
    let blit = build_present_blit_input(0, 0, (1920, 1080, 1), (1920, 1080, 1), 1, 87, 87, None)
        .unwrap()
        .expect("full-surface present blit");
    assert_eq!(blit.flags, 4 | 8);
    assert_eq!(blit.rotation, 1);
    assert_eq!((blit.source_left, blit.source_top, blit.source_right, blit.source_bottom), (0, 0, 1920, 1080));
    assert_eq!((blit.destination_left, blit.destination_top, blit.destination_right, blit.destination_bottom), (0, 0, 1920, 1080));
    assert_eq!((blit.clip_left, blit.clip_top, blit.clip_right, blit.clip_bottom), (0, 0, 0, 0));

    // Cross-format (R16G16B16A16_FLOAT -> B8G8R8A8_UNORM) + scaled + non-zero subresources.
    let converted = build_present_blit_input(2, 1, (1280, 720, 1), (1920, 1080, 1), 1, 10, 87, None)
        .unwrap()
        .expect("converted scaled present blit");
    assert_eq!(converted.flags, 2 | 4 | 8);
    assert_eq!((converted.source_subresource, converted.destination_subresource), (2, 1));

    // MSAA source requires Resolve (1) | Stretch (4) | Present (8).
    let resolved = build_present_blit_input(0, 0, (800, 600, 1), (800, 600, 1), 4, 28, 28, None)
        .unwrap()
        .expect("resolved present blit");
    assert_eq!(resolved.flags, 1 | 4 | 8);
}

#[test]
fn present_dirty_rects_clip_partial_bounds_and_skip_empty_or_offscreen_rects() {
    let dst = (1920, 1080, 1);
    let src = (1280, 720, 1);

    // Interior dirty rect preserves full viewport transform and sets exact scissor.
    let interior = build_present_blit_input(0, 0, src, dst, 1, 87, 87, Some([100, 50, 600, 400]))
        .unwrap()
        .expect("interior dirty rect");
    assert_eq!((interior.clip_left, interior.clip_top, interior.clip_right, interior.clip_bottom), (100, 50, 600, 400));
    assert_eq!((interior.destination_right, interior.destination_bottom), (1920, 1080));

    // Partially out-of-bounds dirty rect clamps cleanly to destination extent.
    let clamped = build_present_blit_input(0, 0, src, dst, 1, 87, 87, Some([-32, -16, 2048, 1200]))
        .unwrap()
        .expect("clamped dirty rect");
    assert_eq!((clamped.clip_left, clamped.clip_top, clamped.clip_right, clamped.clip_bottom), (0, 0, 1920, 1080));

    // Empty, inverted, or completely offscreen dirty rects are skipped cleanly.
    for empty in [
        [10, 10, 10, 50],
        [10, 50, 50, 50],
        [100, 100, 50, 200],
        [-100, -100, -10, -10],
        [1920, 0, 2000, 100],
        [0, 1080, 100, 1200],
    ] {
        assert!(build_present_blit_input(0, 0, src, dst, 1, 87, 87, Some(empty)).unwrap().is_none());
    }
}

#[test]
fn multi_buffer_flip_and_blt_swapchains_support_non_primary_and_primary_heaps() {
    // 3-buffer windowed Flip-model swapchain (non-primary RT heap, opaque layout, including HDR formats).
    for (buffer_idx, format) in [(0u32, 87u32), (1, 28), (2, 10), (3, 24)] {
        let shape = native_images::ImageShape {
            width: 1920,
            height: 1080,
            resource_type: native_images::IMAGE_RESOURCE_TEXTURE2D,
            depth_or_array: 1,
            mip_levels: 1,
            format,
            sample_count: 1,
            sample_quality: 0,
            layout: native_images::IMAGE_LAYOUT_OPAQUE,
            resource_flags: native_images::IMAGE_RESOURCE_RENDER_TARGET,
            initial_state: 0, // D3D12_RESOURCE_STATE_COMMON / PRESENT
            linear_layout: 0,
            ..native_images::ImageShape::default()
        };
        let heap = native_images::HeapShape {
            byte_size: 16 << 20,
            alignment: native_images::IMAGE_HEAP_ALIGNMENT,
            memory_pool: native_images::IMAGE_MEMORY_L1,
            cpu_page: native_images::IMAGE_CPU_NOT_AVAILABLE,
            heap_flags: native_images::IMAGE_HEAP_RT_DS,
            creation_node: 1,
            visible_node: 1,
            reserved: 0,
        };
        assert!(shape.supported(native_images::IMAGE_LAYOUT_OPAQUE), "buffer {buffer_idx} format {format}");
        assert!(heap.supported() && heap.accepts(&shape));
    }

    // Primary scanout swapchain heaps accept PRIMARY | RT_DS (0x30) and PRIMARY | RT_DS | NON_RT_DS (0x32).
    let primary_shape = native_images::ImageShape {
        width: 1920,
        height: 1080,
        resource_type: native_images::IMAGE_RESOURCE_TEXTURE2D,
        depth_or_array: 1,
        mip_levels: 1,
        format: 87,
        sample_count: 1,
        sample_quality: 0,
        layout: native_images::IMAGE_LAYOUT_ROW_MAJOR,
        resource_flags: native_images::IMAGE_RESOURCE_RENDER_TARGET,
        initial_state: 0,
        linear_layout: 1,
        ..native_images::ImageShape::default()
    };
    assert!(primary_shape.primary_shape());
    for flags in [native_images::IMAGE_HEAP_PRIMARY, 0x30, 0x32] {
        let heap = native_images::HeapShape {
            byte_size: 16 << 20,
            alignment: native_images::IMAGE_HEAP_ALIGNMENT,
            memory_pool: native_images::IMAGE_MEMORY_L1,
            cpu_page: native_images::IMAGE_CPU_NOT_AVAILABLE,
            heap_flags: flags,
            creation_node: 1,
            visible_node: 1,
            reserved: 0,
        };
        assert!(heap.supported() && heap.accepts(&primary_shape), "primary heap flags {flags:#x}");
    }
}

#[test]
fn r0_blit_present_flag_and_rotation_bounds_validation() {
    let base = ImageBlitInput {
        source_subresource: 0,
        destination_subresource: 1,
        source_left: 0,
        source_top: 0,
        source_right: 640,
        source_bottom: 480,
        destination_left: 0,
        destination_top: 0,
        destination_right: 640,
        destination_bottom: 480,
        flags: 8, // D3D12DDI_BLT_FLAG_PRESENT
        rotation: 1,
        ..ImageBlitInput::default()
    };
    assert!(base.valid_bounds((640, 480, 1), (640, 480, 1)));

    // 90-degree rotation without Stretch requires swapped width/height.
    let rotated = ImageBlitInput {
        destination_right: 480,
        destination_bottom: 640,
        rotation: 2,
        ..base
    };
    assert!(rotated.valid_bounds((640, 480, 1), (480, 640, 1)));

    // Unknown flag bit (> 15) and invalid rotation (> 4) are rejected.
    assert!(!ImageBlitInput { flags: 16, ..base }.valid_bounds((640, 480, 1), (640, 480, 1)));
    assert!(!ImageBlitInput { rotation: 5, ..base }.valid_bounds((640, 480, 1), (640, 480, 1)));
}
