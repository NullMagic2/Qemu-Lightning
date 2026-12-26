//! Native color-format facts shared by Rust admission and generated C mappings.
pub struct ColorFormat {
    pub dxgi: u32,
    pub vulkan: &'static str,
    pub bytes: u32,
    pub scalar: u16,
    pub group: u32,
    pub channels: u32,
    pub bits: u32,
    pub encoding: u32,
}
const fn f(
    dxgi: u32,
    vulkan: &'static str,
    bytes: u32,
    scalar: u16,
    group: u32,
    channels: u32,
    bits: u32,
    encoding: u32,
) -> ColorFormat {
    ColorFormat {
        dxgi,
        vulkan,
        bytes,
        scalar,
        group,
        channels,
        bits,
        encoding,
    }
}
// Encoding: UNORM0, FLOAT1, UINT2, SINT3, SNORM4, SRGB5, RGB10A2_UNORM6, RGB10A2_UINT7, R11G11B10_UFLOAT8, R9G9B9E5_UFLOAT9.
pub const COLOR_FORMATS: &[ColorFormat] = &[
    f(2, "VK_FORMAT_R32G32B32A32_SFLOAT", 16, 3, 1, 4, 32, 1),
    f(3, "VK_FORMAT_R32G32B32A32_UINT", 16, 1, 1, 4, 32, 2),
    f(4, "VK_FORMAT_R32G32B32A32_SINT", 16, 2, 1, 4, 32, 3),
    f(10, "VK_FORMAT_R16G16B16A16_SFLOAT", 8, 3, 9, 4, 16, 1),
    f(11, "VK_FORMAT_R16G16B16A16_UNORM", 8, 3, 9, 4, 16, 0),
    f(13, "VK_FORMAT_R16G16B16A16_SNORM", 8, 3, 9, 4, 16, 4),
    f(16, "VK_FORMAT_R32G32_SFLOAT", 8, 3, 15, 2, 32, 1),
    f(17, "VK_FORMAT_R32G32_UINT", 8, 1, 15, 2, 32, 2),
    f(18, "VK_FORMAT_R32G32_SINT", 8, 2, 15, 2, 32, 3),
    f(24, "VK_FORMAT_A2B10G10R10_UNORM_PACK32", 4, 3, 23, 4, 10, 6),
    f(28, "VK_FORMAT_R8G8B8A8_UNORM", 4, 3, 27, 4, 8, 0),
    f(29, "VK_FORMAT_R8G8B8A8_SRGB", 4, 3, 27, 4, 8, 5),
    f(31, "VK_FORMAT_R8G8B8A8_SNORM", 4, 3, 27, 4, 8, 4),
    f(34, "VK_FORMAT_R16G16_SFLOAT", 4, 3, 33, 2, 16, 1),
    f(35, "VK_FORMAT_R16G16_UNORM", 4, 3, 33, 2, 16, 0),
    f(37, "VK_FORMAT_R16G16_SNORM", 4, 3, 33, 2, 16, 4),
    f(41, "VK_FORMAT_R32_SFLOAT", 4, 3, 39, 1, 32, 1),
    f(42, "VK_FORMAT_R32_UINT", 4, 1, 39, 1, 32, 2),
    f(43, "VK_FORMAT_R32_SINT", 4, 2, 39, 1, 32, 3),
    f(49, "VK_FORMAT_R8G8_UNORM", 2, 3, 48, 2, 8, 0),
    f(51, "VK_FORMAT_R8G8_SNORM", 2, 3, 48, 2, 8, 4),
    f(54, "VK_FORMAT_R16_SFLOAT", 2, 3, 53, 1, 16, 1),
    f(56, "VK_FORMAT_R16_UNORM", 2, 3, 53, 1, 16, 0),
    f(58, "VK_FORMAT_R16_SNORM", 2, 3, 53, 1, 16, 4),
    f(61, "VK_FORMAT_R8_UNORM", 1, 3, 60, 1, 8, 0),
    f(63, "VK_FORMAT_R8_SNORM", 1, 3, 60, 1, 8, 4),
    f(65, "VK_FORMAT_A8_UNORM_KHR", 1, 3, 65, 1, 8, 0),
    f(85, "VK_FORMAT_R5G6B5_UNORM_PACK16", 2, 3, 85, 3, 5, 0),
    f(86, "VK_FORMAT_A1R5G5B5_UNORM_PACK16", 2, 3, 86, 4, 5, 0),
    f(87, "VK_FORMAT_B8G8R8A8_UNORM", 4, 3, 90, 4, 8, 0),
    f(91, "VK_FORMAT_B8G8R8A8_SRGB", 4, 3, 90, 4, 8, 5),
    f(12, "VK_FORMAT_R16G16B16A16_UINT", 8, 1, 9, 4, 16, 2),
    f(14, "VK_FORMAT_R16G16B16A16_SINT", 8, 2, 9, 4, 16, 3),
    f(25, "VK_FORMAT_A2B10G10R10_UINT_PACK32", 4, 1, 23, 4, 10, 7),
    f(30, "VK_FORMAT_R8G8B8A8_UINT", 4, 1, 27, 4, 8, 2),
    f(32, "VK_FORMAT_R8G8B8A8_SINT", 4, 2, 27, 4, 8, 3),
    f(36, "VK_FORMAT_R16G16_UINT", 4, 1, 33, 2, 16, 2),
    f(38, "VK_FORMAT_R16G16_SINT", 4, 2, 33, 2, 16, 3),
    f(50, "VK_FORMAT_R8G8_UINT", 2, 1, 48, 2, 8, 2),
    f(52, "VK_FORMAT_R8G8_SINT", 2, 2, 48, 2, 8, 3),
    f(57, "VK_FORMAT_R16_UINT", 2, 1, 53, 1, 16, 2),
    f(59, "VK_FORMAT_R16_SINT", 2, 2, 53, 1, 16, 3),
    f(62, "VK_FORMAT_R8_UINT", 1, 1, 60, 1, 8, 2),
    f(64, "VK_FORMAT_R8_SINT", 1, 2, 60, 1, 8, 3),
    f(26, "VK_FORMAT_B10G11R11_UFLOAT_PACK32", 4, 3, 26, 3, 11, 8),
    f(67, "VK_FORMAT_E5B9G9R9_UFLOAT_PACK32", 4, 3, 67, 3, 9, 9),
];
/// BGRX shares Vulkan BGRA storage;sampled views replace the unused X byte.
/// Separate entries avoid duplicate Vulkan switch labels in generated tables.
pub const BGRX_FORMATS:&[ColorFormat]=&[
 f(88,"VK_FORMAT_B8G8R8A8_UNORM",4,3,92,3,8,0),
 f(93,"VK_FORMAT_B8G8R8A8_SRGB",4,3,92,3,8,5),
];
pub fn bgrx(format:u32)->bool{matches!(format,88|92|93)}
pub fn color_format(format: u32) -> Option<&'static ColorFormat> {
    COLOR_FORMATS.iter().chain(BGRX_FORMATS).find(|entry| entry.dxgi == format)
}

