//! Stage-local physical bindings retain exact origins in the full logical root.
use super::{RootParameter,RootPlan,wide_roots};
use core::{ffi::c_void,mem,slice};
use crate::shader_native_contract::{NativeDeclaredRange,NativeDeclaredSrv};
const INVALID:i32=0x8007_0057u32 as i32;
const NO_MEMORY:i32=0x8007_000Eu32 as i32;
const UNSUPPORTED:i32=0x8000_4002u32 as i32;

#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
#[repr(C)]
pub struct Origin {pub entry:u32,pub element:u32,pub binding:u32,pub first:u32,pub count:u32}

/// Construction-only maps from each compiled stage's physical interface into
/// the pipeline interface. UINT_MAX marks slots absent from that source stage.
#[repr(C)]
#[derive(Clone,Copy)]
pub struct StageRemap {pub bindings:[u32;64],pub words:[u32;64]}
const _:()=assert!(mem::size_of::<StageRemap>()==512);
impl StageRemap {
    const EMPTY:Self=Self{bindings:[u32::MAX;64],words:[u32::MAX;64]};
    pub fn mask(&self,source:u64)->Result<u64,i32>{
        let mut result=0;
        for i in 0..64{if source&(1u64<<i)!=0{let target=self.bindings[i];if target&STATIC_BANK_MARKER!=0 && target&!STATIC_BANK_MARKER<(STATIC_BANK_CAPACITY as u32){continue;}if target>=64{return Err(INVALID);}result|=1u64<<target;}}
        Ok(result)
    }
}
#[repr(C)]
#[derive(Clone,Copy)]
pub struct StageArrayRemap {pub first:[u32;64],pub counts:[u32;64]}
impl StageArrayRemap {pub const EMPTY:Self=Self{first:[0;64],counts:[0;64]};}
const _:()=assert!(mem::size_of::<StageArrayRemap>()==512);
pub const STATIC_BANK_MARKER:u32=0x8000_0000;
pub const STATIC_BANK_CAPACITY:usize=5*64;
#[derive(Clone,Copy,Default)]
pub struct StaticSampler {pub entry:u32,pub stages:u32}
#[derive(Clone,Copy,Default)]
struct BindingSource {stage:usize,binding:u32}
#[derive(Clone,Copy)]
pub struct Union {pub plan:RootPlan,pub maps:[StageRemap;5],pub arrays:[StageArrayRemap;5],sources:[BindingSource;64],pub samplers:[StaticSampler;STATIC_BANK_CAPACITY],pub sampler_count:u32}
fn equivalent(a:&Owned,ai:u32,b:&Owned,bi:u32)->bool {
    let x=a.plan.parameters[ai as usize];let y=b.plan.parameters[bi as usize];
    if (x.kind,x.register,x.space,x.words,a.plan.range_counts[ai as usize],a.plan.static_samplers[ai as usize])
        !=(y.kind,y.register,y.space,y.words,b.plan.range_counts[bi as usize],b.plan.static_samplers[bi as usize]){return false;}
    let origins=|o:Origin|(o.entry,o.element,o.first,o.count);
    a.origins().iter().copied().filter(|o|o.binding==ai).map(origins)
        .eq(b.origins().iter().copied().filter(|o|o.binding==bi).map(origins))
}
impl Union {
    /// No Vulkan work or allocation: input projections remain pinned by the
    /// source shader construction leases. Distinct origins never alias.
    pub fn build(stages:&[Owned;5])->Result<Self,i32>{Self::build_inner(stages,None)}
    pub fn build_shared_images(stages:&[Owned;5],shapes:&[[u16;64];5])->Result<Self,i32>{Self::build_inner(stages,Some(shapes))}
    fn build_inner(stages:&[Owned;5],shapes:Option<&[[u16;64];5]>)->Result<Self,i32>{
        let mut out=Self{plan:RootPlan::empty(),maps:[StageRemap::EMPTY;5],arrays:[StageArrayRemap::EMPTY;5],sources:[BindingSource::default();64],samplers:[StaticSampler::default();STATIC_BANK_CAPACITY],sampler_count:0};
        let mut constant_keys=[(u32::MAX,u32::MAX);64];let mut constant_words=0usize;
        // The ordinary ABI remains in place when it fits. A separate immutable
        // set carries static samplers when a graphics union exceeds that frame.
        let bank=stages.iter().map(|s|s.plan.count as usize).sum::<usize>()>64;
        for statics in [false,true]{for (stage,source) in stages.iter().enumerate(){
            for binding in 0..source.plan.count {
                let p=source.plan.parameters[binding as usize];if (p.kind==11)!=statics{continue;}
                if statics && bank {
                    let mut origins=source.origins().iter().filter(|o|o.binding==binding);
                    let origin=origins.next().ok_or(INVALID)?;
                    if origins.next().is_some() || origin.first!=0 || origin.count!=1{return Err(INVALID);}
                    let target=if let Some(i)=out.samplers[..out.sampler_count as usize].iter().position(|s|s.entry==origin.entry){i}else{
                        let i=out.sampler_count as usize;if i==STATIC_BANK_CAPACITY{return Err(UNSUPPORTED);}
                        out.samplers[i]=StaticSampler{entry:origin.entry,stages:0};out.sampler_count+=1;i
                    };
                    out.samplers[target].stages|=1<<stage;
                    out.maps[stage].bindings[binding as usize]=STATIC_BANK_MARKER|target as u32;
                    continue;
                }
                let found=if p.kind==1{(0..out.plan.count).find(|&i|out.plan.parameters[i as usize].kind==1)}else{(0..out.plan.count).find(|&i|{let old=out.sources[i as usize];equivalent(&stages[old.stage],old.binding,source,binding)})};
                let shared=if found.is_none() && matches!(p.kind,9|12){shapes.and_then(|shapes|{
                    // Constant-buffer arrays use one uniform descriptor type;
                    // each stage retains its own block layout and byte bounds.
                    let shape=if p.kind==12{0x4000}else{shapes[stage][binding as usize]};if shape==0{return None;}
                    (0..out.plan.count).find(|&i|{let old=out.sources[i as usize];out.plan.parameters[i as usize].kind==p.kind && (p.kind==12 || shapes[old.stage][old.binding as usize]==shape) && !out.maps[stage].bindings.contains(&i) && u32::from(out.plan.range_counts[i as usize])+u32::from(source.plan.range_counts[binding as usize])<=128})
                })}else{None};
                let target=if let Some(target)=found{target}else if let Some(target)=shared{
                    out.arrays[stage].first[target as usize]=u32::from(out.plan.range_counts[target as usize]);
                    out.plan.range_counts[target as usize]+=source.plan.range_counts[binding as usize];target
                }else{
                    if out.plan.count==64{return Err(UNSUPPORTED);}
                    let target=out.plan.count;out.plan.count+=1;out.sources[target as usize]=BindingSource{stage,binding};
                    out.plan.parameters[target as usize]=p;out.plan.table_parameter[target as usize]=target as u8;
                    out.plan.range_counts[target as usize]=source.plan.range_counts[binding as usize];
                    out.plan.static_samplers[target as usize]=source.plan.static_samplers[binding as usize];
                    if !statics{out.plan.root_count=out.plan.count;}target
                };
                out.maps[stage].bindings[binding as usize]=target;
                if p.kind==1{for origin in source.origins().iter().filter(|o|o.binding==binding){for word in 0..origin.count{
                    let key=(origin.entry,origin.element.checked_add(word).ok_or(INVALID)?);
                    let destination=if let Some(i)=constant_keys[..constant_words].iter().position(|old|*old==key){i}else{if constant_words==64{return Err(UNSUPPORTED);}let i=constant_words;constant_keys[i]=key;constant_words+=1;i};
                    let index=p.offset.checked_add(origin.first).and_then(|n|n.checked_add(word)).filter(|n|*n<64).ok_or(INVALID)?;
                    out.maps[stage].words[index as usize]=destination as u32;
                }}}

            }
        }}
        if shapes.is_some(){for stage in 0..5{for binding in 0..stages[stage].plan.count as usize{
            let target=out.maps[stage].bindings[binding];if target<64 && matches!(stages[stage].plan.parameters[binding].kind,9|12){
                let count=u32::from(out.plan.range_counts[target as usize]);if count!=u32::from(stages[stage].plan.range_counts[binding]) || out.arrays[stage].first[target as usize]!=0{out.arrays[stage].counts[target as usize]=count;}
            }
        }}}
        let mut descriptors=0;
        for p in &mut out.plan.parameters[..out.plan.count as usize]{if matches!(p.kind,2..=4|6|7){p.offset=descriptors*2;descriptors+=1;}}
        out.plan.descriptors=descriptors;let base=descriptors*2;let words=base.checked_add(constant_words as u32).ok_or(UNSUPPORTED)?;
        for (i,p) in out.plan.parameters[..out.plan.count as usize].iter_mut().enumerate(){
            if p.kind==1{p.offset=base;p.words=constant_words as u32;}
            else if !matches!(p.kind,2..=4|6|7){p.offset=i as u32;}
        }
        if words>64 || descriptors>32{return Err(UNSUPPORTED);}out.plan.words=words;
        for (stage,source) in stages.iter().enumerate(){for i in 0..source.plan.count as usize{
            let p=source.plan.parameters[i];let size=if p.kind==1{p.words}else if matches!(p.kind,2..=4|6|7){2}else{0};
            if out.maps[stage].bindings[i]&STATIC_BANK_MARKER!=0{continue;}
            let target=out.plan.parameters[out.maps[stage].bindings[i] as usize];
            for word in 0..size{let index=(p.offset+word)as usize;if p.kind==1{let relative=out.maps[stage].words[index];if relative>=constant_words as u32{return Err(INVALID);}out.maps[stage].words[index]=base+relative;}else{out.maps[stage].words[index]=target.offset+word;}}
        }}
        // Source plans already passed logical register/visibility validation.
        // This physical union can contain stage-local aliases of the same
        // logical range; its distinct origin maps are the binding authority.
        Ok(out)
    }
    pub fn freeze(&self,stages:&[Owned;5])->Result<Owned,i32>{
        let count=stages.iter().try_fold(0usize,|n,stage|n.checked_add(stage.origins().len())).ok_or(NO_MEMORY)?;
        if count>u32::MAX as usize{return Err(NO_MEMORY);}
        if count==0{return Ok(Owned{plan:self.plan,..Owned::EMPTY});}
        let bytes=count.checked_mul(mem::size_of::<Origin>()).ok_or(NO_MEMORY)?;
        let memory=unsafe{ql_dx12_native_recording_allocate(bytes)}.cast::<Origin>();if memory.is_null(){return Err(NO_MEMORY);}
        let mut at=0;
        for (stage,source) in stages.iter().enumerate(){for origin in source.origins(){
            let binding=self.maps[stage].bindings[origin.binding as usize];if binding>=64{continue;}
            let first=if source.plan.parameters[origin.binding as usize].kind==1{
                let source_offset=source.plan.parameters[origin.binding as usize].offset+origin.first;if source_offset>=64{unsafe{ql_dx12_native_recording_free(memory.cast())};return Err(INVALID);}let target=self.maps[stage].words[source_offset as usize];
                if target<self.plan.parameters[binding as usize].offset || (0..origin.count).any(|word|source_offset+word>=64 || self.maps[stage].words[(source_offset+word)as usize]!=target+word){unsafe{ql_dx12_native_recording_free(memory.cast())};return Err(INVALID);}
                target-self.plan.parameters[binding as usize].offset
            }else{origin.first+self.arrays[stage].first[binding as usize]};
            let mapped=Origin{binding,first,..*origin};
            if unsafe{slice::from_raw_parts(memory,at)}.contains(&mapped){continue;}
            unsafe{memory.add(at).write(mapped)};at+=1;
        }}
        Ok(Owned{plan:self.plan,address:memory as usize,origins_offset:0,count:at as u32,mapped:false})
    }
}
fn stage_visibility(stage:u32)->Option<u32>{match stage{0=>Some(1),1=>Some(5),2=>Some(0),3=>Some(4),4=>Some(2),5=>Some(3),_=>None}}
fn visible(visibility:u32,stage:u32)->bool{visibility==0 || (stage!=0 && visibility==stage)}

