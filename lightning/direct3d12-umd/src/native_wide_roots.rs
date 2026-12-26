//! Owned logical root definitions independent of the bounded shader binding ABI.
use core::{ffi::c_void,mem,slice};
const INVALID:i32=0x8007_0057u32 as i32;
const NO_MEMORY:i32=0x8007_000Eu32 as i32;
const FAIL:i32=0x8000_4005u32 as i32;

#[repr(C)]
#[derive(Clone,Copy,Default,PartialEq,Eq)]
pub struct Entry {
    pub root:u32,pub kind:u32,pub register:u32,pub space:u32,
    pub count:u32,pub offset:u32,pub visibility:u32,pub sampler:[u32;13],
}
fn class(kind:u32)->u32{match kind{3|6=>3,4|7=>4,8|11=>5,_=>2}}
fn span(e:&Entry)->u64{if matches!(e.kind,5..=8){if e.count==u32::MAX{(1u64<<32)-u64::from(e.register)}else{u64::from(e.count)}}else{1}}
fn heap_end(e:&Entry)->u64{if e.count==u32::MAX{1u64<<32}else{u64::from(e.offset)+u64::from(e.count)}}
pub fn valid(root_count:u32,entries:&[Entry])->bool {
    if root_count>64{return false;}
    let mut seen=0u64;let mut cost=0u32;
    for (i,e) in entries.iter().enumerate(){
        if e.visibility>5 || e.count==0 || !matches!(e.kind,1..=8|11){return false;}
        if e.kind==11 {
            if e.root!=u32::MAX || e.count!=1 || e.offset!=0{return false;}
        }else{
            if e.root>=root_count || e.sampler!=[0;13]{return false;}
            if e.kind<=4 && (e.offset!=0 || (e.kind!=1 && e.count!=1) || (e.kind==1 && e.count>64)){return false;}
            if e.kind>=5 && (u64::from(e.register)+span(e)>1u64<<32 || heap_end(e)>1u64<<32){return false;}
            let bit=1u64<<e.root;
            if seen&bit==0 {seen|=bit;cost+=match e.kind{1=>e.count,2..=4=>2,_=>1};if cost>64{return false;}}
        }
        for previous in &entries[..i]{
            if e.kind!=11 && previous.kind!=11 && e.root==previous.root {
                if e.kind<=4 || previous.kind<=4 || e.visibility!=previous.visibility || (e.kind==8)!=(previous.kind==8){return false;}
                if e.kind!=previous.kind && u64::from(e.offset)<heap_end(previous) && u64::from(previous.offset)<heap_end(e){return false;}
            }
            if class(e.kind)==class(previous.kind) && e.space==previous.space &&
                (e.visibility==0 || previous.visibility==0 || e.visibility==previous.visibility) &&
                u64::from(e.register)<u64::from(previous.register)+span(previous) &&
                u64::from(previous.register)<u64::from(e.register)+span(e){return false;}
        }
    }
    seen==if root_count==64{u64::MAX}else{(1u64<<root_count)-1}
}

unsafe extern "C" {
    fn ql_dx12_native_recording_allocate(bytes:usize)->*mut c_void;
    fn ql_dx12_native_recording_free(memory:*mut c_void);
    fn ql_dx12_native_static_sampler_create(adapter:usize,plan:*const [u32;13],owner:*mut usize)->i32;
    fn ql_dx12_sampler_destroy(owner:usize);
}