/// RGB32 texture payloads remain96-bit; native Vulkan backing is RGBA32.
/// These facts do not add disallowed RGB32 UAV formats to buffer policy.
pub const RGB32_FORMATS:&[ColorFormat]=&[
 f(6,"VK_FORMAT_R32G32B32_SFLOAT",12,3,5,3,32,1),
 f(7,"VK_FORMAT_R32G32B32_UINT",12,1,5,3,32,2),
 f(8,"VK_FORMAT_R32G32B32_SINT",12,2,5,3,32,3),
];
pub fn rgb32(format:u32)->bool{matches!(format,5..=8)}
/// Shared R/B and independent G per two-pixel4-byte block; GPU backing is RGBA8.
pub const PACKED_RGB_FORMATS:&[ColorFormat]=&[
 f(68,"VK_FORMAT_R8G8B8A8_UNORM",2,3,68,3,8,0),
 f(69,"VK_FORMAT_R8G8B8A8_UNORM",2,3,69,3,8,0),
];
pub fn packed_rgb(format:u32)->bool{matches!(format,68|69)}
pub fn texture_color_format(format:u32)->Option<&'static ColorFormat>{color_format(format).or_else(||RGB32_FORMATS.iter().chain(PACKED_RGB_FORMATS).find(|f|f.dxgi==format))}