/// Pure projection policy. Scratch belongs to the caller; no partial plan is
/// published on error. The D3D root-word budget was checked on the full root.
pub fn project(roots:u32,entries:&[wide_roots::Entry],stage:u32,order:&mut[u32],origins:&mut[Origin])->Result<(RootPlan,usize),i32>{
    project_visible(roots,entries,Some(stage_visibility(stage).ok_or(INVALID)?),order,origins,None,None)
}
/// One interface for all graphics stages. Visibility remains attached to each
/// physical binding, so equal registers in different stages cannot alias.
pub fn project_graphics(roots:u32,entries:&[wide_roots::Entry],order:&mut[u32],origins:&mut[Origin])->Result<(RootPlan,usize),i32>{
    project_visible(roots,entries,None,order,origins,None,None)
}
pub fn project_declared(roots:u32,entries:&[wide_roots::Entry],stage:u32,ranges:&[NativeDeclaredRange],order:&mut[u32],origins:&mut[Origin])->Result<(RootPlan,usize),i32>{
    if ranges.iter().any(|r|!(2..=5).contains(&r.resource_class) || r.last<r.first){return Err(INVALID);}
    project_visible(roots,entries,Some(stage_visibility(stage).ok_or(INVALID)?),order,origins,Some(ranges),None)
}
fn resource_class(kind:u32)->u32{match kind{3|6|9=>3,4|7|13=>4,8|11|10=>5,_=>2}}
/// Union overlapping/adjacent declaration intervals while retaining original
/// root-entry indexes. No token interpretation or instruction grammar lives here.
fn next_interval(e:&wide_roots::Entry,from:u64,end:u64,ranges:&[NativeDeclaredRange])->Option<(u64,u64)>{
    let matches=|r:&&NativeDeclaredRange|r.resource_class==resource_class(e.kind) && r.space==e.space;
    let start=ranges.iter().filter(matches).filter_map(|r|{let start=from.max(u64::from(r.first));(start<end && start<=u64::from(r.last)).then_some(start)}).min()?;
    let mut finish=start;
    loop{let next=ranges.iter().filter(matches).filter(|r|u64::from(r.first)<=finish && u64::from(r.last)>=start).map(|r|(u64::from(r.last)+1).min(end)).max().unwrap_or(finish);if next==finish{return Some((start,finish));}finish=next;}
}
fn covers_declarations(entries:&[wide_roots::Entry],stage:u32,ranges:&[NativeDeclaredRange])->bool{
    let Some(stage)=stage_visibility(stage)else{return false;};
    ranges.iter().all(|r|{
        let mut at=u64::from(r.first);let end=if r.last==u32::MAX{at+1}else{u64::from(r.last)+1};
        while at<end{
            let next=entries.iter().filter(|e|visible(e.visibility,stage) && resource_class(e.kind)==r.resource_class && e.space==r.space)
                .filter_map(|e|{let count=if matches!(e.kind,5..=8){if e.count==u32::MAX{(1u64<<32)-u64::from(e.register)}else{u64::from(e.count)}}else{1};
                    let start=u64::from(e.register);let finish=start+count;(start<=at && at<finish).then_some(finish.min(end))}).max().unwrap_or(at);
            if next==at{return false;}at=next;
        }true
    })
}
#[derive(Clone,Copy)]
struct SrvPacking<'a>{ranges:&'a[NativeDeclaredSrv],restored:bool}
impl SrvPacking<'_>{
    fn span(self,e:&wide_roots::Entry,start:u64,end:u64)->Option<u32>{
        let mut at=start;let mut kind=0;
        while at<end{
            let r=self.ranges.iter().filter(|r|r.range.resource_class==3 && r.range.space==e.space && u64::from(r.range.first)<=at && u64::from(r.range.last)>=at).max_by_key(|r|r.range.last)?;
            if r.kind==0 || (kind!=0 && kind!=r.kind){return None;}kind=r.kind;at=(u64::from(r.range.last)+1).min(end);
        }
        (kind!=0).then_some(kind)
    }
    fn gap(self,e:&wide_roots::Entry,start:u64,end:u64)->bool{
        !self.restored || self.ranges.iter().any(|r|r.range.resource_class==3 && r.range.space==e.space && u64::from(r.range.first)<=start && u64::from(r.range.last)+1>=end)
    }
}
fn project_visible(roots:u32,entries:&[wide_roots::Entry],stage:Option<u32>,order:&mut[u32],origins:&mut[Origin],ranges:Option<&[NativeDeclaredRange]>,packing:Option<SrvPacking<'_>>)->Result<(RootPlan,usize),i32>{
    if entries.len()>u32::MAX as usize || !wide_roots::valid(roots,entries) || order.len()<entries.len(){return Err(INVALID);}
    let mut active=0;
    for (i,e) in entries.iter().enumerate(){if stage.is_none_or(|stage|visible(e.visibility,stage)){order[active]=i as u32;active+=1;}}
    order[..active].sort_unstable_by_key(|&i|{let e=&entries[i as usize];(e.kind,e.space,if stage.is_none(){e.visibility}else{0},e.register,e.root)});
    let mut plan=RootPlan::empty();let mut used=0;let mut srv_kinds=[0;64];
    for &index in &order[..active]{
        let e=&entries[index as usize];let visibility=if stage.is_none(){e.visibility}else{0};
        if ranges.is_none() && matches!(e.kind,5..=8) && e.count==u32::MAX{return Err(UNSUPPORTED);}
        let limit=match e.kind{5=>14,6=>128,8=>16,_=>1};
        let mut element=0u64;
        let length=if matches!(e.kind,5..=8){if e.count==u32::MAX{(1u64<<32)-u64::from(e.register)}else{u64::from(e.count)}}else{1};
        while element<length {
            let from=u64::from(e.register)+element;let end=u64::from(e.register)+length;
            // UAV declaration boundaries determine whether one scalar view or
            // one writable descriptor array is required. Adjacent scalar UAVs
            // may have distinct formats/counters and must not become an array.
            let uav_decl=if e.kind==7{ranges.and_then(|ranges|ranges.iter().filter(|r|r.resource_class==4&&r.space==e.space&&u64::from(r.last)>=from&&u64::from(r.first)<end).min_by_key(|r|r.first))}else{None};
            let Some((start,finish))=(if let Some(r)=uav_decl{Some((from.max(u64::from(r.first)),end.min(u64::from(r.last)+1)))}else{ranges.map_or(Some((from,end)),|ranges|next_interval(e,from,end,ranges))})else{break;};
            let writable_array=uav_decl.is_some_and(|r|r.first<r.last);
            let projected=if writable_array{13}else{match e.kind{5=>12,6=>9,8=>10,k=>k}};
            let limit=if writable_array{128}else{limit};
            element=start-u64::from(e.register);let available=finish-start;
            let register=u32::try_from(start).map_err(|_|INVALID)?;
            let merge=(matches!(e.kind,5|6|8)||writable_array) && plan.count!=0 && {
                let last=plan.count as usize-1;let p=&plan.parameters[last];let previous_end=u64::from(p.register)+u64::from(plan.range_counts[last]);
                let gap=if start>previous_end && start-u64::from(p.register)<u64::from(limit){
                    let count=available.min(u64::from(limit)-(start-u64::from(p.register)));
                    if e.kind==6 && srv_kinds[last]!=0{
                        packing.is_some_and(|packing|packing.span(e,start,start+count)==Some(srv_kinds[last])&&packing.gap(e,u64::from(p.register),start+count))
                    }else if e.kind==5{
                        ranges.is_some() && (packing.is_none_or(|p|!p.restored) || ranges.is_some_and(|ranges|ranges.iter().any(|r|r.resource_class==2 && r.space==e.space && u64::from(r.first)<=u64::from(p.register) && u64::from(r.last)+1>=start+count)))
                    }else{false}
                }else{false};
                p.kind==projected && uav_decl.is_none_or(|r|p.register>=r.first) && p.space==e.space && p.visibility==visibility &&
                    ((previous_end==start && u32::from(plan.range_counts[last])<limit)||gap)
            };
            let binding=if merge{plan.count as usize-1}else{
                if plan.count==64{return Err(UNSUPPORTED);}
                let binding=plan.count as usize;plan.count+=1;
                plan.parameters[binding]=RootParameter{kind:projected,register,space:e.space,words:if e.kind==1{e.count}else{0},visibility,offset:binding as u32};
                plan.table_parameter[binding]=binding as u8;
                if e.kind==11{plan.static_samplers[binding]=e.sampler;}else{plan.root_count=plan.count;}
                binding
            };
            let first=if merge{register-plan.parameters[binding].register}else{0};
            let count=if matches!(e.kind,5|6|8)||writable_array{available.min(u64::from(limit-first)) as u32}else{1};
            let kind=if e.kind==6{packing.and_then(|packing|packing.span(e,start,start+u64::from(count))).unwrap_or(0)}else{0};
            srv_kinds[binding]=if !merge || srv_kinds[binding]==kind{kind}else{0};
            if matches!(e.kind,5|6|8)||writable_array{plan.range_counts[binding]=(first+count) as u16;}
            if used==origins.len(){return Err(NO_MEMORY);}
            origins[used]=Origin{entry:index,element:element as u32,binding:binding as u32,first,count:if e.kind==1{e.count}else{count}};used+=1;
            element+=u64::from(count);
        }
    }
    let mut descriptors=0;
    for p in &mut plan.parameters[..plan.count as usize]{if matches!(p.kind,2..=4|7){p.offset=2*descriptors;descriptors+=1;}}
    plan.descriptors=descriptors;let mut words=2*descriptors;
    for p in &mut plan.parameters[..plan.count as usize]{if p.kind==1{p.offset=words;words=words.checked_add(p.words).ok_or(UNSUPPORTED)?;}}
    plan.words=words;
    if !plan.valid(){return Err(UNSUPPORTED);}
    Ok((plan,used))
}


