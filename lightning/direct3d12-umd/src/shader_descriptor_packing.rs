//! Private pipeline views compact finite descriptor arrays. Source modules,
//! application coordinates and the already-instrumented bounds directory stay
//! unchanged; only actual descriptor access-chain indices are rebased.
use super::{INVALID,MAX_OUTPUT,UNSUPPORTED,NO_MEMORY};
use super::stage_io::Vec;
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct Window {pub first:u16,pub count:u16,pub bits:[u64;2]}
const _:()=assert!(core::mem::size_of::<Window>()==24);
impl Window {
    fn membership(self)->Option<[u64;2]>{
        let mut bits=self.bits;
        if bits==[0;2]&&self.count!=0{if u32::from(self.first)+u32::from(self.count)>128{return None;}for i in self.first..self.first+self.count{bits[usize::from(i/64)]|=1u64<<(i%64);}}
        if bits.iter().map(|v|v.count_ones()).sum::<u32>()!=u32::from(self.count){return None;}Some(bits)
    }
}
#[derive(Clone,Copy,Default)]
struct Array {
    variable:u32,binding:u32,target:u32,array:u32,element:u32,storage:u32,
    integer:u32,first:u32,count:u32,length_id:u32,array_id:u32,pointer_id:u32,base_id:u32,
    sparse:bool,mask:[u32;4],map_ids:[u32;13],
}
struct Output<'a>{words:&'a mut[u32],used:usize}
impl Output<'_>{
    fn push(&mut self,v:&[u32])->Option<()>{let end=self.used.checked_add(v.len())?;self.words.get_mut(self.used..end)?.copy_from_slice(v);self.used=end;Some(())}
}
fn definition(w:&[u32],id:u32,op:u32,result:usize)->Option<&[u32]>{
    let mut at=5;while at<w.len(){let n=(w[at]>>16)as usize;if n==0||n>w.len()-at{return None;}
        if w[at]&65535==op&&n>result&&w[at+result]==id{return Some(&w[at..at+n]);}at+=n;
    }None
}
fn decoration(w:&[u32],id:u32,kind:u32)->Option<u32>{
    let mut at=5;while at<w.len(){let n=(w[at]>>16)as usize;if n==0||n>w.len()-at{return None;}
        if w[at]&65535==71&&n==4&&w[at+1]==id&&w[at+2]==kind{return Some(w[at+3]);}at+=n;
    }None
}
fn nonuniform(w:&[u32],id:u32)->bool{
    let mut at=5;while at<w.len(){let n=(w[at]>>16)as usize;if n==0||n>w.len()-at{return false;}
        if w[at]&65535==71&&n==3&&w[at+1]==id&&w[at+2]==5300{return true;}at+=n;
    }false
}
#[repr(C)]
pub struct BindingRemap {pub bindings:[u32;64],pub words:[u32;64]}
#[derive(Clone,Copy)]
struct StaticLoad {result:u32,kind:u32,vector:u32,bank:usize}
fn rebind(w:&[u32],map:&BindingRemap,static_values:&[u64],output:&mut[u32],failed:&mut bool)->Option<usize>{
    if w.len()<5 || w[0]!=0x07230203 || w.len()>MAX_OUTPUT/4{return None;}
    let mut metadata=0;let mut push_struct=0;let mut constants=[0u32;64];let mut types=[0u32;64];let mut next=w[3];
    let mut at=5;
    while at<w.len(){
        let n=(w[at]>>16) as usize;let op=w[at]&65535;if n==0 || n>w.len()-at{return None;}
        if op==59 && n>=4{
            let variable=w[at+2];
            if decoration(w,variable,34)==Some(1) && decoration(w,variable,33)==Some(0){metadata=variable;}
            if w[at+3]==9{let pointer=definition(w,w[at+1],32,1)?;if pointer.len()!=4{return None;}if push_struct!=0 && push_struct!=pointer[3]{return None;}push_struct=pointer[3];}
        }
        at+=n;
    }
    // The bounds pass emits directory->base->entry reads. A static sampler's
    // entry is immutable,so publish those two-word loads as constants instead
    // of moving the old64-entry runtime directory into the sampler set.
    let mut static_pointers:Vec<(u32,u32,usize)>=Vec::new(failed);
    let mut static_loads:Vec<StaticLoad>=Vec::new(failed);let mut static_bases:Vec<(u32,usize)>=Vec::new(failed);
    at=5;
    while at<w.len(){let n=(w[at]>>16) as usize;let op=w[at]&65535;
        if matches!(op,65|66) && n==6 && metadata!=0 && w[at+3]==metadata {
            let directory=definition(w,w[at+5],43,2).filter(|v|v.len()==4&&v[3]<64)
                .map(|v|map.bindings[v[3] as usize]).filter(|b|b&0x8000_0000!=0);
            if let Some(binding)=directory {let bank=(binding&0x7fff_ffff)as usize;static_values.get(bank)?;static_pointers.push((w[at+2],1,bank))?;}
            else if let Some(&(_,bank))=static_bases.iter().find(|b|b.0==w[at+5]){static_pointers.push((w[at+2],2,bank))?;}
        }
        if op==61 && n==4 {if let Some(&(_,kind,bank))=static_pointers.iter().find(|p|p.0==w[at+3]){static_loads.push(StaticLoad{result:w[at+2],vector:w[at+1],kind,bank})?;}}
        if op==81 && n==5 && w[at+4]==0 {if let Some(v)=static_loads.iter().find(|v|v.result==w[at+3]&&v.kind==1){static_bases.push((w[at+2],v.bank))?;}}
        at+=n;
    }
    at=5;
    while at<w.len(){let n=(w[at]>>16) as usize;let op=w[at]&65535;
        if matches!(op,65|66) && n==6 && metadata!=0 && w[at+3]==metadata{
            if let Some(value)=definition(w,w[at+5],43,2){
                if value.len()!=4 || value[3]>=64{return None;}
                let old=value[3] as usize;let target=map.bindings[old];
                if target&0x8000_0000!=0{static_values.get((target&0x7fff_ffff)as usize)?;at+=n;continue;}
                if target>=64{return None;}
                if target!=old as u32 && constants[old]==0{constants[old]=next;types[old]=value[1];next=next.checked_add(1)?;}
            }
        }at+=n;
    }
    let mut out=Output{words:output,used:0};out.push(&w[..5])?;let mut declarations=false;
    at=5;
    while at<w.len(){let n=(w[at]>>16) as usize;let op=w[at]&65535;
        if op==54 && !declarations{
            for i in 0..64{if constants[i]!=0{out.push(&[0x4002b,types[i],constants[i],map.bindings[i]])?;}}
            for load in static_loads.iter() {
                let vector=definition(w,load.vector,23,1)?;if vector.len()!=4||vector[3]!=2{return None;}
                let integer=definition(w,vector[2],21,1)?;if integer.len()!=4||integer[2]!=32||integer[3]!=0{return None;}
                let value=if load.kind==1{1u64<<32}else{*static_values.get(load.bank)?};
                let low=next;let high=next.checked_add(1)?;next=next.checked_add(2)?;
                out.push(&[0x4002b,vector[2],low,value as u32])?;
                out.push(&[0x4002b,vector[2],high,(value>>32)as u32])?;
                out.push(&[0x5002c,load.vector,load.result,low,high])?;
            }
            declarations=true;
        }
        if matches!(op,65|66) && n==6 && static_pointers.iter().any(|p|p.0==w[at+2]){at+=n;continue;}
        if op==61 && n==4 && static_loads.iter().any(|p|p.result==w[at+2]){at+=n;continue;}
        if op==71 && n==4 && w[at+2]==33 && decoration(w,w[at+1],34)==Some(0){
            let old=w[at+3];if old>=256{return None;}let target=map.bindings[(old%64) as usize];
            if target&0x8000_0000!=0 {
                if old>=64 || target&0x7fff_ffff>=320 || static_values.get((target&0x7fff_ffff)as usize).is_none(){return None;}
                let variable=definition(w,w[at+1],59,2)?;let pointer=definition(w,variable[1],32,1)?;
                if variable.len()!=4 || variable[3]!=0 || pointer.len()!=4 || pointer[2]!=0 || definition(w,pointer[3],26,1)?.len()!=2{return None;}
                out.push(&w[at..at+3])?;out.push(&[target&0x7fff_ffff])?;
            }else{
                if target>=64{return None;}out.push(&w[at..at+3])?;out.push(&[target+(old/64)*64])?;
            }
            at+=n;continue;
        }
        if op==71 && n==4 && w[at+2]==34 && w[at+3]==0 {
            let old=decoration(w,w[at+1],33)?;
            if old<64 && map.bindings[old as usize]&0x8000_0000!=0 {
                out.push(&w[at..at+3])?;out.push(&[2])?;at+=n;continue;
            }
        }
        if op==72 && n==5 && push_struct!=0 && w[at+1]==push_struct && w[at+3]==35{
            let old=w[at+4];if old%4!=0 || old/4>=64{return None;}let target=map.words[(old/4) as usize];if target>=64{return None;}
            out.push(&w[at..at+4])?;out.push(&[target*4])?;at+=n;continue;
        }
        if matches!(op,65|66) && n==6 && metadata!=0 && w[at+3]==metadata{
            if let Some(value)=definition(w,w[at+5],43,2){
                if value.len()!=4 || value[3]>=64{return None;}let id=constants[value[3] as usize];
                if id!=0{out.push(&w[at..at+5])?;out.push(&[id])?;at+=n;continue;}
            }
        }
        out.push(&w[at..at+n])?;at+=n;
    }
    if !declarations || next>0x3fffff || out.used>MAX_OUTPUT/4{return None;}out.words[3]=next;Some(out.used)
}
/// Caller retains immutable compiled code and supplies a distinct scratch area.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_rebind_shader(words:*const u32,bytes:usize,map:*const BindingRemap,output:*mut u32,capacity:usize,used:*mut usize)->i32{
    if words.is_null()||map.is_null()||output.is_null()||used.is_null()||bytes%4!=0||capacity%4!=0||bytes>MAX_OUTPUT||capacity>MAX_OUTPUT{return INVALID;}
    let source=unsafe{core::slice::from_raw_parts(words,bytes/4)};let target=unsafe{core::slice::from_raw_parts_mut(output,capacity/4)};
    let mut failed=false;match rebind(source,unsafe{&*map},&[],target,&mut failed){Some(n)=>{unsafe{used.write(n*4)};0},None=>if failed{NO_MEMORY}else{UNSUPPORTED}}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_rebind_static_shader(words:*const u32,bytes:usize,map:*const BindingRemap,metadata:*const u64,count:u32,output:*mut u32,capacity:usize,used:*mut usize)->i32{
    if words.is_null()||map.is_null()||metadata.is_null()||count==0||count>320||output.is_null()||used.is_null()||bytes%4!=0||capacity%4!=0||bytes>MAX_OUTPUT||capacity>MAX_OUTPUT{return INVALID;}
    let source=unsafe{core::slice::from_raw_parts(words,bytes/4)};let target=unsafe{core::slice::from_raw_parts_mut(output,capacity/4)};
    let mut failed=false;match rebind(source,unsafe{&*map},unsafe{core::slice::from_raw_parts(metadata,count as usize)},target,&mut failed){Some(n)=>{unsafe{used.write(n*4)};0},None=>if failed{NO_MEMORY}else{UNSUPPORTED}}
}
#[repr(C)]
pub struct ArrayRemap {pub first:[u32;64],pub counts:[u32;64]}
#[derive(Clone,Copy)]
struct RebasedArray {variable:u32,binding:u32,element:u32,storage:u32,integer:u32,old_count:u32,old_count_id:u32,first:u32,count:u32,length_id:u32,array_id:u32,pointer_id:u32,first_id:u32}
#[derive(Clone,Copy)]
struct RebasedAccess {at:usize,id:u32,array:usize}
#[derive(Clone,Copy)]
struct RebasedDirectory {at:usize,raw:u32,base:u32,shift:u32,array:usize}
fn rebase_arrays(w:&[u32],map:&ArrayRemap,output:&mut[u32],failed:&mut bool)->Option<usize>{
    if w.len()<5 || w[0]!=0x07230203 || w[3]==0 || w.len()>MAX_OUTPUT/4{return None;}
    for i in 0..64{if map.counts[i]>128 || (map.counts[i]==0 && map.first[i]!=0){return None;}}
    let mut arrays:Vec<RebasedArray>=Vec::new(failed);let mut accesses:Vec<RebasedAccess>=Vec::new(failed);let mut pointers:Vec<(u32,usize)>=Vec::new(failed);let mut directories:Vec<RebasedDirectory>=Vec::new(failed);
    let mut next=w[3];let mut metadata=0;let mut annotation=None;let mut at=5;
    while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;if n==0||n>w.len()-at{return None;}
        if (19..=39).contains(&op){annotation.get_or_insert(at);}
        if op==59 && n>=4{
            let variable=w[at+2];let set=decoration(w,variable,34);let binding=decoration(w,variable,33);
            if set==Some(1) && binding==Some(0){metadata=variable;}
            if matches!(w[at+3],0|2) && set==Some(0) && binding.is_some_and(|b|(b<64 || (192..256).contains(&b)) && map.counts[(b%64)as usize]!=0){
                let binding=binding?%64;let storage=w[at+3];let pointer=definition(w,w[at+1],32,1)?;if pointer.len()!=4||pointer[2]!=storage{return None;}
                let array=definition(w,pointer[3],28,1)?;if array.len()!=4{return None;}
                if storage==0{let image=definition(w,array[2],25,1)?;if image.len()!=9||image[7]!=1{return None;}}
                else if definition(w,array[2],30,1)?.len()<3{return None;}
                let length=definition(w,array[3],43,2)?;if length.len()!=4{return None;}let integer=definition(w,length[1],21,1)?;if integer.len()!=4||integer[2]!=32||integer[3]!=0{return None;}
                let first=map.first[binding as usize];let count=map.counts[binding as usize];if length[3]==0||first.checked_add(length[3])?>count{return None;}
                if let Some(previous)=arrays.iter().find(|a|a.binding==binding){if previous.old_count!=length[3]||previous.integer!=length[1]{return None;}}
                let entry=RebasedArray{variable,binding,element:array[2],storage,integer:length[1],old_count:length[3],old_count_id:array[3],first,count,length_id:next,array_id:next.checked_add(1)?,pointer_id:next.checked_add(2)?,first_id:next.checked_add(3)?};next=next.checked_add(4)?;arrays.push(entry)?;
            }
        }at+=n;
    }
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;
        if matches!(op,65|66) && n>=5{
            if let Some(array)=arrays.iter().position(|a|a.variable==w[at+3] && a.first!=0){accesses.push(RebasedAccess{at,id:next,array})?;next=next.checked_add(1)?;}
            if n==6 && metadata!=0 && w[at+3]==metadata{
                if let Some(binding)=definition(w,w[at+5],43,2).filter(|v|v.len()==4).map(|v|v[3]){
                    if let Some(array)=arrays.iter().position(|a|a.binding==binding){pointers.push((w[at+2],array))?;}
                }
            }
        }
        if op==61 && n==4{if let Some(&(_,array))=pointers.iter().find(|p|p.0==w[at+3]){
            let a=arrays[array];let vector=definition(w,w[at+1],23,1)?;if vector.len()!=4||vector[2]!=a.integer||vector[3]!=2{return None;}
            directories.push(RebasedDirectory{at,raw:next,base:next.checked_add(1)?,shift:next.checked_add(2)?,array})?;next=next.checked_add(3)?;
        }}at+=n;
    }
    let bound=next;if bound>0x3fffff{return None;}let mut out=Output{words:output,used:0};out.push(&w[..5])?;out.words[3]=bound;
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;
        if Some(at)==annotation{
            for a in accesses.iter(){if nonuniform(w,w[a.at+2])||nonuniform(w,w[a.at+4]){out.push(&[0x30047,a.id,5300])?;}}
        }
        if op==59 && n>=4{if let Some(a)=arrays.iter().find(|a|a.variable==w[at+2]){
            out.push(&[0x4002b,a.integer,a.length_id,a.count,0x4001c,a.array_id,a.element,a.length_id,0x40020,a.pointer_id,a.storage,a.array_id,0x4002b,a.integer,a.first_id,a.first])?;
            out.push(&w[at..at+1])?;out.push(&[a.pointer_id])?;out.push(&w[at+2..at+n])?;at+=n;continue;
        }}
        if let Some(access)=accesses.iter().find(|a|a.at==at){let a=arrays[access.array];out.push(&[0x50080,a.integer,access.id,w[at+4],a.first_id])?;out.push(&w[at..at+4])?;out.push(&[access.id])?;out.push(&w[at+5..at+n])?;at+=n;continue;}
        if let Some(d)=directories.iter().find(|d|d.at==at){let a=arrays[d.array];
            out.push(&[0x4003d,w[at+1],d.raw,w[at+3],0x50051,a.integer,d.base,d.raw,0,0x50080,a.integer,d.shift,d.base,a.first_id,0x50050,w[at+1],w[at+2],d.shift,a.old_count_id])?;at+=n;continue;
        }
        out.push(&w[at..at+n])?;at+=n;
    }
    (out.used<=MAX_OUTPUT/4).then_some(out.used)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_rebase_descriptor_arrays(words:*const u32,bytes:usize,map:*const ArrayRemap,output:*mut u32,capacity:usize,used:*mut usize)->i32{
    if words.is_null()||map.is_null()||output.is_null()||used.is_null()||bytes%4!=0||capacity%4!=0||bytes>MAX_OUTPUT||capacity>MAX_OUTPUT{return INVALID;}
    let source=unsafe{core::slice::from_raw_parts(words,bytes/4)};let target=unsafe{core::slice::from_raw_parts_mut(output,capacity/4)};
    let mut failed=false;match rebase_arrays(source,unsafe{&*map},target,&mut failed){Some(n)=>{unsafe{used.write(n*4)};0},None=>if failed{NO_MEMORY}else{UNSUPPORTED}}
}

