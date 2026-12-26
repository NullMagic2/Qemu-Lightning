use super::*;
fn footprint(format:u32,width:u32,height:u32,depth:u32)->ImageReadbackFootprint {
    let (_,bh,_)=native_images::formats::copy_geometry(format).unwrap();
    ImageReadbackFootprint{offset:512,row_pitch:256,slice_pitch:256*height.div_ceil(bh),width,height,depth,format,..ImageReadbackFootprint::default()}
}
#[test]
fn bc_all_typed_formats_use_blocks_and_float_sampling() {
    for entry in native_images::formats::BLOCK_FORMATS {
        assert_eq!(native_images::formats::copy_geometry(entry.dxgi),Some((4,4,entry.bytes)));
        assert_eq!(native_images::color_texel_bytes(entry.dxgi),None);
        assert!(native_images::supported_color_format(entry.dxgi));
        assert!(!native_images::render_target_color_format(entry.dxgi));
        assert_eq!(native_images::sampled_scalar_type(entry.dxgi),3);
    }
    assert_eq!(native_images::formats::BLOCK_FORMATS.len(),14);
    assert_eq!(native_images::formats::copy_geometry(28),Some((1,1,4)));
    assert_eq!(native_images::formats::copy_geometry(70),Some((4,4,8)));
}
#[test]
fn bc_tails_and_volume_footprints_count_block_rows() {
    for f in [71,77,80,95,99] {
        let b=native_images::formats::block_format(f).unwrap().bytes as u64;
        assert_eq!(footprint(f,1,1,1).byte_extent(),Some(b));
        assert_eq!(footprint(f,2,2,1).byte_extent(),Some(b));
        assert_eq!(footprint(f,8,8,1).byte_extent(),Some(256+2*b));
        assert_eq!(footprint(f,8,12,3).byte_extent(),Some(2*768+512+2*b));
    }
}
#[test]
fn bc_region_stride_and_block_alignment_are_enforced() {
    let mut f=footprint(71,4,4,2);f.offset=520;f.destination_x=4;f.destination_y=4;f.slice_pitch=768;
    assert_eq!(f.region_byte_extent(),Some(776));
    f.offset=516;assert_eq!(f.region_byte_extent(),None);f.offset=520;
    f.destination_x=2;assert_eq!(f.region_byte_extent(),None);f.destination_x=4;
    f.destination_y=3;assert_eq!(f.region_byte_extent(),None);
}
#[test]
fn bc_short_and_overflowing_footprints_are_rejected() {
    let mut f=footprint(77,68,4,1);assert!(f.byte_extent().is_none());
    f=footprint(77,4,4,1);f.offset=u64::MAX-511;assert!(f.byte_extent().is_none());
    f=footprint(77,4,4,1);f.slice_pitch=512;assert!(f.byte_extent().is_none());
    f=footprint(77,4,4,0);assert!(f.byte_extent().is_none());
}
#[test]
fn bc_copy_compatibility_stays_within_typeless_families() {
    for (a,b) in [(71,72),(74,75),(77,78),(80,81),(83,84),(95,96),(98,99)] {
        assert!(native_images::copy_color_format_compatible(a,b));
        assert!(native_images::copy_color_format_compatible(b,a));
    }
    for (a,b) in [(71,80),(74,77),(95,98),(28,71)] {assert!(!native_images::copy_color_format_compatible(a,b));}
}
#[test]
fn bc_ddi_physical_block_dimensions_preserve_small_mip_tails() {
    for size in [1,2,3,4] {
        let r=TextureCopyRegion{offset:512,row_pitch:256,slice_pitch:256,width:1,height:1,depth:1,format:71,physical_blocks:1,..TextureCopyRegion::default()};
        let f=r.normalize_geometry((size,size,1),true).unwrap().unwrap();
        assert_eq!((f.width,f.height,f.offset),(size,size,512));
        assert_eq!(f.region_byte_extent(),Some(8));
    }
}
#[test]
fn bc_ddi_block_coordinates_convert_before_pitched_addressing() {
    let r=TextureCopyRegion{offset:512,row_pitch:256,slice_pitch:512,width:2,height:2,depth:3,format:71,x:1,y:1,box_present:1,physical_blocks:1,left:1,top:1,right:2,bottom:2,back:3,..TextureCopyRegion::default()};
    let f=r.normalize_geometry((8,8,3),true).unwrap().unwrap();
    assert_eq!((f.width,f.height,f.depth,f.destination_x,f.destination_y,f.offset),(4,4,3,4,4,776));
    assert_eq!(f.region_byte_extent(),Some(1032));
    let mut bad=r;bad.width=u32::MAX;assert!(bad.normalize_geometry((8,8,3),true).is_err());
}
#[test]
fn bc_ddi_readback_coordinates_and_box_spans_use_block_units() {
    let r=TextureCopyRegion{offset:512,row_pitch:256,slice_pitch:512,width:2,height:2,depth:3,format:71,x:1,box_present:1,physical_blocks:1,left:1,top:1,right:2,bottom:2,back:3,..TextureCopyRegion::default()};
    let f=r.normalize_geometry((8,8,3),false).unwrap().unwrap();
    assert_eq!((f.width,f.height,f.offset,f.destination_x,f.destination_y),(4,4,520,4,4));
    let mut upload=r;upload.x=0;upload.y=0;upload.top=0;upload.bottom=1;
    let f=upload.normalize_geometry((6,4,3),true).unwrap().unwrap();
    assert_eq!(f.width,4); // A nonzero source origin must not truncate a fitting span.
}
#[test]
fn bc_typeless_resources_only_admit_typed_same_family_views() {
    for entry in native_images::formats::BLOCK_FORMATS {
        assert!(native_images::formats::block_typeless(entry.group));
        assert!(native_images::supported_color_format(entry.group));
        assert!(!native_images::render_target_color_format(entry.group));
        assert!(native_images::sampled_view_format(entry.group,entry.dxgi));
        assert!(!native_images::sampled_view_format(entry.group,entry.group));
        assert!(!native_images::sampled_view_format(entry.dxgi,entry.group));
        assert!(native_images::footprint_format(entry.group,entry.dxgi));
        assert!(native_images::copy_color_format_compatible(entry.group,entry.dxgi));
        for other in native_images::formats::BLOCK_FORMATS {
            assert_eq!(native_images::sampled_view_format(entry.group,other.dxgi),entry.group==other.group);
            assert_eq!(native_images::sampled_view_format(entry.dxgi,other.dxgi),entry.dxgi==other.dxgi);
        }
    }
}
#[test]
fn bc_typeless_shapes_keep_compressed_resource_restrictions() {
    for family in [70,73,76,79,82,94,97] {
        let mut r=native_images::ImageRequest{version:1,size:core::mem::size_of::<native_images::ImageRequest>() as u32,width:8,height:8,format:family,usage:3,node_mask:1,resource_type:3,array_layers:6,depth:1,sample_count:1,linear_layout:0};
        assert!(r.supported());r.linear_layout=1;assert!(!r.supported());r.linear_layout=0;
        r.sample_count=4;assert!(!r.supported());r.sample_count=1;
        r.resource_type=2;r.height=1;assert!(!r.supported());
        r.resource_type=4;r.height=8;r.array_layers=1;r.depth=3;assert!(r.supported());
        r.usage=1;assert!(!r.supported());
    }
}
#[test]
fn bc_typeless_copy_footprints_preserve_block_geometry() {
    for family in [70,73,76,79,82,94,97] {
        let entry=native_images::formats::block_resource_format(family).unwrap();
        assert_eq!(footprint(family,2,2,1).byte_extent(),Some(u64::from(entry.bytes)));
        assert_eq!(footprint(family,8,8,3).byte_extent(),footprint(entry.dxgi,8,8,3).byte_extent());
        for other in [70,73,76,79,82,94,97] {
            assert_eq!(native_images::footprint_format(family,other),family==other);
        }
    }
}

