//! Preserve genuine image and texel-buffer descriptor arrays in SPIR-V 1.0.
use super::shader_contract::MAX_OUTPUT;

/// Descriptor indexing is core in newer Vulkan targets, but the paired
/// translator emits SPIR-V1.0. Retained descriptor arrays therefore need the explicit
/// descriptor-indexing extension declaration as well as its capability.
pub(super) fn descriptor_indexing_extension(bytes:&[u8])->Option<Vec<u8>>{
    if bytes.len()<20 || bytes.len()%4!=0{return None;}
    let mut words:Vec<u32>=bytes.chunks_exact(4).map(|b|u32::from_le_bytes(b.try_into().unwrap())).collect();
    let extension=b"SPV_EXT_descriptor_indexing\0";
    let mut required=false;let mut present=false;let mut insertion=words.len();let mut at=5;
    while at<words.len(){let n=(words[at]>>16)as usize;let op=words[at]&65535;if n==0 || n>words.len()-at{return None;}
        if op==17 && n==2 && matches!(words[at+1],5304|5311|5305|5312|5309){required=true;}
        if op==10 && n==extension.len()/4+1 && words[at+1..at+n].iter().flat_map(|v|v.to_le_bytes()).eq(extension.iter().copied()){present=true;}
        if !matches!(op,17|10){insertion=insertion.min(at);}
        at+=n;
    }
    if required&&!present{
        if insertion==words.len() || words.len()+1+extension.len()/4>MAX_OUTPUT/4{return None;}
        let mut instruction=vec![(((extension.len()/4+1)as u32)<<16)|10];
        instruction.extend(extension.chunks_exact(4).map(|b|u32::from_le_bytes(b.try_into().unwrap())));
        words.splice(insertion..insertion,instruction);
    }
    Some(words.into_iter().flat_map(u32::to_le_bytes).collect())
}