#[derive(Clone,Copy)]
pub enum Projection<'a>{Live{origins:&'a[Origin],entries:&'a[wide_roots::Entry]},Encoded(&'a[u8])}
impl Projection<'_>{
    pub const RECORD_BYTES:usize=100;
    pub fn len(self)->usize{match self{Self::Live{origins,..}=>origins.len(),Self::Encoded(bytes)=>bytes.len()/Self::RECORD_BYTES}}
    pub fn record(self,index:usize)->Result<(Origin,wide_roots::Entry),i32>{match self{
        Self::Live{origins,entries}=>{let o=*origins.get(index).ok_or(INVALID)?;Ok((o,*entries.get(o.entry as usize).ok_or(INVALID)?))},
        Self::Encoded(bytes)=>{let start=index.checked_mul(Self::RECORD_BYTES).ok_or(INVALID)?;let b=bytes.get(start..start+Self::RECORD_BYTES).ok_or(INVALID)?;let word=|i:usize|u32::from_le_bytes(b[i*4..i*4+4].try_into().unwrap());let o=Origin{entry:word(0),element:word(1),binding:word(2),first:word(3),count:word(4)};let mut e=wide_roots::Entry{root:word(5),kind:word(6),register:word(7),space:word(8),count:word(9),offset:word(10),visibility:word(11),..wide_roots::Entry::default()};for j in 0..13{e.sampler[j]=word(12+j);}Ok((o,e))}
    }}
    pub fn encode(self,output:&mut[u8])->Result<(),i32>{for i in 0..self.len(){let(o,e)=self.record(i)?;let record=output.get_mut(i*Self::RECORD_BYTES..(i+1)*Self::RECORD_BYTES).ok_or(INVALID)?;for(j,v)in[o.entry,o.element,o.binding,o.first,o.count,e.root,e.kind,e.register,e.space,e.count,e.offset,e.visibility].into_iter().chain(e.sampler).enumerate(){record[j*4..j*4+4].copy_from_slice(&v.to_le_bytes());}}Ok(())}
}

fn project_mapped(roots:u32,entries:&[wide_roots::Entry],stage:u32,ranges:&[NativeDeclaredRange],types:&[NativeDeclaredSrv],order:&mut[u32],origins:&mut[Origin])->Result<(RootPlan,usize),i32>{
    let stage=stage_visibility(stage).ok_or(INVALID)?;if !wide_roots::valid(roots,entries) || order.len()<entries.len(){return Err(INVALID);}
    let mut active=0;for(i,e)in entries.iter().enumerate(){if visible(e.visibility,stage){order[active]=i as u32;active+=1;}}
    order[..active].sort_unstable_by_key(|&i|{let e=entries[i as usize];(e.kind,e.space,e.register,e.root)});
    let mut plan=RootPlan::empty();let mut keys=[0u32;64];let mut used=0;
    for &index in &order[..active]{let e=entries[index as usize];let table=matches!(e.kind,5..=8);let length=if table{if e.count==u32::MAX{(1u64<<32)-u64::from(e.register)}else{u64::from(e.count)}}else{1};let end=u64::from(e.register)+length;let mut from=u64::from(e.register);
        while let Some((start,mut finish))=next_interval(&e,from,end,ranges){
            let key=if matches!(e.kind,3|6){let r=types.iter().find(|r|r.range.space==e.space && u64::from(r.range.first)<=start && u64::from(r.range.last)>=start).ok_or(UNSUPPORTED)?;finish=finish.min(u64::from(r.range.last)+1);r.kind}else{0};
            let kind=match e.kind{2|5=>12,3|6=>9,8=>10,7=>13,k=>k};let limit=match kind{1=>64,9|13=>128,12=>14,10=>16,_=>1};
            let binding=if matches!(kind,1|9|10|12){(0..plan.count as usize).find(|&i|plan.parameters[i].kind==kind && keys[i]==key && (if kind==1{plan.parameters[i].words}else{u32::from(plan.range_counts[i])})<limit)}else{None};
            let binding=match binding{Some(i)=>i,None=>{if plan.count==64{return Err(UNSUPPORTED);}let i=plan.count as usize;plan.count+=1;plan.parameters[i]=RootParameter{kind,register:(i as u32)*128,space:0,words:0,visibility:0,offset:i as u32};plan.table_parameter[i]=i as u8;keys[i]=key;if kind==11{plan.static_samplers[i]=e.sampler;}else{plan.root_count=plan.count;}i}};
            let array=matches!(kind,9|10|12|13);let first=if kind==1{plan.parameters[binding].words}else if array{u32::from(plan.range_counts[binding])}else{0};let count=if kind==1{e.count}else if table{(finish-start).min(u64::from(limit-first)) as u32}else{1};if count==0{return Err(UNSUPPORTED);}
            if kind==1{plan.parameters[binding].words=first.checked_add(count).filter(|n|*n<=64).ok_or(UNSUPPORTED)?;}else if array{plan.range_counts[binding]=(first+count)as u16;}
            let o=Origin{entry:index,element:(start-u64::from(e.register))as u32,binding:binding as u32,first,count:if e.kind==1{e.count}else{count}};
            if used>0 && origins[used-1].entry==o.entry && origins[used-1].binding==o.binding && origins[used-1].element+origins[used-1].count==o.element && origins[used-1].first+origins[used-1].count==o.first{origins[used-1].count+=o.count;}else{if used==origins.len(){return Err(NO_MEMORY);}origins[used]=o;used+=1;}
            from=start+u64::from(count);if from>=end{break;}
        }
    }
    let mut descriptors=0;for p in &mut plan.parameters[..plan.count as usize]{if matches!(p.kind,2..=4|6|7){p.offset=descriptors*2;descriptors+=1;}}plan.descriptors=descriptors;let mut words=descriptors*2;for p in &mut plan.parameters[..plan.count as usize]{if p.kind==1{p.offset=words;words=words.checked_add(p.words).ok_or(UNSUPPORTED)?;}}plan.words=words;
    if !plan.valid(){return Err(UNSUPPORTED);}Ok((plan,used))
}

