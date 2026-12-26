//! Pointer-free logical root definitions for full native pipeline serialization.
//! Little-endian words preserve register spaces, visibility, table origins and
//! exact sampler bits. No process key, GPU address or Vulkan owner is persisted.
use super::{RootPlan,RootParameter,wide_roots,SUPPORTED_ROOT_FLAGS};
const INVALID:i32=0x8007_0057u32 as i32;
const NO_MEMORY:i32=0x8007_000eu32 as i32;
const MORE_DATA:i32=0x887a_0003u32 as i32;
unsafe extern "C" {
    fn ql_dx12_native_recording_allocate(bytes:usize)->*mut core::ffi::c_void;
    fn ql_dx12_native_recording_free(memory:*mut core::ffi::c_void);
}
const MAGIC:u32=0x3143_5251;
const VERSION:u32=1;
const HEADER:usize=32;
const LEGACY_WORDS:usize=21;
const WIDE_WORDS:usize=20;

pub enum Definition<'a>{Legacy(&'a RootPlan),Wide{roots:u32,entries:&'a[wide_roots::Entry]}}
fn length(kind:u32,count:usize)->Option<usize>{count.checked_mul(if kind==0{LEGACY_WORDS}else{WIDE_WORDS})?.checked_add(8)?.checked_mul(4).filter(|&n|u32::try_from(n).is_ok())}
fn word(bytes:&[u8],index:usize)->u32{u32::from_le_bytes(bytes[index*4..index*4+4].try_into().unwrap())}
fn put(bytes:&mut[u8],index:usize,value:u32){bytes[index*4..index*4+4].copy_from_slice(&value.to_le_bytes());}
fn checksum(bytes:&[u8])->u32{let mut value=0x811c9dc5u32;for (i,&byte) in bytes.iter().enumerate(){if !(28..32).contains(&i){value=(value^u32::from(byte)).wrapping_mul(0x01000193);}}value}
impl Definition<'_>{
    pub fn byte_len(&self)->Result<usize,i32>{let (kind,count)=match self{Self::Legacy(plan)=>(0,plan.count as usize),Self::Wide{entries,..}=>(1,entries.len())};length(kind,count).ok_or(NO_MEMORY)}
    pub fn encode(&self,flags:u32,output:&mut[u8])->Result<usize,i32>{
        if flags&!SUPPORTED_ROOT_FLAGS!=0{return Err(INVALID);}
        let (kind,roots,count)=match self{
            Self::Legacy(plan) if plan.valid()=>(0,plan.root_count,plan.count as usize),
            Self::Wide{roots,entries} if !entries.is_empty()&&wide_roots::valid(*roots,entries)=>(1,*roots,entries.len()),
            _=>return Err(INVALID),
        };
        let needed=length(kind,count).ok_or(NO_MEMORY)?;if output.len()<needed{return Err(MORE_DATA);}
        let output=&mut output[..needed];
        for (i,value) in [MAGIC,VERSION,needed as u32,flags,kind,roots,count as u32,0].into_iter().enumerate(){put(output,i,value);}
        match self{
            Self::Legacy(plan)=>for i in 0..count{
                let p=plan.parameters[i];let start=8+i*LEGACY_WORDS;
                for (j,value) in [p.kind,p.register,p.space,p.words,p.visibility,p.offset,u32::from(plan.table_parameter[i]),u32::from(plan.range_counts[i])].into_iter().enumerate(){put(output,start+j,value);}
                for j in 0..13{put(output,start+8+j,plan.static_samplers[i][j]);}
            },
            Self::Wide{entries,..}=>for (i,e) in entries.iter().enumerate(){
                let start=8+i*WIDE_WORDS;
                for (j,value) in [e.root,e.kind,e.register,e.space,e.count,e.offset,e.visibility].into_iter().enumerate(){put(output,start+j,value);}
                for j in 0..13{put(output,start+7+j,e.sampler[j]);}
            },
        }
        let hash=checksum(output);put(output,7,hash);Ok(needed)
    }
}