/// Typeless color backing uses a concrete format solely for allocation.
/// View formats remain typed and are checked against the declared DXGI family.
/// Resource usage selects the separate depth backing for depth-capable families.
pub const TYPELESS_COLOR_FORMATS:&[u32]=&[1,5,9,15,23,27,33,39,48,53,60,90,92];
pub fn color_typeless(format:u32)->bool{TYPELESS_COLOR_FORMATS.contains(&format)}
pub fn color_resource_format(format:u32)->Option<&'static ColorFormat>{
 texture_color_format(format).or_else(||if color_typeless(format){COLOR_FORMATS.iter().chain(RGB32_FORMATS).chain(BGRX_FORMATS).find(|f|f.group==format)}else{None})
}
pub fn color_view_compatible(resource:u32,view:u32)->bool{
 texture_color_format(view).is_some_and(|typed|resource==view || (color_typeless(resource)&&typed.group==resource))
}

pub fn image_storage_format(format:u32)->bool {
 !rgb32(format) && !packed_rgb(format) && !bgrx(format) && !matches!(format,85|86) &&
 color_resource_format(format).is_some_and(|f|f.encoding!=5 && f.dxgi!=67)
}

/// UAV buffer formats exclude alpha-only, sRGB, BGRA and shared-exponent layouts.
pub fn buffer_texel_bytes(format:u32)->Option<u32>{
 color_format(format).filter(|f|f.encoding!=5 && !matches!(format,65|67|85|86|87|88|93)).map(|f|f.bytes)
}
/// SRVs additionally admit the required three-component32-bit formats; their
/// native texel-buffer representation remains RGB32 rather than RGBA backing.
pub fn buffer_srv_format(format:u32)->Option<&'static ColorFormat>{
 if buffer_texel_bytes(format).is_some(){color_format(format)}else{RGB32_FORMATS.iter().find(|f|f.dxgi==format)}
}
pub fn buffer_srv_bytes(format:u32)->Option<u32>{buffer_srv_format(format).map(|f|f.bytes)}
pub fn buffer_srv_return_class(format:u32)->Option<u16>{buffer_srv_format(format).map(|f|if f.scalar==3{41}else if f.scalar==1{42}else{43})}
pub fn buffer_float_clear_format(format:u32)->bool{
 buffer_texel_bytes(format).is_some() && color_format(format).is_some_and(|f|f.scalar==3)
}
fn component_bits(f:&ColorFormat,lane:usize)->u32{
 if f.dxgi==85 && lane==1{6}else if f.dxgi==86 && lane==3{1}else if matches!(f.dxgi,24|25) && lane==3{2}else if f.dxgi==26 && lane==2{10}else{f.bits}
}
/// UINT clear layout is bit precise, including UINT clears of floating formats.
pub fn buffer_clear_uint_pattern(format:u32,values:[u32;4])->Option<[u32;4]>{
 buffer_texel_bytes(format)?;pack_clear_bits(color_format(format)?,values)
}
fn pack_clear_bits(f:&ColorFormat,values:[u32;4])->Option<[u32;4]>{
 let mut result=[0;4];let mut at=0;
 for lane in 0..f.channels as usize {
  let bits=component_bits(f,lane);let mask=if bits==32{u32::MAX}else{(1u32<<bits)-1};
  result[at/32]|=(values[lane]&mask)<<(at%32);at+=bits as usize;
 }
 Some(result)
}
/// Binary16/unsigned-float conversions use D3D round-to-zero, preserving
/// representable denormals and signed zero. Finite overflow saturates; actual
/// infinities and NaNs keep their distinct classes.
fn reduced_float(bits:u32,mantissa_bits:u32,signed:bool)->u32{
 let negative=bits>>31!=0;let exponent=(bits>>23)&255;let fraction=bits&0x7fffff;
 let sign=if signed && negative{1u32<<(5+mantissa_bits)}else{0};
 let infinity=31u32<<mantissa_bits;
 if exponent==255 {
  if fraction!=0{return sign|infinity|(1u32<<(mantissa_bits-1));}
  return if negative && !signed{0}else{sign|infinity};
 }
 if (negative && !signed) || exponent==0{return sign;}
 let e=exponent as i32-127;
 if e>15{return sign|(infinity-1);}
 if e>=-14{return sign|(((e+15) as u32)<<mantissa_bits)|(fraction>>(23-mantissa_bits));}
 let shift=(23-mantissa_bits) as i32-14-e;
 sign|if shift<32{(fraction|0x800000)>>shift}else{0}
}
/// Exact integer arithmetic avoids dependence on the caller's CPU rounding or
/// denormal mode. Normalized clears clamp, map NaN to zero and round ties away
/// from zero; the result meets D3D's normalized conversion/invertibility rules.
fn normalized_float(bits:u32,width:u32,signed:bool)->u32{
 let magnitude=bits&0x7fffffff;let negative=bits>>31!=0;
 if magnitude>0x7f800000 || (negative && !signed){return 0;}
 let maximum=(1u32<<(width-u32::from(signed)))-1;
 let value=if magnitude>=0x3f800000{maximum}else{
  let exponent=magnitude>>23;let shift=150-exponent;
  if shift>=64{0}else{let product=u64::from((magnitude&0x7fffff)|0x800000)*u64::from(maximum);((product+(1u64<<(shift-1)))>>shift) as u32}
 };
 if negative{(-(value as i32)) as u32}else{value}
}
fn float_clear_component(f:&ColorFormat,lane:usize,value:u32)->Option<u32>{
 let bits=component_bits(f,lane);Some(match f.encoding{
  0|6=>normalized_float(value,bits,false),4=>normalized_float(value,bits,true),
  1 if bits==32=>value,1=>reduced_float(value,10,true),
  8=>reduced_float(value,bits-5,false),_=>return None,
 })
}
pub fn image_clear_uint_pattern(format:u32,mut values:[u32;4])->Option<[u32;4]>{
 let f=color_format(format)?;if f.encoding==5 || format==67 || bgrx(format){return None;}
 if format==65{values[0]=values[3];}
 if matches!(format,85|86|87){values.swap(0,2);}
 pack_clear_bits(f,values)
}
pub fn buffer_clear_float_pattern(format:u32,values:[u32;4])->Option<[u32;4]>{
 if !buffer_float_clear_format(format){return None;}
 let f=color_format(format)?;let mut encoded=[0;4];
 for lane in 0..f.channels as usize{encoded[lane]=float_clear_component(f,lane,values[lane])?;}
 buffer_clear_uint_pattern(format,encoded)
}
fn expanded_float(code:u32,mantissa_bits:u32,signed:bool)->u32{
 let sign=if signed{(code>>(5+mantissa_bits))<<31}else{0};
 let exponent=(code>>mantissa_bits)&31;let fraction=code&((1<<mantissa_bits)-1);
 if exponent==31{return sign|0x7f800000|(fraction<<(23-mantissa_bits));}
 if exponent!=0{return sign|((exponent+112)<<23)|(fraction<<(23-mantissa_bits));}
 if fraction==0{return sign;}
 let top=31-fraction.leading_zeros();
 sign|((top+113-mantissa_bits)<<23)|((fraction-(1<<top))<<(23-top))
}
/// Give Vulkan values exactly representable in the destination after the D3D
/// conversion. Vulkan's own float rounding then cannot change RTZ results.
/// Decoded normalized values remain inside the original code's inverse range.
pub fn image_float_clear_values(format:u32,values:[u32;4])->Option<[u32;4]>{
 let f=color_format(format)?;if f.scalar!=3{return None;}
 let mut converted=values;
 for component in 0..f.channels as usize{
  let lane=if format==65{3}else{component};
  let code=float_clear_component(f,lane,values[lane])?;let bits=component_bits(f,lane);
  converted[lane]=match f.encoding{
   0|6=>(code as f32/((1u32<<bits)-1) as f32).to_bits(),
   4=>((code as i32) as f32/((1u32<<(bits-1))-1) as f32).to_bits(),
   1 if bits==32=>code,1=>expanded_float(code,10,true),
   8=>expanded_float(code,bits-5,false),_=>return None,
  };
 }
 Some(converted)
}