/// Copyable registry handle; exactly one creating/live/retiring root owns it.
/// No borrowed caller storage survives construction or publication.
#[derive(Clone,Copy)]
pub struct Owned {pub address:usize,pub count:u32,pub root_count:u32}
impl Owned {
    pub const EMPTY:Self=Self{address:0,count:0,root_count:0};
    fn owners_offset(count:usize)->Option<usize>{count.checked_mul(mem::size_of::<Entry>())?.checked_add(mem::align_of::<usize>()-1).map(|n|n&!(mem::align_of::<usize>()-1))}
    pub fn copy(root_count:u32,entries:&[Entry])->Result<Self,i32>{
        if !valid(root_count,entries) || entries.is_empty() || entries.len()>u32::MAX as usize{return Err(INVALID);}
        let offset=Self::owners_offset(entries.len()).ok_or(NO_MEMORY)?;
        let bytes=entries.len().checked_mul(mem::size_of::<usize>()).and_then(|n|offset.checked_add(n)).ok_or(NO_MEMORY)?;
        let memory=unsafe{ql_dx12_native_recording_allocate(bytes)};if memory.is_null(){return Err(NO_MEMORY);}
        unsafe{core::ptr::copy_nonoverlapping(entries.as_ptr(),memory.cast::<Entry>(),entries.len());core::ptr::write_bytes(memory.cast::<u8>().add(offset),0,bytes-offset);}
        Ok(Self{address:memory as usize,count:entries.len() as u32,root_count})
    }
    pub fn entries(&self)->&[Entry]{if self.address==0{&[]}else{unsafe{slice::from_raw_parts(self.address as *const Entry,self.count as usize)}}}
    /// Application root arguments remain indexed by the original<=64 roots.
    /// This header is for setters,not a complete compiler binding definition.
    pub fn argument_plan(&self)->super::RootPlan {
        let mut plan=super::RootPlan::empty();plan.count=self.root_count;plan.root_count=self.root_count;let mut seen=0u64;
        for e in self.entries(){if e.kind==11 || seen&(1u64<<e.root)!=0{continue;}seen|=1u64<<e.root;let i=e.root as usize;
            plan.parameters[i]=super::RootParameter{kind:e.kind,register:e.register,space:e.space,words:if e.kind==1{e.count}else{0},visibility:e.visibility,offset:e.root};plan.table_parameter[i]=e.root as u8;
        }
        let mut descriptors=0;for p in &mut plan.parameters[..plan.count as usize]{if matches!(p.kind,2..=4){p.offset=2*descriptors;descriptors+=1;}}
        plan.descriptors=descriptors;let mut words=2*descriptors;for p in &mut plan.parameters[..plan.count as usize]{if p.kind==1{p.offset=words;words+=p.words;}}plan.words=words;plan
    }
    pub fn sampler_owner(&self,index:usize)->Option<usize>{if self.address==0 || self.entries().get(index)?.kind!=11{return None;}let owner=unsafe{self.owners_ptr().add(index).read()};if owner==0{None}else{Some(owner)}}
    fn owners_ptr(&self)->*mut usize{(self.address+Self::owners_offset(self.count as usize).unwrap()) as *mut usize}
    pub unsafe fn initialize_samplers(&self,adapter:usize)->i32 {
        if self.address==0{return 0;}
        for (i,e) in self.entries().iter().enumerate(){if e.kind==11 {
            let mut owner=0;let status=unsafe{ql_dx12_native_static_sampler_create(adapter,&e.sampler,&mut owner)};
            if status<0{return status;}if owner==0{return FAIL;}unsafe{self.owners_ptr().add(i).write(owner)};
        }}0
    }
    /// Root construction failure and final retirement each call this once.
    pub unsafe fn release(self){if self.address!=0 {
        for owner in unsafe{slice::from_raw_parts(self.owners_ptr(),self.count as usize)}.iter().copied(){if owner!=0{unsafe{ql_dx12_sampler_destroy(owner)};}}
        unsafe{ql_dx12_native_recording_free(self.address as *mut c_void)};
    }}
}

#[cfg(test)]
mod tests {
    use super::*;
    fn table(root:u32,register:u32)->Entry{Entry{root,kind:6,register,count:1,..Entry::default()}}
    #[test]fn hundreds_of_gapped_ranges_do_not_consume_root_words(){let entries:Vec<_>=(0..257).map(|i|table(0,3*i)).collect();assert!(valid(1,&entries));}
    #[test]fn original_root_cost_remains_64_words(){let mut entries:Vec<_>=(0..64).map(|i|table(i,i)).collect();assert!(valid(64,&entries));entries[0].kind=2;assert!(!valid(64,&entries));}
    #[test]fn missing_roots_and_non_table_repetitions_are_invalid(){assert!(!valid(2,&[table(0,0)]));let mut a=table(0,0);a.kind=2;assert!(!valid(1,&[a,table(0,1)]));}
    #[test]fn namespaces_and_visibility_preserve_register_conflicts(){let a=table(0,0);let mut b=table(1,0);assert!(!valid(2,&[a,b]));b.space=1;assert!(valid(2,&[a,b]));b.space=0;b.visibility=5;let mut v=a;v.visibility=1;assert!(valid(2,&[v,b]));}
    #[test]fn heap_aliases_cannot_mix_descriptor_types(){let a=table(0,0);let mut b=table(0,1);b.kind=5;assert!(!valid(1,&[a,b]));b.offset=1;assert!(valid(1,&[a,b]));b.kind=8;assert!(!valid(1,&[a,b]));}
    #[test]fn unbounded_ranges_keep_explicit_following_heap_offsets(){let mut a=table(0,7);a.count=u32::MAX;assert!(valid(1,&[a]));assert!(!valid(1,&[a,table(0,8)]));let mut b=table(0,0);b.space=1;assert!(valid(1,&[a,b]));}
    #[test]fn static_samplers_do_not_add_root_cost(){let mut entries:Vec<_>=(0..64).map(|i|table(i,i)).collect();for i in 0..80{entries.push(Entry{root:u32::MAX,kind:11,register:i,count:1,..Entry::default()});}assert!(valid(64,&entries));}
}