unsafe extern "C" {
    fn ql_dx12_native_recording_allocate(bytes:usize)->*mut c_void;
    fn ql_dx12_native_recording_free(memory:*mut c_void);
    fn ql_dx12_shader_native_declared_ranges(request:usize,capacity:u32,output:*mut NativeDeclaredRange,count:*mut u32)->i32;
    fn ql_dx12_shader_native_srv_types(request:usize,capacity:u32,output:*mut NativeDeclaredSrv,count:*mut u32)->i32;
}
/// Unique shader-owned allocation. Copyable only as an internal registry handle;
/// release requires the caller to own its creating/live/retiring shader.
#[derive(Clone,Copy)]
pub struct Owned {pub plan:RootPlan,address:usize,origins_offset:usize,count:u32,pub mapped:bool}
impl Owned {
    pub const EMPTY:Self=Self{plan:RootPlan::empty(),address:0,origins_offset:0,count:0,mapped:false};
    pub fn build(root:&wide_roots::Owned,stage:u32)->Result<Self,i32>{if root.entries().iter().any(|e|e.kind==7){return Err(UNSUPPORTED);}Self::build_with_ranges(root,stage,None,None)}
    pub fn build_active(root:&wide_roots::Owned,stage:u32,request:usize,restored:Option<&RootPlan>)->Result<Self,i32>{
        if let Some(plan)=restored {
            let mut ranges=[NativeDeclaredRange::default();64];
            for (i,p) in plan.parameters[..plan.count as usize].iter().enumerate(){
                let count=if matches!(p.kind,9|10|12|13){u32::from(plan.range_counts[i])}else{1};
                ranges[i]=NativeDeclaredRange{resource_class:match p.kind{9=>3,10=>5,_=>resource_class(p.kind)},space:p.space,first:p.register,last:p.register.checked_add(count.checked_sub(1).ok_or(INVALID)?).ok_or(INVALID)?};
            }
            let mut buffers=[NativeDeclaredSrv::default();64];let mut count=0;
            for (i,p) in plan.parameters[..plan.count as usize].iter().enumerate(){if p.kind==9 && plan.range_counts[i]>1{buffers[count]=NativeDeclaredSrv{range:ranges[i],kind:1};count+=1;}}
            return Self::build_with_ranges(root,stage,Some(&ranges[..plan.count as usize]),Some(SrvPacking{ranges:&buffers[..count],restored:true}));
        }
        let mut count=0;let status=unsafe{ql_dx12_shader_native_declared_ranges(request,0,core::ptr::null_mut(),&mut count)};
        if status<0{return Err(status);}
        if count==0{return Self::build_with_ranges(root,stage,Some(&[]),None);}
        let bytes=(count as usize).checked_mul(mem::size_of::<NativeDeclaredRange>()).ok_or(NO_MEMORY)?;
        let memory=unsafe{ql_dx12_native_recording_allocate(bytes)}.cast::<NativeDeclaredRange>();if memory.is_null(){return Err(NO_MEMORY);}
        let mut written=0;let status=unsafe{ql_dx12_shader_native_declared_ranges(request,count,memory,&mut written)};
        let result=if status<0{Err(status)}else if written!=count{Err(INVALID)}else if !covers_declarations(root.entries(),stage,unsafe{slice::from_raw_parts(memory,count as usize)}){Err(UNSUPPORTED)}else{
            let mut buffer_count=0;let status=unsafe{ql_dx12_shader_native_srv_types(request,0,core::ptr::null_mut(),&mut buffer_count)};
            if status<0{Err(status)}else if buffer_count==0{Self::build_declared(root,stage,request,unsafe{slice::from_raw_parts(memory,count as usize)},&[])}else{
                let bytes=(buffer_count as usize).checked_mul(mem::size_of::<NativeDeclaredSrv>()).ok_or(NO_MEMORY);
                match bytes{
                    Err(status)=>Err(status),
                    Ok(bytes)=>{let buffers=unsafe{ql_dx12_native_recording_allocate(bytes)}.cast::<NativeDeclaredSrv>();
                        if buffers.is_null(){Err(NO_MEMORY)}else{let mut written=0;let status=unsafe{ql_dx12_shader_native_srv_types(request,buffer_count,buffers,&mut written)};
                            let result=if status<0{Err(status)}else if written!=buffer_count{Err(INVALID)}else{Self::build_declared(root,stage,request,unsafe{slice::from_raw_parts(memory,count as usize)},unsafe{slice::from_raw_parts(buffers,buffer_count as usize)})};
                            unsafe{ql_dx12_native_recording_free(buffers.cast())};result
                        }
                    }
                }
            }
        };
        unsafe{ql_dx12_native_recording_free(memory.cast())};result
    }
    pub fn maps_request(request:usize)->bool{
        if request==0{return false;}let request=unsafe{&*(request as *const crate::shader_native_contract::NativeRequest)};
        request.token_count!=0 && !request.tokens.is_null() && unsafe{*request.tokens}&0xff==0x51
    }
    fn build_declared(root:&wide_roots::Owned,stage:u32,request:usize,ranges:&[NativeDeclaredRange],types:&[NativeDeclaredSrv])->Result<Self,i32>{
        let packing=Some(SrvPacking{ranges:types,restored:false});let ordinary=Self::build_with_ranges(root,stage,Some(ranges),packing);
        if Self::maps_request(request) && (ordinary.as_ref().is_ok_and(|p|p.plan.count>12) || matches!(ordinary,Err(UNSUPPORTED))){
            if let Ok(projection)=ordinary{unsafe{projection.release()};}Self::build_projection(root,stage,Some(ranges),packing,true)
        }else{ordinary}
    }
    fn build_with_ranges(root:&wide_roots::Owned,stage:u32,ranges:Option<&[NativeDeclaredRange]>,packing:Option<SrvPacking<'_>>)->Result<Self,i32>{
        Self::build_projection(root,stage,ranges,packing,false)
    }
    fn build_projection(root:&wide_roots::Owned,stage:u32,ranges:Option<&[NativeDeclaredRange]>,packing:Option<SrvPacking<'_>>,mapped:bool)->Result<Self,i32>{
        let entries=root.entries();let count=entries.len();
        let offset=count.checked_mul(mem::size_of::<u32>()).ok_or(NO_MEMORY)?;
        let capacity=count.checked_add(ranges.map_or(0,|r|r.len().saturating_mul(2))).and_then(|n|n.checked_add(64)).ok_or(NO_MEMORY)?;
        let bytes=capacity.checked_mul(mem::size_of::<Origin>()).and_then(|n|offset.checked_add(n)).ok_or(NO_MEMORY)?;
        let memory=unsafe{ql_dx12_native_recording_allocate(bytes)};if memory.is_null(){return Err(NO_MEMORY);}
        unsafe{core::ptr::write_bytes(memory.cast::<u8>(),0,bytes)};
        let result=unsafe{
            let order=slice::from_raw_parts_mut(memory.cast::<u32>(),count);let origins=slice::from_raw_parts_mut(memory.cast::<u8>().add(offset).cast::<Origin>(),capacity);
            if mapped{project_mapped(root.root_count,entries,stage,ranges.ok_or(INVALID)?,packing.ok_or(INVALID)?.ranges,order,origins)}else if let Some(ranges)=ranges{match stage_visibility(stage){Some(stage)=>project_visible(root.root_count,entries,Some(stage),order,origins,Some(ranges),packing),None=>Err(INVALID)}}else if stage==2{project(root.root_count,entries,stage,order,origins)}else{
                project_graphics(root.root_count,entries,order,origins)
            }
        };
        match result {
            Ok((plan,count)) if count<=u32::MAX as usize=>Ok(Self{plan,address:memory as usize,origins_offset:offset,count:count as u32,mapped}),
            Ok(_)=>{unsafe{ql_dx12_native_recording_free(memory)};Err(NO_MEMORY)},
            Err(status)=>{unsafe{ql_dx12_native_recording_free(memory)};Err(status)}
        }
    }
    pub fn restore_mapped(root:&wide_roots::Owned,stage:u32,plan:RootPlan,projection:Projection<'_>)->Result<Self,i32>{
        let stage=stage_visibility(stage).ok_or(INVALID)?;if !plan.valid(){return Err(INVALID);}
        let count=projection.len();let bytes=count.checked_mul(mem::size_of::<Origin>()).ok_or(NO_MEMORY)?;
        if count==0{return Err(INVALID);}
        for i in 0..count{
            let (o,e)=projection.record(i)?;let p=plan.parameters.get(o.binding as usize).filter(|_|o.binding<plan.count).ok_or(INVALID)?;
            if root.entries().get(o.entry as usize)!=Some(&e) || !visible(e.visibility,stage) || !(match e.kind{2=>matches!(p.kind,2|12),3=>matches!(p.kind,3|9),5=>p.kind==12,6=>p.kind==9,7=>p.kind==13,8=>p.kind==10,k=>k==p.kind}){return Err(INVALID);}
            let source=if matches!(e.kind,1|5..=8){if e.count==u32::MAX{(1u64<<32)-u64::from(e.register)}else{u64::from(e.count)}}else{1};
            let target=if p.kind==1{p.words}else if matches!(p.kind,9|10|12|13){u32::from(plan.range_counts[o.binding as usize])}else{1};
            if o.count==0 || u64::from(o.element)+u64::from(o.count)>source || o.first.checked_add(o.count).is_none_or(|n|n>target) || (e.kind==11 && plan.static_samplers[o.binding as usize]!=e.sampler){return Err(INVALID);}
            for j in 0..i{let old=projection.record(j)?.0;if old.binding==o.binding && u64::from(old.first)<u64::from(o.first)+u64::from(o.count) && u64::from(o.first)<u64::from(old.first)+u64::from(old.count){return Err(INVALID);}}
        }
        for i in 0..plan.count as usize{let p=plan.parameters[i];let expected=if p.kind==1{p.words}else if matches!(p.kind,9|10|12|13){u32::from(plan.range_counts[i])}else{1};let mut used=0u64;for j in 0..count{let o=projection.record(j)?.0;if o.binding as usize==i{used+=u64::from(o.count);}}if used!=u64::from(expected){return Err(INVALID);}}
        let memory=unsafe{ql_dx12_native_recording_allocate(bytes)}.cast::<Origin>();if memory.is_null(){return Err(NO_MEMORY);}
        for i in 0..count{unsafe{memory.add(i).write(projection.record(i)?.0)};}
        Ok(Self{plan,address:memory as usize,origins_offset:0,count:count as u32,mapped:true})
    }
    pub fn logical(&self,root:&wide_roots::Owned,output:&mut[crate::shader_native_contract::NativeLogicalBinding])->Result<usize,i32>{
        if !self.mapped{return Ok(0);}if output.len()<self.origins().len(){return Err(INVALID);}
        let mut used=0;
        for o in self.origins(){let e=&root.entries()[o.entry as usize];let row=crate::shader_native_contract::NativeLogicalBinding{resource_class:resource_class(e.kind),space:e.space,register:e.register.checked_add(if e.kind==1{0}else{o.element}).ok_or(INVALID)?,count:if e.kind==1{1}else{o.count},binding:o.binding,first:o.first,words:if e.kind==1{o.count}else{0}};
            if used>0{let previous=&mut output[used-1];if previous.resource_class==row.resource_class && previous.space==row.space && previous.register.checked_add(previous.count)==Some(row.register) && previous.binding==row.binding && previous.first.checked_add(previous.count)==Some(row.first) && previous.words==0 && row.words==0{previous.count=previous.count.checked_add(row.count).ok_or(INVALID)?;continue;}}
            output[used]=row;used+=1;
        }Ok(used)
    }
    pub fn with_logical(&self,root:&wide_roots::Owned,compile:impl FnOnce(*const crate::shader_native_contract::NativeLogicalBinding,u32)->i32)->i32{
        if !self.mapped{return compile(core::ptr::null(),0);}
        let Some(bytes)=self.origins().len().checked_mul(mem::size_of::<crate::shader_native_contract::NativeLogicalBinding>())else{return NO_MEMORY;};
        let memory=unsafe{ql_dx12_native_recording_allocate(bytes)}.cast::<crate::shader_native_contract::NativeLogicalBinding>();if memory.is_null(){return NO_MEMORY;}
        let result=match self.logical(root,unsafe{slice::from_raw_parts_mut(memory,self.origins().len())}){Ok(count)=>compile(memory,count as u32),Err(status)=>status};
        unsafe{ql_dx12_native_recording_free(memory.cast())};result
    }
    pub fn origins(&self)->&[Origin]{if self.address==0{&[]}else{unsafe{slice::from_raw_parts((self.address+self.origins_offset) as *const Origin,self.count as usize)}}}
    pub unsafe fn release(self){if self.address!=0{unsafe{ql_dx12_native_recording_free(self.address as *mut c_void)};}}
}