pub struct BlockFormat {pub dxgi:u32,pub vulkan:&'static str,pub bytes:u32,pub group:u32}
// BC payloads are4x4x1 blocks. They are sampled float textures,never texel
// buffers,color attachments or storage images. Typeless views remain separate.
pub const BLOCK_FORMATS:&[BlockFormat]=&[
 BlockFormat{dxgi:71,vulkan:"VK_FORMAT_BC1_RGBA_UNORM_BLOCK",bytes:8,group:70},
 BlockFormat{dxgi:72,vulkan:"VK_FORMAT_BC1_RGBA_SRGB_BLOCK",bytes:8,group:70},
 BlockFormat{dxgi:74,vulkan:"VK_FORMAT_BC2_UNORM_BLOCK",bytes:16,group:73},
 BlockFormat{dxgi:75,vulkan:"VK_FORMAT_BC2_SRGB_BLOCK",bytes:16,group:73},
 BlockFormat{dxgi:77,vulkan:"VK_FORMAT_BC3_UNORM_BLOCK",bytes:16,group:76},
 BlockFormat{dxgi:78,vulkan:"VK_FORMAT_BC3_SRGB_BLOCK",bytes:16,group:76},
 BlockFormat{dxgi:80,vulkan:"VK_FORMAT_BC4_UNORM_BLOCK",bytes:8,group:79},
 BlockFormat{dxgi:81,vulkan:"VK_FORMAT_BC4_SNORM_BLOCK",bytes:8,group:79},
 BlockFormat{dxgi:83,vulkan:"VK_FORMAT_BC5_UNORM_BLOCK",bytes:16,group:82},
 BlockFormat{dxgi:84,vulkan:"VK_FORMAT_BC5_SNORM_BLOCK",bytes:16,group:82},
 BlockFormat{dxgi:95,vulkan:"VK_FORMAT_BC6H_UFLOAT_BLOCK",bytes:16,group:94},
 BlockFormat{dxgi:96,vulkan:"VK_FORMAT_BC6H_SFLOAT_BLOCK",bytes:16,group:94},
 BlockFormat{dxgi:98,vulkan:"VK_FORMAT_BC7_UNORM_BLOCK",bytes:16,group:97},
 BlockFormat{dxgi:99,vulkan:"VK_FORMAT_BC7_SRGB_BLOCK",bytes:16,group:97},
];
pub fn block_format(format:u32)->Option<&'static BlockFormat>{BLOCK_FORMATS.iter().find(|entry|entry.dxgi==format)}
// A typeless BC resource uses the first typed format in its family for storage.
// View selection remains independent; typeless formats are never shader types.
pub fn block_resource_format(format:u32)->Option<&'static BlockFormat>{
    block_format(format).or_else(||BLOCK_FORMATS.iter().find(|entry|entry.group==format))
}
pub fn block_typeless(format:u32)->bool {
    block_format(format).is_none() && block_resource_format(format).is_some()
}
pub fn copy_geometry(format:u32)->Option<(u32,u32,u32)>{
 if matches!(format,39|40){return Some((1,1,4));}
 if matches!(format,53|55){return Some((1,1,2));}
 if packed_rgb(format){Some((2,1,4))}else if let Some(block)=block_resource_format(format){Some((4,4,block.bytes))}else{color_resource_format(format).map(|entry|(1,1,entry.bytes))}
}