pub struct View<'a>{bytes:&'a[u8],pub flags:u32,pub kind:u32,pub roots:u32,pub count:u32}
impl<'a> View<'a>{
    pub fn parse(bytes:&'a[u8])->Result<Self,i32>{
        if bytes.len()<HEADER||bytes.len()%4!=0||word(bytes,0)!=MAGIC||word(bytes,1)!=VERSION||word(bytes,2)as usize!=bytes.len()||word(bytes,3)&!SUPPORTED_ROOT_FLAGS!=0||word(bytes,4)>1||word(bytes,5)>64||word(bytes,7)!=checksum(bytes){return Err(INVALID);}
        let out=Self{bytes,flags:word(bytes,3),kind:word(bytes,4),roots:word(bytes,5),count:word(bytes,6)};
        if length(out.kind,out.count as usize)!=Some(bytes.len())||(out.kind==0&&out.count>64)||(out.kind==1&&out.count==0){return Err(INVALID);}
        Ok(out)
    }
    pub fn legacy(&self)->Result<RootPlan,i32>{
        if self.kind!=0{return Err(INVALID);}
        let mut plan=RootPlan::empty();plan.count=self.count;plan.root_count=self.roots;
        for i in 0..self.count as usize{
            let at=8+i*LEGACY_WORDS;
            plan.parameters[i]=RootParameter{kind:word(self.bytes,at),register:word(self.bytes,at+1),space:word(self.bytes,at+2),words:word(self.bytes,at+3),visibility:word(self.bytes,at+4),offset:word(self.bytes,at+5)};
            plan.table_parameter[i]=u8::try_from(word(self.bytes,at+6)).map_err(|_|INVALID)?;
            plan.range_counts[i]=u16::try_from(word(self.bytes,at+7)).map_err(|_|INVALID)?;
            for j in 0..13{plan.static_samplers[i][j]=word(self.bytes,at+8+j);}
            if matches!(plan.parameters[i].kind,2|3|4|6|7){plan.descriptors+=1;}
            if plan.parameters[i].kind==1{plan.words=plan.words.checked_add(plan.parameters[i].words).ok_or(INVALID)?;}
        }
        plan.words=plan.words.checked_add(plan.descriptors*2).ok_or(INVALID)?;
        if !plan.valid(){return Err(INVALID);}Ok(plan)
    }
    pub fn entry(&self,index:usize)->Result<wide_roots::Entry,i32>{
        if self.kind!=1||index>=self.count as usize{return Err(INVALID);}
        let at=8+index*WIDE_WORDS;let mut entry=wide_roots::Entry{root:word(self.bytes,at),kind:word(self.bytes,at+1),register:word(self.bytes,at+2),space:word(self.bytes,at+3),count:word(self.bytes,at+4),offset:word(self.bytes,at+5),visibility:word(self.bytes,at+6),..wide_roots::Entry::default()};
        for j in 0..13{entry.sampler[j]=word(self.bytes,at+7+j);}Ok(entry)
    }
}

/// Existing root leases keep the immutable logical definition alive throughout
/// sizing/copy; no backend construction or GPU work occurs during export.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_root_cache_write(device:usize,device_cookie:u64,storage:usize,cookie:u64,output:*mut u8,bytes:*mut usize)->i32{
    if bytes.is_null(){return INVALID;}
    let lease=match super::retain_empty_root_binding(device,device_cookie,storage,cookie){Ok(lease)=>lease,Err(status)=>return status};
    let definition=if lease.root.wide.address==0{Definition::Legacy(&lease.root.plan)}else{Definition::Wide{roots:lease.root.wide.root_count,entries:lease.root.wide.entries()}};
    let result=(||{
        let needed=definition.byte_len()?;
        if output.is_null(){unsafe{bytes.write(needed)};return Ok(());}
        let capacity=unsafe{bytes.read()};if capacity<needed{unsafe{bytes.write(needed)};return Err(MORE_DATA);}
        let output=unsafe{core::slice::from_raw_parts_mut(output,needed)};definition.encode(lease.root.flags,output)?;unsafe{bytes.write(needed)};Ok(())
    })();
    super::release_empty_root_binding(lease);result.err().unwrap_or(0)
}