#[repr(C)]
struct MappingHeader {plan:RootPlan,root:wide_roots::Owned,count:u32}
#[derive(Clone,Copy)]
pub struct Source {pub entry:u32,pub root:u32,pub kind:u32,pub offset:u32}
/// Pipeline-owned frozen mapping; command snapshots borrow it only while their
/// selected pipeline is pinned. Recorded descriptor nodes retain their own keys.
#[derive(Clone,Copy)]
pub struct Mapping {address:usize}
impl Mapping {
    pub const EMPTY:Self=Self{address:0};
    pub fn active(self)->bool{self.address!=0}
    pub fn copy(projection:&Owned,root:wide_roots::Owned)->Result<Self,i32>{
        let origins=projection.origins();let bytes=origins.len().checked_mul(mem::size_of::<Origin>()).and_then(|n|n.checked_add(mem::size_of::<MappingHeader>())).ok_or(NO_MEMORY)?;
        let memory=unsafe{ql_dx12_native_recording_allocate(bytes)};if memory.is_null(){return Err(NO_MEMORY);}
        unsafe{memory.cast::<MappingHeader>().write(MappingHeader{plan:projection.plan,root,count:origins.len() as u32});core::ptr::copy_nonoverlapping(origins.as_ptr(),memory.cast::<u8>().add(mem::size_of::<MappingHeader>()).cast::<Origin>(),origins.len());}
        Ok(Self{address:memory as usize})
    }
    fn header(&self)->&MappingHeader{unsafe{&*(self.address as *const MappingHeader)}}
    pub fn plan(&self)->Option<&RootPlan>{if self.active(){Some(&self.header().plan)}else{None}}
    pub fn origins(&self)->&[Origin]{if !self.active(){&[]}else{unsafe{slice::from_raw_parts((self.address+mem::size_of::<MappingHeader>()) as *const Origin,self.header().count as usize)}}}
    pub fn source(&self,binding:usize,element:u32)->Result<Source,i32>{
        let origin=self.origins().iter().find(|o|o.binding as usize==binding && element>=o.first && element-o.first<o.count).ok_or(INVALID)?;
        let entry=self.header().root.entries().get(origin.entry as usize).ok_or(INVALID)?;
        let offset=entry.offset.checked_add(origin.element).and_then(|n|n.checked_add(element-origin.first)).ok_or(INVALID)?;
        Ok(Source{entry:origin.entry,root:entry.root,kind:entry.kind,offset})
    }
    pub fn values(&self,logical:&RootPlan,values:[u32;64])->Result<[u32;64],i32>{
        if !self.active(){return Ok(values);}
        let mut output=[0;64];
        for o in self.origins(){let e=&self.header().root.entries()[o.entry as usize];if e.kind!=1{continue;}
            let source=logical.parameters[e.root as usize].offset as usize+o.element as usize;
            let target=self.header().plan.parameters[o.binding as usize].offset as usize+o.first as usize;
            let count=o.count as usize;if source+count>64 || target+count>64{return Err(INVALID);}
            output[target..target+count].copy_from_slice(&values[source..source+count]);
        }Ok(output)
    }
    pub unsafe fn release(self){if self.active(){unsafe{ql_dx12_native_recording_free(self.address as *mut c_void)};}}
}