fn pack(w:&[u32],shadow:u64,windows:&[Window;256],output:&mut[u32])->Option<usize>{
    if w.len()<5||w[0]!=0x07230203||w.len()>MAX_OUTPUT/4{return None;}
    let mut arrays=[Array::default();256];let mut count=0;let mut next=w[3];let mut annotation=None;
    let mut at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;if n==0||n>w.len()-at{return None;}
        if (19..=39).contains(&op){annotation.get_or_insert(at);}
        if op==59&&n>=4&&matches!(w[at+3],0|2)&&decoration(w,w[at+2],34)==Some(0){
            let variable=w[at+2];let binding=decoration(w,variable,33)?;
            if binding<128 || (192..256).contains(&binding){
                let pointer=definition(w,w[at+1],32,1)?;if pointer.len()!=4{return None;}
                if let Some(array)=definition(w,pointer[3],28,1){
                    if array.len()!=4{return None;}let length=definition(w,array[3],43,2)?;
                    if length.len()!=4||length[3]==0||length[3]>128{return None;}
                    let target=if w[at+3]==2&&binding<64&&shadow&(1u64<<binding)!=0{binding+64}else{binding};
                    let window=windows[target as usize];let bits=window.membership()?;
                    if (length[3]<64 && (bits[1]!=0 || bits[0]>>length[3]!=0)) || (length[3]==64 && bits[1]!=0) || (length[3]>64 && length[3]<128 && bits[1]>>(length[3]-64)!=0){return None;}
                    let last=if bits[1]!=0{128-bits[1].leading_zeros()}else if bits[0]!=0{64-bits[0].leading_zeros()}else{0};
                    let sparse=window.count!=0 && last-u32::from(window.first)!=u32::from(window.count);
                    let compact=window.count!=0&&(window.first!=0||u32::from(window.count)!=length[3]);
                    if compact||target!=binding{
                        if count==256{return None;}let mut entry=Array{variable,binding,target,array:array[1],element:array[2],storage:pointer[2],integer:length[1],first:u32::from(window.first),count:if window.count==0{length[3]}else{u32::from(window.count)},sparse,mask:[bits[0]as u32,(bits[0]>>32)as u32,bits[1]as u32,(bits[1]>>32)as u32],..Array::default()};
                        if entry.first.checked_add(entry.count)?>length[3]||entry.count==0{return None;}
                        if compact{
                            let integer=definition(w,entry.integer,21,1)?;if integer.len()!=4||integer[2]!=32||integer[3]!=0{return None;}
                            entry.length_id=next;entry.array_id=next.checked_add(1)?;entry.pointer_id=next.checked_add(2)?;entry.base_id=next.checked_add(3)?;next=next.checked_add(4)?;
                            if sparse{for value in &mut entry.map_ids{*value=next;next=next.checked_add(1)?;}}
                        }
                        arrays[count]=entry;count+=1;
                    }
                }
            }
        }at+=n;
    }
    let arrays=&arrays[..count];
    let sparse_integer=arrays.iter().find(|a|a.sparse).map(|a|a.integer);
    if arrays.iter().any(|a|a.sparse && Some(a.integer)!=sparse_integer){return None;}
    let mut vector=0;let mut new_vector=false;
    if let Some(integer)=sparse_integer{
        let mut d=5;while d<w.len(){let n=(w[d]>>16)as usize;if w[d]&65535==23&&n==4&&w[d+2]==integer&&w[d+3]==4{vector=w[d+1];break;}d+=n;}
        if vector==0{vector=next;next=next.checked_add(1)?;new_vector=true;}
    }
    let access_base=next;let mut decorated=false;let mut maps=false;let mut out=Output{words:output,used:0};out.push(&w[..5])?;
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;
        if Some(at)==annotation&&!decorated{
            for a in arrays.iter().filter(|a|a.array_id!=0){let mut d=5;while d<w.len(){let dn=(w[d]>>16)as usize;
                if w[d]&65535==71&&dn>=3&&w[d+1]==a.array{out.push(&w[d..d+1])?;out.push(&[a.array_id])?;out.push(&w[d+2..d+dn])?;}d+=dn;
            }}
            let mut id=access_base;let mut d=5;while d<w.len(){let dn=(w[d]>>16)as usize;
                if matches!(w[d]&65535,65|66)&&dn>=5{
                    if let Some(a)=arrays.iter().find(|a|a.variable==w[d+3]&&(a.first!=0||a.sparse)){
                        let last=id.checked_add(if a.sparse{8}else{0})?;
                        if nonuniform(w,w[d+2])||nonuniform(w,w[d+4]){out.push(&[0x30047,last,5300])?;}
                        id=last.checked_add(1)?;
                    }
                }d+=dn;
            }decorated=true;
        }
        // These are core 32-bit operations. No lookup descriptor, private
        // memory array or optional shader feature is required for dense rank.
        if op==54&&!maps{
            if new_vector{out.push(&[0x40017,vector,sparse_integer?,4])?;}
            for a in arrays.iter().filter(|a|a.sparse){
                for (slot,value) in [(0,1),(1,5),(2,31)]{out.push(&[0x4002b,a.integer,a.map_ids[slot],value])?;}
                let mut prefix=0;
                for i in 0..4{out.push(&[0x4002b,a.integer,a.map_ids[3+i],a.mask[i],0x4002b,a.integer,a.map_ids[7+i],prefix])?;prefix+=a.mask[i].count_ones();}
                out.push(&[0x7002c,vector,a.map_ids[11],a.map_ids[3],a.map_ids[4],a.map_ids[5],a.map_ids[6],0x7002c,vector,a.map_ids[12],a.map_ids[7],a.map_ids[8],a.map_ids[9],a.map_ids[10]])?;
            }maps=true;
        }
        if op==59&&n>=4{
            if let Some(a)=arrays.iter().find(|a|a.variable==w[at+2]&&a.array_id!=0){
                out.push(&[0x4002b,a.integer,a.length_id,a.count,0x4001c,a.array_id,a.element,a.length_id,0x40020,a.pointer_id,a.storage,a.array_id,0x4002b,a.integer,a.base_id,a.first])?;
                out.push(&w[at..at+1])?;out.push(&[a.pointer_id])?;out.push(&w[at+2..at+n])?;at+=n;continue;
            }
        }
        if op==71&&n==4&&w[at+2]==33{
            if let Some(a)=arrays.iter().find(|a|a.variable==w[at+1]&&a.binding!=a.target){out.push(&w[at..at+3])?;out.push(&[a.target])?;at+=n;continue;}
        }
        if matches!(op,65|66)&&n>=5{
            if let Some(a)=arrays.iter().find(|a|a.variable==w[at+3]&&(a.first!=0||a.sparse)){
                let index=if a.sparse{
                    let id=next;let last=id.checked_add(8)?;
                    out.push(&[0x500c2,a.integer,id,w[at+4],a.map_ids[1],0x500c7,a.integer,id+1,w[at+4],a.map_ids[2],
                        0x5004d,a.integer,id+2,a.map_ids[11],id,0x5004d,a.integer,id+3,a.map_ids[12],id,
                        0x500c4,a.integer,id+4,a.map_ids[0],id+1,0x50082,a.integer,id+5,id+4,a.map_ids[0],
                        0x500c7,a.integer,id+6,id+2,id+5,0x400cd,a.integer,id+7,id+6,0x50080,a.integer,last,id+3,id+7])?;
                    last
                }else{out.push(&[0x50082,a.integer,next,w[at+4],a.base_id])?;next};
                out.push(&w[at..at+4])?;out.push(&[index])?;out.push(&w[at+5..at+n])?;
                next=index.checked_add(1)?;at+=n;continue;
            }
        }
        out.push(&w[at..at+n])?;at+=n;
    }
    if next>0x3fffff||out.used>MAX_OUTPUT/4{return None;}out.words[3]=next;Some(out.used)
}
/// Internal caller supplies immutable owned code and a disjoint scratch buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_pack_descriptor_arrays(words:*const u32,bytes:usize,shadow:u64,windows:*const Window,output:*mut u32,capacity:usize,used:*mut usize)->i32{
    if words.is_null()||windows.is_null()||output.is_null()||used.is_null()||bytes%4!=0||capacity%4!=0||bytes>MAX_OUTPUT||capacity>MAX_OUTPUT{return INVALID;}
    let source=unsafe{core::slice::from_raw_parts(words,bytes/4)};let windows=unsafe{&*windows.cast::<[Window;256]>()};let target=unsafe{core::slice::from_raw_parts_mut(output,capacity/4)};
    match pack(source,shadow,windows,target){Some(n)=>{unsafe{used.write(n*4)};0},None=>UNSUPPORTED}
}