/// Documented raw reinterpret copies preserve packed bits,not numeric values.
/// Keep this relation separate from compatible resource/view families.
pub fn reinterpret_copy_compatible(source:u32,destination:u32)->bool {
 fn direction(raw:u32,packed:u32)->bool {
  if packed==67{return matches!(raw,42|43);}
  let Some(block)=block_resource_format(packed)else{return false;};
  match block.group {70|79=>matches!(raw,12|14|17|18),73|76|82=>matches!(raw,3|4),_=>false}
 }
 direction(source,destination)||direction(destination,source)
}
pub fn reinterpret_copy_extent(source:u32,destination:u32,width:u32,height:u32)->Option<(u32,u32)>{
 let (sw,sh,_)=copy_geometry(source)?;let(dw,dh,_)=copy_geometry(destination)?;
 Some((width.div_ceil(sw).checked_mul(dw)?,height.div_ceil(sh).checked_mul(dh)?))
}

#[cfg(test)]
mod buffer_float_clear_tests {
 use super::*;
 #[test]fn normalized_clears_clamp_and_preserve_signed_channel_layout(){
  assert_eq!(buffer_clear_float_pattern(28,[0x7fc00001,0xff800000,0x3f000000,0x7f800000]),Some([0xff800000,0,0,0]));
  assert_eq!(buffer_clear_float_pattern(31,[0xff800000,0xbf000000,0x3f000000,0x7f800000]),Some([0x7f40c081,0,0,0]));
  assert_eq!(buffer_clear_float_pattern(24,[0,0x3f000000,0x3f800000,0x3f000000]),Some([0xbff80000,0,0,0]));
 }
 #[test]fn half_clear_uses_rtz_and_distinguishes_finite_overflow_from_infinity(){
  assert_eq!(buffer_clear_float_pattern(10,[0x3f000000,0xbf800000,0x47800000,0x80000000]),Some([0xbc003800,0x80007bff,0,0]));
  assert_eq!(reduced_float(0x33800000,10,true),1);
  assert_eq!(reduced_float(0x33000000,10,true),0);
  assert_eq!(reduced_float(0xb3000000,10,true),0x8000);
  assert_eq!(reduced_float(0x3f801fff,10,true),0x3c00);
  assert_eq!(reduced_float(0x7f800000,10,true),0x7c00);
  assert_eq!(reduced_float(0xff800000,10,true),0xfc00);
  assert_eq!(reduced_float(0xff800001,10,true),0xfe00);
 }
 #[test]fn packed_unsigned_float_clears_clamp_negative_finite_and_preserve_nan_class(){
  assert_eq!(buffer_clear_float_pattern(26,[0x47800000,0xbf800000,0x7f800000,0]),Some([0xf80007bf,0,0,0]));
  assert_eq!(reduced_float(0xffc00001,6,false),0x7e0);
  assert_eq!(reduced_float(0xff800000,6,false),0);
  assert_eq!(reduced_float(0x35800000,6,false),1);
 }
 #[test]fn image_values_represent_the_same_rtz_codes_before_vulkan_conversion(){
  let v=image_float_clear_values(10,[0x3f801fff,0x47800000,0x33800000,0x80000000]).unwrap();
  assert_eq!(v,[0x3f800000,0x477fe000,0x33800000,0x80000000]);
  for code in 0..0x7c00 {let value=expanded_float(code,10,true);assert_eq!(reduced_float(value,10,true),code);assert_eq!(reduced_float(value|0x80000000,10,true),code|0x8000);}
 }
 #[test]fn float_clear_catalog_excludes_integer_raw_srgb_and_non_uav_formats(){
  assert_eq!(COLOR_FORMATS.iter().filter(|f|buffer_float_clear_format(f.dxgi)).count(),20);
  for f in [0,39,42,43,29,87,91,67]{assert!(buffer_clear_float_pattern(f,[0;4]).is_none());}
 }
}