#[cfg(test)]
mod tests {
    use super::*;
    fn range(root:u32,register:u32,offset:u32)->wide_roots::Entry{wide_roots::Entry{root,kind:6,register,count:1,offset,..wide_roots::Entry::default()}}
    fn run(roots:u32,entries:&[wide_roots::Entry],stage:u32)->Result<(RootPlan,Vec<Origin>),i32>{let mut order=vec![0;entries.len()];let mut origins=vec![Origin::default();entries.len()+64];let (plan,count)=project(roots,entries,stage,&mut order,&mut origins)?;origins.truncate(count);Ok((plan,origins))}
    fn borrowed_projection(plan:RootPlan,origins:&[Origin])->Owned{Owned{plan,address:origins.as_ptr() as usize,origins_offset:0,count:origins.len() as u32,mapped:false}}
    #[test]fn mapped_projection_packs_full_stage_namespaces_without_aliasing_original_tables(){
        let entries:Vec<_>=(0..128).map(|i|wide_roots::Entry{root:0,kind:6,register:3,space:i+1,count:1,offset:2*i,visibility:1,..wide_roots::Entry::default()}).collect();
        let ranges:Vec<_>=entries.iter().map(|e|NativeDeclaredRange{resource_class:3,space:e.space,first:3,last:3}).collect();let types:Vec<_>=ranges.iter().map(|r|NativeDeclaredSrv{range:*r,kind:0x10002}).collect();
        let mut order=vec![0;128];let mut origins=vec![Origin::default();384];let(plan,count)=project_mapped(1,&entries,0,&ranges,&types,&mut order,&mut origins).unwrap();
        assert_eq!((plan.count,plan.words,plan.range_counts[0],count),(1,0,128,128));
        for(i,o)in origins[..count].iter().enumerate(){assert_eq!(*o,Origin{entry:i as u32,element:0,binding:0,first:i as u32,count:1});assert_eq!(entries[o.entry as usize].offset,2*i as u32);}
        let view=Projection::Live{origins:&origins[..count],entries:&entries};let mut data=vec![0;count*Projection::RECORD_BYTES];view.encode(&mut data).unwrap();let restored=Projection::Encoded(&data);for i in 0..count{assert!(restored.record(i).unwrap()==view.record(i).unwrap());}
        let projection=Owned{plan,mapped:true,..borrowed_projection(plan,&origins[..count])};let root=wide_roots::Owned{address:entries.as_ptr() as usize,count:128,root_count:1};let mut logical=vec![crate::shader_native_contract::NativeLogicalBinding::default();128];assert_eq!(projection.logical(&root,&mut logical),Ok(128));for(i,row)in logical.iter().enumerate(){assert_eq!((row.space,row.register,row.binding,row.first,row.count),(i as u32+1,3,0,i as u32,1));}
    }
    #[test]fn mapped_projection_separates_incompatible_image_types_and_preserves_arrays(){
        let entries=[wide_roots::Entry{root:0,kind:6,register:4,space:1,count:2,offset:7,..wide_roots::Entry::default()},wide_roots::Entry{root:0,kind:6,register:0,space:2,count:1,offset:30,..wide_roots::Entry::default()},wide_roots::Entry{root:0,kind:6,register:0,space:3,count:1,offset:50,..wide_roots::Entry::default()}];
        let ranges=[NativeDeclaredRange{resource_class:3,space:1,first:4,last:5},NativeDeclaredRange{resource_class:3,space:2,first:0,last:0},NativeDeclaredRange{resource_class:3,space:3,first:0,last:0}];let types=[NativeDeclaredSrv{range:ranges[0],kind:0x10102},NativeDeclaredSrv{range:ranges[1],kind:0x10202},NativeDeclaredSrv{range:ranges[2],kind:0x10102}];
        let mut order=[0;3];let mut origins=[Origin::default();9];let(plan,count)=project_mapped(1,&entries,1,&ranges,&types,&mut order,&mut origins).unwrap();assert_eq!((plan.count,count),(2,3));assert_eq!(&plan.range_counts[..2],&[3,1]);assert_eq!((origins[0].first,origins[0].count,origins[1].binding,origins[2].binding,origins[2].first),(0,2,1,0,2));
    }
    #[test]fn compatible_image_banks_span_stages_without_aliasing_their_original_entries(){
        let mut plans=[RootPlan::empty();3];let mut origins=[[Origin::default();24];3];let mut shapes=[[0u16;64];5];
        for stage in 0..3{plans[stage].count=24;plans[stage].root_count=24;for i in 0..24{plans[stage].parameters[i]=RootParameter{kind:9,register:i as u32*128,offset:i as u32,..RootParameter::default()};plans[stage].table_parameter[i]=i as u8;plans[stage].range_counts[i]=1;origins[stage][i]=Origin{entry:(stage*24+i)as u32,binding:i as u32,count:1,..Origin::default()};shapes[stage][i]=0x100+i as u16;}}
        let stages=[borrowed_projection(plans[0],&origins[0]),borrowed_projection(plans[1],&origins[1]),borrowed_projection(plans[2],&origins[2]),Owned::EMPTY,Owned::EMPTY];assert_eq!(Union::build(&stages).err(),Some(UNSUPPORTED));let union=Union::build_shared_images(&stages,&shapes).unwrap();assert_eq!(union.plan.count,24);for stage in 0..3{for i in 0..24{assert_eq!(union.maps[stage].bindings[i],i as u32);assert_eq!((union.arrays[stage].first[i],union.arrays[stage].counts[i],union.plan.range_counts[i]),(stage as u32,3,3));}}
        shapes[2][0]=0x777;let separate=Union::build_shared_images(&stages,&shapes).unwrap();assert_eq!(separate.plan.count,25);assert_eq!(separate.maps[2].bindings[0],24);assert_eq!(separate.arrays[2].counts[24],0);assert_eq!(Union::build_shared_images(&stages,&[[0;64];5]).err(),Some(UNSUPPORTED));
    }
    #[test]fn union_keeps_distinct_stage_origins_and_deduplicates_actual_root_constants(){
        let mut a=RootPlan::empty();a.count=2;a.root_count=2;a.words=6;a.descriptors=1;
        a.parameters[0]=RootParameter{kind:3,offset:0,..RootParameter::default()};a.parameters[1]=RootParameter{kind:1,space:1,words:4,offset:2,..RootParameter::default()};a.table_parameter[1]=1;
        let mut b=a;b.parameters[0].space=5;
        let ao=[Origin{entry:0,binding:0,count:1,..Origin::default()},Origin{entry:1,binding:1,count:4,..Origin::default()}];
        let bo=[Origin{entry:2,binding:0,count:1,..Origin::default()},Origin{entry:1,binding:1,count:4,..Origin::default()}];
        let stages=[borrowed_projection(a,&ao),borrowed_projection(b,&bo),Owned::EMPTY,Owned::EMPTY,Owned::EMPTY];
        let union=Union::build(&stages).unwrap();assert_eq!((union.plan.count,union.plan.descriptors,union.plan.words),(3,2,8));
        assert_eq!(&union.maps[0].bindings[..2],&[0,1]);assert_eq!(&union.maps[1].bindings[..2],&[2,1]);
        assert_eq!(&union.maps[0].words[..6],&[0,1,4,5,6,7]);assert_eq!(&union.maps[1].words[..6],&[2,3,4,5,6,7]);
        assert_eq!(union.maps[1].mask(3).unwrap(),6);
    }
    #[test]fn five_stage_union_preserves_eighty_distinct_static_samplers_outside_the_old_frame(){
        let mut plans=[RootPlan::empty();5];let mut origins=[[Origin::default();17];5];
        for stage in 0..5 {
            plans[stage].count=17;plans[stage].root_count=1;
            plans[stage].parameters[0]=RootParameter{kind:9,space:stage as u32,..RootParameter::default()};
            plans[stage].range_counts[0]=1;
            origins[stage][0]=Origin{entry:80+stage as u32,binding:0,count:1,..Origin::default()};
            for i in 0..16 {
                let slot=i+1;plans[stage].parameters[slot]=RootParameter{kind:11,register:i as u32,offset:slot as u32,..RootParameter::default()};
                plans[stage].static_samplers[slot][11]=(stage*16+i) as u32;
                origins[stage][slot]=Origin{entry:(stage*16+i) as u32,binding:slot as u32,count:1,..Origin::default()};
            }
        }
        let stages=core::array::from_fn(|i|borrowed_projection(plans[i],&origins[i]));
        let union=Union::build(&stages).unwrap();assert_eq!((union.plan.count,union.sampler_count),(5,80));
        for stage in 0..5 {assert_eq!(union.maps[stage].mask((1<<17)-1).unwrap(),1<<stage);
            for i in 0..16 {let bank=stage*16+i;assert_eq!(union.maps[stage].bindings[i+1],STATIC_BANK_MARKER|bank as u32);
                assert_eq!((union.samplers[bank].entry,union.samplers[bank].stages),(bank as u32,1<<stage));}
        }
    }
    fn packed(entries:&[wide_roots::Entry],stage:u32,ranges:&[NativeDeclaredRange],buffers:&[NativeDeclaredRange],restored:bool)->(RootPlan,Vec<Origin>){
        let mut order=vec![0;entries.len()];let mut origins=vec![Origin::default();entries.len()+64];
        let roots=entries.iter().map(|e|e.root+1).max().unwrap_or(0);
        let types:Vec<_>=buffers.iter().map(|r|NativeDeclaredSrv{range:*r,kind:1}).collect();
        let (plan,count)=project_visible(roots,entries,Some(stage_visibility(stage).unwrap()),&mut order,&mut origins,Some(ranges),Some(SrvPacking{ranges:&types,restored})).unwrap();
        origins.truncate(count);(plan,origins)
    }
    #[test]fn sparse_cbvs_preserve_holes_offsets_visibility_and_saved_spans(){
        let mut entries=Vec::new();for (root,visibility) in [(0,1),(1,5)]{for i in 0..7{entries.push(wide_roots::Entry{root,kind:5,visibility,register:2*i,count:1,offset:128+3*i,..wide_roots::Entry::default()});}}
        let ranges:Vec<_>=(0..7).map(|i|NativeDeclaredRange{resource_class:2,first:2*i,last:2*i,..NativeDeclaredRange::default()}).collect();
        assert!(covers_declarations(&entries,0,&ranges));let (plan,origins)=packed(&entries,0,&ranges,&[],false);
        assert_eq!((plan.count,plan.parameters[0].kind,plan.range_counts[0]),(1,12,13));for i in 0..7{assert_eq!((origins[i].entry,origins[i].first,entries[origins[i].entry as usize].offset),(i as u32,2*i as u32,128+3*i as u32));}
        let saved=[NativeDeclaredRange{resource_class:2,first:0,last:12,..NativeDeclaredRange::default()}];assert_eq!(packed(&entries,0,&saved,&[],true).1,origins);
        assert_eq!(packed(&entries,0,&ranges,&[],true).0.count,7);
        let missing=[NativeDeclaredRange{resource_class:2,first:1,last:1,..NativeDeclaredRange::default()}];assert!(!covers_declarations(&entries,0,&missing));
        let mut foreign=ranges.clone();foreign[0].space=1;assert!(!covers_declarations(&entries,0,&foreign));entries.retain(|e|e.visibility==5);assert!(!covers_declarations(&entries,0,&ranges));
    }
    #[test]fn unbounded_shader_arrays_use_the_start_binding_for_logical_compatibility(){
        for (class,kind) in [(2,5),(3,6),(4,7),(5,8)]{
            let entries=[wide_roots::Entry{root:0,kind,visibility:5,register:24,space:7,count:4,offset:9,..wide_roots::Entry::default()}];
            let mut declared=NativeDeclaredRange{resource_class:class,first:24,last:u32::MAX,space:7};
            assert!(covers_declarations(&entries,1,&[declared]));assert!(!covers_declarations(&entries,0,&[declared]));
            declared.first=23;assert!(!covers_declarations(&entries,1,&[declared]));declared.first=24;declared.space=8;assert!(!covers_declarations(&entries,1,&[declared]));
            declared.space=7;declared.last=27;assert!(covers_declarations(&entries,1,&[declared]));declared.last=28;assert!(!covers_declarations(&entries,1,&[declared]));
        }
    }
    #[test]fn packed_srv_projection_cannot_hide_a_missing_logical_root_register(){
        let entries=[range(0,0,7),range(0,2,13)];let declared=[NativeDeclaredRange{resource_class:3,first:0,last:2,..NativeDeclaredRange::default()}];
        assert!(!covers_declarations(&entries,0,&declared));let all=[wide_roots::Entry{count:3,..range(0,0,7)}];assert!(covers_declarations(&all,0,&declared));
    }
    #[test]fn active_gapped_buffer_srvs_pack_both_stages_without_losing_table_origins(){
        let mut entries=Vec::new();for (root,visibility) in [(0,1),(1,5)]{for i in 0..33{entries.push(wide_roots::Entry{visibility,..range(root,2*i,7+3*i)});}}
        let ranges:Vec<_>=(0..33).map(|i|NativeDeclaredRange{resource_class:3,first:2*i,last:2*i,..NativeDeclaredRange::default()}).collect();
        let (vs,vo)=packed(&entries,0,&ranges,&ranges,false);let (ps,po)=packed(&entries,1,&ranges,&ranges,false);
        assert_eq!((vs.count,vs.range_counts[0],ps.count,ps.range_counts[0]),(1,65,1,65));
        for i in 0..33{assert_eq!((vo[i].entry,vo[i].binding,vo[i].first,vo[i].count),(i as u32,0,2*i as u32,1));assert_eq!((po[i].entry,po[i].first),((33+i) as u32,2*i as u32));assert_eq!(entries[po[i].entry as usize].offset,7+3*i as u32);}
        let union=Union::build(&[borrowed_projection(vs,&vo),borrowed_projection(ps,&po),Owned::EMPTY,Owned::EMPTY,Owned::EMPTY]).unwrap();
        assert_eq!(union.plan.count,2);assert_eq!(union.plan.range_counts[..2],[65,65]);
        let saved=[NativeDeclaredRange{resource_class:3,first:0,last:64,..NativeDeclaredRange::default()}];
        assert_eq!(packed(&entries,0,&saved,&saved,true).1,vo);assert_eq!(packed(&entries,1,&saved,&saved,true).1,po);
    }
    #[test]fn texture_and_typed_srv_boundaries_prevent_buffer_gap_packing(){
        let entries:Vec<_>=(0..4).map(|i|range(0,2*i,7+3*i)).collect();let ranges:Vec<_>=(0..4).map(|i|NativeDeclaredRange{resource_class:3,first:2*i,last:2*i,..NativeDeclaredRange::default()}).collect();
        let buffers=[ranges[0],ranges[3]];let (plan,origins)=packed(&entries,0,&ranges,&buffers,false);
        assert_eq!(plan.count,4);for i in 0..4{assert_eq!((origins[i].binding,origins[i].first),(i as u32,0));}
        let (restored,origins2)=packed(&entries,0,&ranges,&ranges,true);assert_eq!(restored.count,4);assert_eq!(origins2,origins);
    }
    #[test]fn typed_srv_gap_packing_keeps_dimensions_and_value_types_separate(){
        let entries:Vec<_>=(0..8).map(|i|range(0,2*i,7+3*i)).collect();let ranges:Vec<_>=entries.iter().map(|e|NativeDeclaredRange{resource_class:3,first:e.register,last:e.register,..NativeDeclaredRange::default()}).collect();
        let types:Vec<_>=ranges.iter().enumerate().map(|(i,r)|NativeDeclaredSrv{range:*r,kind:[1,1,0x10002,0x10002,0x10003,0x10003,0x10102,0x10102][i]}).collect();let mut order=[0;8];let mut origins=[Origin::default();72];
        let (plan,count)=project_visible(1,&entries,Some(1),&mut order,&mut origins,Some(&ranges),Some(SrvPacking{ranges:&types,restored:false})).unwrap();
        assert_eq!((plan.count,count),(4,8));assert_eq!(plan.range_counts[..4],[3,3,3,3]);for i in 0..8{assert_eq!((origins[i].binding,origins[i].first,origins[i].entry),((i/2) as u32,2*(i%2) as u32,i as u32));}
    }
    #[test]fn buffer_packing_respects_register_spaces_and_physical_array_extent(){
        let entries:Vec<_>=[0,126,128,130].into_iter().map(|i|range(0,i,i+7)).collect();let ranges:Vec<_>=entries.iter().map(|e|NativeDeclaredRange{resource_class:3,first:e.register,last:e.register,..NativeDeclaredRange::default()}).collect();
        let (plan,origins)=packed(&entries,0,&ranges,&ranges,false);assert_eq!(plan.count,2);assert_eq!(plan.range_counts[..2],[127,3]);assert_eq!((origins[2].binding,origins[2].first),(1,0));
        let mut entries=entries;entries[1].space=1;let mut ranges=ranges;ranges[1].space=1;let (plan,_)=packed(&entries,0,&ranges,&ranges,false);assert_eq!(plan.count,3);
    }
    #[test]fn writable_arrays_follow_declarations_without_merging_scalar_counters(){
        let e=wide_roots::Entry{root:0,kind:7,count:3,..wide_roots::Entry::default()};let mut order=[0];let mut origins=[Origin::default();8];
        let ranges=[NativeDeclaredRange{resource_class:4,first:0,last:1,..NativeDeclaredRange::default()},NativeDeclaredRange{resource_class:4,first:2,last:2,..NativeDeclaredRange::default()}];
        let (p,n)=project_declared(1,&[e],2,&ranges,&mut order,&mut origins).unwrap();assert_eq!((p.count,p.descriptors,p.words,n),(2,1,2,2));assert_eq!((p.parameters[0].kind,p.range_counts[0],p.parameters[1].kind),(13,2,7));
        let scalar=[NativeDeclaredRange{resource_class:4,first:0,last:0,..NativeDeclaredRange::default()},NativeDeclaredRange{resource_class:4,first:1,last:1,..NativeDeclaredRange::default()},ranges[1]];
        let (p,n)=project_declared(1,&[e],2,&scalar,&mut order,&mut origins).unwrap();assert_eq!((p.count,p.descriptors,n),(3,3,3));assert!(p.parameters[..3].iter().all(|x|x.kind==7));
    }
    #[test]fn adjacent_writable_declarations_keep_distinct_bindings_and_exact_table_offsets(){
        // Image,float-buffer,raw and structured-counter declarations all have
        // UAV class4. Their boundaries already prevent physical type aliasing.
        let entry=wide_roots::Entry{root:0,kind:7,count:9,offset:7,..wide_roots::Entry::default()};
        let ranges:Vec<_>=[(0,1),(2,3),(4,5),(6,7),(8,8)].into_iter().map(|(first,last)|NativeDeclaredRange{resource_class:4,first,last,..NativeDeclaredRange::default()}).collect();
        let mut order=[0];let mut origins=[Origin::default();8];
        let (plan,count)=project_declared(1,&[entry],2,&ranges,&mut order,&mut origins).unwrap();
        assert_eq!((plan.count,count,plan.descriptors,plan.words),(5,5,1,2));
        for i in 0..4{
            assert_eq!((plan.parameters[i].kind,plan.parameters[i].register,plan.range_counts[i]),(13,i as u32*2,2));
            assert_eq!((origins[i].entry,origins[i].element,origins[i].binding,origins[i].first,origins[i].count),(0,i as u32*2,i as u32,0,2));
            assert_eq!(entry.offset+origins[i].element,7+i as u32*2);
        }
        assert_eq!((plan.parameters[4].kind,plan.parameters[4].register,origins[4].element),(7,8,8));
    }
    #[test]fn writable_array_origins_survive_a_split_across_original_tables(){
        let e=[wide_roots::Entry{root:0,kind:7,count:1,..wide_roots::Entry::default()},wide_roots::Entry{root:1,kind:7,register:1,count:1,offset:4,..wide_roots::Entry::default()}];let mut order=[0;2];let mut origins=[Origin::default();8];let ranges=[NativeDeclaredRange{resource_class:4,first:0,last:1,..NativeDeclaredRange::default()}];
        let (p,n)=project_declared(2,&e,2,&ranges,&mut order,&mut origins).unwrap();assert_eq!((p.count,p.range_counts[0],p.words,n),(1,2,0,2));assert_eq!((origins[0].entry,origins[0].first,origins[1].entry,origins[1].first),(0,0,1,1));
    }
    #[test]fn union_never_aliases_equal_registers_from_different_logical_roots(){
        let mut p=RootPlan::empty();p.count=1;p.root_count=1;p.parameters[0]=RootParameter{kind:9,..RootParameter::default()};p.range_counts[0]=64;
        let a=[Origin{entry:0,binding:0,count:64,..Origin::default()}];let b=[Origin{entry:1,binding:0,count:64,..Origin::default()}];
        let union=Union::build(&[borrowed_projection(p,&a),borrowed_projection(p,&b),Owned::EMPTY,Owned::EMPTY,Owned::EMPTY]).unwrap();
        assert_eq!(union.plan.count,2);assert_eq!(union.maps[0].bindings[0],0);assert_eq!(union.maps[1].bindings[0],1);assert_eq!(union.plan.range_counts[..2],[64,64]);
    }
    #[test]fn active_intervals_keep_original_table_offsets_and_register_spaces(){
        let mut entries:Vec<_>=(0..257).map(|i|range(0,i*3,i*5)).collect();entries[128].space=7;
        let needed=[NativeDeclaredRange{resource_class:3,space:7,first:384,last:384},NativeDeclaredRange{resource_class:3,space:0,first:768,last:768}];
        let mut order=vec![0;entries.len()];let mut origins=vec![Origin::default();entries.len()+64];
        assert_eq!(run(1,&entries,2).err(),Some(UNSUPPORTED));
        let (plan,count)=project_declared(1,&entries,2,&needed,&mut order,&mut origins).unwrap();assert_eq!((plan.count,count),(2,2));
        assert_eq!((origins[0].entry,origins[1].entry),(256,128));assert_eq!((entries[origins[0].entry as usize].offset,entries[origins[1].entry as usize].offset),(1280,640));
    }
    #[test]fn finite_declarations_clip_unbounded_logical_ranges_and_merge_overlaps(){
        let mut entry=range(0,7,19);entry.count=u32::MAX;
        let needed=[NativeDeclaredRange{resource_class:3,space:0,first:14,last:17},NativeDeclaredRange{resource_class:3,space:0,first:11,last:15},NativeDeclaredRange{resource_class:3,space:0,first:18,last:19}];
        let mut order=[0];let mut origins=[Origin::default();65];let (plan,count)=project_declared(1,&[entry],2,&needed,&mut order,&mut origins).unwrap();
        assert_eq!((plan.count,plan.parameters[0].register,plan.range_counts[0],count),(1,11,9,1));assert_eq!((origins[0].element,origins[0].count),(4,9));
    }
    #[test]fn active_mapping_preserves_stage_namespaces_and_the_real_physical_limit(){
        let mut entries:Vec<_>=(0..65).map(|i|range(0,3*i,i)).collect();entries[0].visibility=5;entries[0].root=1;
        let needed=[NativeDeclaredRange{resource_class:3,space:0,first:0,last:192}];let mut order=vec![0;65];let mut origins=vec![Origin::default();129];
        assert_eq!(project_declared(2,&entries,0,&needed,&mut order,&mut origins).unwrap().0.count,64);
        assert_eq!(project_declared(2,&entries,1,&needed,&mut order,&mut origins).err(),Some(UNSUPPORTED));
        assert_eq!(project_declared(2,&entries,2,&[],&mut order,&mut origins).unwrap().0.count,0);
    }
    // Keep the borrowed logical root and aligned mapping storage live while
    // exercising the same lookup/value methods used by command snapshots.
    fn with_mapping(roots:u32,entries:&[wide_roots::Entry],f:impl FnOnce(Mapping,wide_roots::Owned)) {
        let (plan,origins)=run(roots,entries,2).unwrap();let root=wide_roots::Owned{address:entries.as_ptr() as usize,count:entries.len() as u32,root_count:roots};
        let bytes=mem::size_of::<MappingHeader>()+origins.len()*mem::size_of::<Origin>();let mut storage=vec![0usize;bytes.div_ceil(mem::size_of::<usize>())];let address=storage.as_mut_ptr() as usize;
        unsafe{(address as *mut MappingHeader).write(MappingHeader{plan,root,count:origins.len() as u32});core::ptr::copy_nonoverlapping(origins.as_ptr(),(address+mem::size_of::<MappingHeader>()) as *mut Origin,origins.len());}
        f(Mapping{address},root);
    }
    #[test]fn pipeline_origins_resolve_all64_application_tables(){let mut entries:Vec<_>=(0..128).map(|i|wide_roots::Entry{root:i%63,offset:7+3*(i/63),..range(i%63,i,0)}).collect();entries.push(wide_roots::Entry{root:63,kind:7,count:1,offset:400,..wide_roots::Entry::default()});with_mapping(64,&entries,|mapping,root|{assert_eq!(root.argument_plan().root_count,64);for i in 0..128{let source=mapping.source(0,i).unwrap();assert_eq!((source.entry,source.root,source.kind,source.offset),(i,i%63,6,7+3*(i/63)));}let output=mapping.source(1,0).unwrap();assert_eq!((output.root,output.kind,output.offset),(63,7,400));assert!(mapping.source(0,128).is_err());});}
    #[test]fn pipeline_constants_reorder_original_root_arguments(){let entries=[range(0,0,7),wide_roots::Entry{root:1,kind:2,register:8,count:1,..wide_roots::Entry::default()},wide_roots::Entry{root:2,kind:1,register:7,count:3,..wide_roots::Entry::default()},wide_roots::Entry{root:3,kind:1,register:2,count:2,..wide_roots::Entry::default()}];with_mapping(4,&entries,|mapping,root|{let logical=root.argument_plan();let mut words=[0;64];words[0..2].copy_from_slice(&[0xABCD,0x1234]);words[2..7].copy_from_slice(&[11,12,13,21,22]);let physical=mapping.values(&logical,words).unwrap();assert_eq!(&physical[2..7],&[21,22,11,12,13]);assert_eq!(&physical[..2],&[0,0]);let address=mapping.source(2,0).unwrap();assert_eq!((address.root,address.kind),(1,2));});}
    #[test]fn graphics_union_keeps_stage_local_registers_and_heap_origins(){let mut entries=Vec::new();for stage in [1,5]{for i in 0..128{entries.push(wide_roots::Entry{visibility:stage,..range(if stage==1{0}else{1},i,7+3*i)});}}let mut order=vec![0;entries.len()];let mut origins=vec![Origin::default();entries.len()+64];let (plan,count)=project_graphics(2,&entries,&mut order,&mut origins).unwrap();assert!(plan.valid());assert_eq!(plan.count,2);assert_eq!((plan.parameters[0].visibility,plan.parameters[1].visibility),(1,5));assert_eq!(&plan.range_counts[..2],&[128,128]);assert_eq!(count,256);for i in 0..128{assert_eq!((origins[i].entry,origins[i].binding,origins[i].first),(i as u32,0,i as u32));assert_eq!((origins[128+i].entry,origins[128+i].binding,origins[128+i].first),((128+i) as u32,1,i as u32));}}
    #[test]fn graphics_union_preserves_visibility_of_overlapping_constant_registers(){let entries=[wide_roots::Entry{root:0,kind:1,count:4,visibility:5,..wide_roots::Entry::default()},wide_roots::Entry{root:1,kind:1,count:4,visibility:1,..wide_roots::Entry::default()}];let mut order=[0;2];let mut origins=[Origin::default();66];let (plan,count)=project_graphics(2,&entries,&mut order,&mut origins).unwrap();assert!(plan.valid());assert_eq!((plan.words,count),(8,2));assert_eq!((plan.parameters[0].visibility,plan.parameters[0].offset,origins[0].entry),(1,0,1));assert_eq!((plan.parameters[1].visibility,plan.parameters[1].offset,origins[1].entry),(5,4,0));}
    #[test]fn gapped_heap_offsets_pack_without_losing_origins(){let entries:Vec<_>=(0..128).map(|i|range(0,i,3*i+7)).collect();let (plan,origins)=run(1,&entries,2).unwrap();assert_eq!(plan.count,1);assert_eq!(plan.range_counts[0],128);for (i,o) in origins.iter().enumerate(){assert_eq!((o.entry,o.element,o.binding,o.first,o.count),(i as u32,0,0,i as u32,1));assert_eq!(entries[o.entry as usize].offset,3*i as u32+7);}}
    #[test]fn different_application_tables_share_a_physical_array(){let entries:Vec<_>=(0..64).map(|i|wide_roots::Entry{count:2,..range(i,2*i,5*i)}).collect();let (plan,origins)=run(64,&entries,2).unwrap();assert_eq!(plan.count,1);assert_eq!(plan.range_counts[0],128);assert_eq!(origins.len(),64);assert_eq!(origins[63].first,126);assert_eq!(entries[origins[63].entry as usize].root,63);}
    #[test]fn stages_and_register_spaces_remain_independent(){let mut entries=Vec::new();for root in 0..5{for i in 0..32{entries.push(wide_roots::Entry{visibility:[1,5,4,2,3][root as usize],..range(root,2*i,3*i)});}}let (plan,origins)=run(5,&entries,1).unwrap();assert_eq!(plan.count,32);assert!(origins.iter().all(|o|entries[o.entry as usize].visibility==5));let (plan,origins)=run(5,&entries,2).unwrap();assert_eq!(plan.count,0);assert!(origins.is_empty());}
    #[test]fn actual_spaces_never_merge_and_unrepresentable_frames_fail(){let entries:Vec<_>=(0..65).map(|i|wide_roots::Entry{space:i,..range(0,0,2*i)}).collect();assert_eq!(run(1,&entries,2).err(),Some(UNSUPPORTED));}
    #[test]fn limits_split_arrays_and_keep_original_elements(){let entries=[wide_roots::Entry{count:140,..range(0,0,5)}];let (plan,origins)=run(1,&entries,2).unwrap();assert_eq!(plan.count,2);assert_eq!(&plan.range_counts[..2],&[128,12]);assert_eq!(origins[1],Origin{entry:0,element:128,binding:1,first:0,count:12});}
    #[test]fn constants_addresses_uavs_and_statics_keep_distinct_origins(){let entries=[wide_roots::Entry{root:0,kind:1,register:0,count:4,..wide_roots::Entry::default()},wide_roots::Entry{root:1,kind:2,register:1,count:1,..wide_roots::Entry::default()},wide_roots::Entry{root:2,kind:7,count:2,..wide_roots::Entry::default()},wide_roots::Entry{root:u32::MAX,kind:11,count:1,..wide_roots::Entry::default()}];let (plan,origins)=run(3,&entries,2).unwrap();assert_eq!(plan.count,5);assert_eq!(plan.root_count,4);assert_eq!(plan.words,10);assert_eq!(plan.parameters[0].offset,6);assert_eq!(origins[3].element,1);assert_eq!(plan.parameters[4].kind,11);}
    #[test]fn unbounded_projection_is_explicitly_unfinished(){let entries=[wide_roots::Entry{count:u32::MAX,..range(0,0,0)}];assert_eq!(run(1,&entries,2).err(),Some(UNSUPPORTED));}
}