#[test]
fn whole_depth_resource_copies_preserve_actual_format_families(){
 for format in [20,39,40,45,55]{assert!(native_images::copy_resource_format_compatible(format,format));}
 for (a,b) in [(39,40),(40,39),(40,41),(41,40),(55,56),(56,55),(28,29),(71,72)]{assert!(native_images::copy_resource_format_compatible(a,b));}
 for (a,b) in [(20,45),(45,55),(40,55),(20,41)]{assert!(!native_images::copy_resource_format_compatible(a,b));}
 assert!(!native_images::copy_color_format_compatible(40,40));
}

#[test]
fn depth_subresource_planes_follow_mip_array_plane_order(){
 for format in [20,45]{
  assert_eq!(native_images::resource_plane_count(format),2);
  for plane in 0..2u32{for layer in 0..3u32{for mip in 0..4u32{
   let index=u64::from(mip+layer*4+plane*12);
   assert_eq!(native_images::image_subresource_parts(format,4,3,index),Some((mip,layer,plane)));
  }}}
  assert_eq!(native_images::image_subresource_parts(format,4,3,24),None);
 }
 for format in [39,40,55,28,71]{
  assert_eq!(native_images::resource_plane_count(format),1);
  assert_eq!(native_images::image_subresource_parts(format,4,3,11),Some((3,2,0)));
  assert_eq!(native_images::image_subresource_parts(format,4,3,12),None);
 }
 assert_eq!(native_images::image_subresource_parts(20,0,3,0),None);
 assert_eq!(native_images::image_subresource_parts(20,4,0,0),None);
}