#[cfg(test)]
mod image_uint_clear_tests{
 use super::*;
 #[test]fn image_uint_bits_preserve_nan_sign_payload_and_bgra_order(){
  assert_eq!(image_clear_uint_pattern(10,[0xffff7c01,0x1234fc55,0x7e11,0x8012]),Some([0xfc557c01,0x80127e11,0,0]));
  assert_eq!(image_clear_uint_pattern(41,[0xff812345,0,0,0]),Some([0xff812345,0,0,0]));
  assert_eq!(image_clear_uint_pattern(87,[0x11223344,0x55667788,0x99aabbcc,0xddeeff00]),Some([0x004488cc,0,0,0]));
  assert_eq!(image_clear_uint_pattern(65,[1,2,3,0x123497]),Some([151,0,0,0]));
  assert!(buffer_texel_bytes(65).is_none());
  assert_eq!(image_float_clear_values(65,[0x3f600000,0x3f200000,0x3ec00000,0x3f000000]).unwrap()[3],(128.0f32/255.0).to_bits());
  assert_eq!(image_float_clear_values(65,[0,0,0,0x7fc00000]).unwrap()[3],0);
  for format in [29,91,67]{assert!(image_clear_uint_pattern(format,[0;4]).is_none());}
 }
}

#[cfg(test)]
mod typeless_color_tests {
 use super::*;
 #[test]fn typeless_families_preserve_typed_view_classes_and_payload_geometry(){
  for &family in TYPELESS_COLOR_FORMATS{
   let base=color_resource_format(family).unwrap();assert_eq!(base.group,family);assert!(color_format(family).is_none());
   assert_eq!(copy_geometry(family),Some((1,1,base.bytes)));
   for typed in COLOR_FORMATS{
    assert_eq!(color_view_compatible(family,typed.dxgi),typed.group==family);
    assert!(!color_view_compatible(typed.dxgi,family));
   }
  }
 }
 #[test]fn depth_families_and_typed_allocations_keep_their_existing_view_policy(){
  for format in [0,19,44,40,55,70]{assert!(!color_typeless(format));}
  for format in [39,53]{assert!(color_typeless(format));}
  assert!(!color_view_compatible(28,29));assert!(!color_view_compatible(28,30));
  assert!(color_view_compatible(27,29));assert!(color_view_compatible(27,30));
  for format in [68,69]{assert_eq!(copy_geometry(format),Some((2,1,4)));assert!(buffer_texel_bytes(format).is_none());assert!(color_format(format).is_none());assert!(color_view_compatible(format,format));}
  assert!(!color_view_compatible(68,69));assert!(!color_view_compatible(69,68));
 }
}

#[cfg(test)]
mod rgb32_tests{
 use super::*;
 #[test]fn rgb32_textures_preserve96_bit_payloads_and_typed_view_classes(){
  for (format,scalar) in [(6,3),(7,1),(8,2)]{let f=texture_color_format(format).unwrap();assert_eq!((f.bytes,f.channels,f.bits,f.scalar),(12,3,32,scalar));assert_eq!(copy_geometry(format),Some((1,1,12)));assert!(color_view_compatible(5,format));assert!(color_view_compatible(format,format));assert!(!color_view_compatible(format,if format==6{7}else{6}));assert!(buffer_texel_bytes(format).is_none());}
  assert_eq!(copy_geometry(5),Some((1,1,12)));assert!(!color_view_compatible(5,2));
 }
}