#[cfg(test)]mod shared_cbv_banks {
    use super::*;
    #[test]fn shared_cbv_five_stage_tier1_keeps_all_original_table_ranges(){
        let mut origins=[[Origin::default();14];5];let mut plans=[RootPlan::empty();5];
        for stage in 0..5 {let plan=&mut plans[stage];plan.count=14;plan.root_count=14;
            for binding in 0..14 {plan.parameters[binding]=RootParameter{kind:12,space:binding as u32,offset:binding as u32,..RootParameter::default()};plan.table_parameter[binding]=binding as u8;plan.range_counts[binding]=1;
                origins[stage][binding]=Origin{entry:(stage*14+binding)as u32,binding:binding as u32,count:1,..Origin::default()};}
            assert!(plan.valid());
        }
        let stages=core::array::from_fn(|i|Owned{plan:plans[i],address:origins[i].as_ptr()as usize,origins_offset:0,count:14,mapped:true});
        assert_eq!(Union::build(&stages).err(),Some(UNSUPPORTED));
        let union=Union::build_shared_images(&stages,&[[0;64];5]).unwrap();assert_eq!((union.plan.count,union.plan.words),(14,0));
        for stage in 0..5 {for binding in 0..14 {let target=union.maps[stage].bindings[binding]as usize;assert_eq!(target,binding);assert_eq!((union.plan.range_counts[target],union.arrays[stage].first[target],union.arrays[stage].counts[target]),(5,stage as u32,5));}}
        let frozen=union.freeze(&stages).unwrap();assert_eq!(frozen.origins().len(),70);
        for stage in 0..5 {for binding in 0..14 {let origin=frozen.origins().iter().find(|o|o.entry==(stage*14+binding)as u32).unwrap();assert_eq!((origin.binding,origin.first,origin.count),(binding as u32,stage as u32,1));}}
        unsafe{frozen.release();}
    }
}