/// Decode into the same real native root constructors used by original R0
/// creation. Only copied numeric definitions survive; source blob may retire.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_root_cache_restore(device:usize,device_cookie:u64,storage:usize,input:*const u8,bytes:usize,cookie:*mut u64)->i32{
    if input.is_null()||cookie.is_null()||bytes>isize::MAX as usize{return INVALID;}
    let input=unsafe{core::slice::from_raw_parts(input,bytes)};
    let view=match View::parse(input){Ok(view)=>view,Err(status)=>return status};
    if view.kind==0{
        let plan=match view.legacy(){Ok(plan)=>plan,Err(status)=>return status};
        return unsafe{super::ql_dx12_native_root_create_plan(device,device_cookie,storage,view.flags,&plan,cookie)};
    }
    let Some(allocation)=(view.count as usize).checked_mul(core::mem::size_of::<wide_roots::Entry>())else{return NO_MEMORY;};
    let data=unsafe{ql_dx12_native_recording_allocate(allocation)}.cast::<wide_roots::Entry>();if data.is_null(){return NO_MEMORY;}
    for i in 0..view.count as usize{unsafe{data.add(i).write(view.entry(i).expect("view fixes the validated record range"))};}
    let result=unsafe{super::ql_dx12_native_root_create_wide(device,device_cookie,storage,view.flags,view.roots,view.count,data,cookie)};
    unsafe{ql_dx12_native_recording_free(data.cast())};result
}

#[cfg(test)]
mod tests{
 use super::*;
 fn encoded(definition:Definition<'_>,flags:u32)->Vec<u8>{let mut data=vec![0;definition.byte_len().unwrap()];definition.encode(flags,&mut data).unwrap();data}
 fn repair(data:&mut[u8]){let value=checksum(data);put(data,7,value);}
 #[test]fn empty_and_full_legacy_roots_preserve_definitions(){
  for flags in [0,1,0x7f]{let data=encoded(Definition::Legacy(&RootPlan::empty()),flags);let view=View::parse(&data).unwrap();assert_eq!(view.flags,flags);assert!(view.legacy().unwrap()==RootPlan::empty());}
  let mut plan=RootPlan::empty();plan.count=2;plan.root_count=2;plan.descriptors=1;plan.words=6;
  plan.parameters[0]=RootParameter{kind:2,register:4,space:30,visibility:1,..RootParameter::default()};plan.parameters[1]=RootParameter{kind:1,register:8,space:20,words:4,offset:2,visibility:5};
  assert!(plan.valid());let data=encoded(Definition::Legacy(&plan),1);assert!(View::parse(&data).unwrap().legacy().unwrap()==plan);
 }
 #[test]fn wide_gapped_ranges_statics_and_unbounded_counts_preserve_all_words(){
  let mut entries:Vec<_>=(0..257).map(|i|wide_roots::Entry{root:0,kind:6,register:2*i,space:7,count:1,offset:3*i,visibility:5,..wide_roots::Entry::default()}).collect();
  entries.push(wide_roots::Entry{root:1,kind:6,register:1024,space:100,count:u32::MAX,offset:7,..wide_roots::Entry::default()});
  let mut sampler=[0;13];sampler[0]=0x15;sampler[6]=0x7fc01234;sampler[7]=1;sampler[12]=0x3f800000;
  entries.push(wide_roots::Entry{root:u32::MAX,kind:11,register:9,space:200,count:1,sampler,..wide_roots::Entry::default()});
  assert!(wide_roots::valid(2,&entries));let data=encoded(Definition::Wide{roots:2,entries:&entries},0x60);let view=View::parse(&data).unwrap();assert_eq!((view.flags,view.roots,view.count),(0x60,2,259));for(i,e)in entries.iter().enumerate(){assert!(view.entry(i).unwrap()==*e);}
 }
 #[test]fn malformed_headers_truncation_and_changed_words_are_rejected(){
  let data=encoded(Definition::Legacy(&RootPlan::empty()),0);for n in 0..data.len(){assert!(View::parse(&data[..n]).is_err());}
  for i in [0,4,8,12,16,20,24,28]{let mut bad=data.clone();bad[i]^=1;assert!(View::parse(&bad).is_err());}
  let mut bad=data.clone();put(&mut bad,4,2);repair(&mut bad);assert!(View::parse(&bad).is_err());
 }
 #[test]fn invalid_legacy_semantics_and_short_outputs_do_not_publish(){
  let mut plan=RootPlan::empty();plan.count=1;plan.root_count=1;plan.words=1;plan.parameters[0]=RootParameter{kind:1,words:1,..RootParameter::default()};
  let mut data=encoded(Definition::Legacy(&plan),0);put(&mut data,8,99);repair(&mut data);assert!(View::parse(&data).unwrap().legacy().is_err());
  let mut short=[0xa5;12];assert_eq!(Definition::Legacy(&plan).encode(0,&mut short),Err(MORE_DATA));assert_eq!(short,[0xa5;12]);
 }
}
