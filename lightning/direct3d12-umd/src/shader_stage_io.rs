//! Pipeline-local physical IO views. Logical D3D lane types are checked by the
//! native linker. Output views bitcast numeric classes; input views match the
//! producer's scalar/vector width without changing logical shader arithmetic.
use super::{INVALID,UNSUPPORTED,MAX_OUTPUT,NO_MEMORY};
// Use the driver's existing fallible recording allocator in the no_std UMD.
// Every temporary list is released before pipeline construction returns.
unsafe extern "C"{fn ql_dx12_stage_io_allocate(bytes:usize)->*mut core::ffi::c_void;fn ql_dx12_stage_io_free(pointer:*mut core::ffi::c_void);}
pub(super) struct Vec<T>{pointer:*mut T,len:usize,capacity:usize,failed:*mut bool}
impl<T> Vec<T>{
 pub(super) fn new(failed:*mut bool)->Self{Self{pointer:core::ptr::NonNull::<T>::dangling().as_ptr(),len:0,capacity:0,failed}}
 fn take(&mut self)->Self{core::mem::replace(self,Self::new(self.failed))}
 pub(super) fn push(&mut self,value:T)->Option<()>{
  if self.len==self.capacity{
   let capacity=self.capacity.max(4).checked_mul(2)?;let bytes=capacity.checked_mul(core::mem::size_of::<T>())?;
   let pointer=unsafe{ql_dx12_stage_io_allocate(bytes)}.cast::<T>();if pointer.is_null(){unsafe{*self.failed=true;}return None;}
   unsafe{core::ptr::copy_nonoverlapping(self.pointer,pointer,self.len);if self.capacity!=0{ql_dx12_stage_io_free(self.pointer.cast());}}
   self.pointer=pointer;self.capacity=capacity;
  }
  unsafe{self.pointer.add(self.len).write(value)};self.len+=1;Some(())
 }
 fn extend_from_slice(&mut self,value:&[T])->Option<()>where T:Copy{for &v in value{self.push(v)?;}Some(())}
 fn from_slice(value:&[T],failed:*mut bool)->Option<Self>where T:Copy{let mut out=Self::new(failed);out.extend_from_slice(value)?;Some(out)}
}
impl<T> core::ops::Deref for Vec<T>{type Target=[T];fn deref(&self)->&[T]{unsafe{core::slice::from_raw_parts(self.pointer,self.len)}}}
impl<T> core::ops::DerefMut for Vec<T>{fn deref_mut(&mut self)->&mut[T]{unsafe{core::slice::from_raw_parts_mut(self.pointer,self.len)}}}
impl<T> Drop for Vec<T>{fn drop(&mut self){unsafe{core::ptr::drop_in_place(core::ptr::slice_from_raw_parts_mut(self.pointer,self.len));if self.capacity!=0{ql_dx12_stage_io_free(self.pointer.cast());}}}}
macro_rules! vec{($failed:expr;$($v:expr),*$(,)?)=>{{let mut out=Vec::new($failed);$(out.push($v)?;)*out}}}
#[derive(Clone,Copy)]
struct Inst<'a>{at:usize,w:&'a[u32]}
struct Module<'a>{words:&'a[u32],inst:Vec<Inst<'a>>,failed:*mut bool}
impl<'a> Module<'a>{
 fn parse(w:&'a[u32],failed:*mut bool)->Option<Self>{
  if w.len()<5 || w[0]!=0x07230203 || w[3]==0 || w[4]!=0 || w.len()>MAX_OUTPUT/4{return None;}
  let mut inst=Vec::new(failed);let mut at=5;
  while at<w.len(){let n=(w[at]>>16)as usize;if n==0||n>w.len()-at{return None;}inst.push(Inst{at,w:&w[at..at+n]})?;at+=n;}
  Some(Self{words:w,inst,failed})
 }
 fn def(&self,id:u32,op:u32,result:usize)->Option<Inst<'a>>{self.inst.iter().copied().find(|i|i.w[0]&65535==op&&i.w.get(result)==Some(&id))}
 fn decor(&self,id:u32,kind:u32)->Option<u32>{self.inst.iter().find_map(|i|if i.w[0]&65535==71&&i.w.len()>=3&&i.w[1]==id&&i.w[2]==kind{Some(*i.w.get(3).unwrap_or(&0))}else{None})}
 fn scalar(&self,ty:u32)->Option<u32>{
  if let Some(d)=self.def(ty,22,1){return (d.w.len()==3&&d.w[2]==32).then_some(3);}
  let d=self.def(ty,21,1)?;(d.w.len()==4&&d.w[2]==32&&d.w[3]<=1).then_some(if d.w[3]==0{1}else{2})
 }
 fn class(&self,ty:u32)->Option<u32>{
  if let Some(d)=self.def(ty,28,1){if d.w.len()!=4{return None;}return self.class(d.w[2]);}
  if let Some(d)=self.def(ty,23,1){if d.w.len()!=4||!(2..=4).contains(&d.w[3]){return None;}return self.scalar(d.w[2]);}
  self.scalar(ty)
 }
 fn location(&self,id:u32)->Option<usize>{
  if [11,15].into_iter().any(|k|self.decor(id,k).is_some()){return None;}// builtin,patch,XFB
  if self.decor(id,31).unwrap_or(0)!=0{return None;}
  self.decor(id,30).and_then(|v|(v<32).then_some(v as usize))
 }
 fn ordinary(&self,id:u32)->Option<usize>{if self.decor(id,36).is_some(){None}else{self.location(id)}}
 fn pointee(&self,pointer:u32)->Option<u32>{let d=self.def(pointer,32,1)?;(d.w.len()==4&&matches!(d.w[2],1|3)).then_some(d.w[3])}
 fn width(&self,ty:u32)->Option<u32>{if let Some(d)=self.def(ty,28,1){return self.width(d.w[2]);}if let Some(d)=self.def(ty,23,1){return Some(d.w[3]);}self.scalar(ty).map(|_|1)}
 fn array_depth(&self,ty:u32)->usize{self.def(ty,28,1).map_or(0,|d|1+self.array_depth(d.w[2]))}
}
fn targets(source:&Module<'_>,consumer:&Module<'_>)->Option<[u32;32]>{
 let mut kinds=[0;32];
 for i in consumer.inst.iter(){if i.w[0]&65535!=59||i.w.len()!=4||i.w[3]!=1{continue;}let Some(loc)=consumer.ordinary(i.w[2])else{continue;};let p=consumer.def(i.w[1],32,1)?;if p.w.len()!=4||p.w[2]!=1{return None;}let class=consumer.class(p.w[3])?;if kinds[loc]!=0&&kinds[loc]!=class{return None;}kinds[loc]=class;}
 let mut result=[0;32];
 for i in source.inst.iter(){if i.w[0]&65535!=59||i.w.len()!=4||i.w[3]!=3{continue;}let Some(loc)=source.ordinary(i.w[2])else{continue;};if kinds[loc]==0{continue;}let old=source.class(source.pointee(i.w[1])?)?;if old!=kinds[loc]{result[loc]=kinds[loc];}}
 Some(result)
}
fn emit(out:&mut Vec<u32>,op:u32,args:&[u32])->Option<()>{out.push(((args.len()as u32+1)<<16)|op)?;out.extend_from_slice(args)}
struct Types<'m,'a>{module:&'m Module<'a>,next:u32,cache:Vec<(u32,u32,u32)>,pending:Vec<u32>,hoisted:Vec<usize>}
impl Types<'_,'_>{
 fn id(&mut self)->Option<u32>{let id=self.next;self.next=self.next.checked_add(1)?;Some(id)}
 fn bring(&mut self,i:Inst<'_>,before:usize)->Option<u32>{
  let id=if i.w[0]&65535==43{i.w[2]}else{i.w[1]};if i.at<before || self.hoisted.contains(&i.at){return Some(id);}
  let dependencies:&[u32]=match i.w[0]&65535 {21|22=>&[],23=>&i.w[2..3],28=>&i.w[2..4],32=>&i.w[3..4],43=>&i.w[1..2],_=>return None};
  // OpConstant has its result ID at word2 and type at word1.
  if i.w[0]&65535==43{
   let dep=self.module.inst.iter().copied().find(|v|matches!(v.w[0]&65535,21|22)&&v.w.get(1)==Some(&i.w[1]))?;self.bring(dep,before)?;
  }else{for id in dependencies {let dep=self.module.inst.iter().copied().find(|v|if v.w[0]&65535==43{v.w.get(2)==Some(id)}else{matches!(v.w[0]&65535,21|22|23|28|32)&&v.w.get(1)==Some(id)})?;self.bring(dep,before)?;}}
  self.pending.extend_from_slice(i.w)?;self.hoisted.push(i.at)?;Some(if i.w[0]&65535==43{i.w[2]}else{id})
 }
 fn existing(&mut self,op:u32,args:&[u32],before:usize)->Option<Option<u32>>{
  let Some(i)=self.module.inst.iter().copied().find(|i|i.w[0]&65535==op&&i.w.get(2..)==Some(args))else{return Some(None);};Some(Some(self.bring(i,before)?))
 }
 fn ty(&mut self,old:u32,kind:u32,before:usize)->Option<u32>{
  if kind<4 && self.module.class(old)==Some(kind){return Some(old);}
  if kind>>8!=0 {
   if let Some(v)=self.cache.iter().find(|v|v.0==old&&v.1==kind){return Some(v.2);}
   let width=kind>>8;let class=kind&3;
   let (op,args)=if let Some(d)=self.module.def(old,28,1){let elem=self.ty(d.w[2],kind,before)?;(28,vec!(self.module.failed;elem,d.w[3]))}
    else {let scalar=self.module.def(old,23,1).map_or(old,|d|d.w[2]);let scalar=self.ty(scalar,class,before)?;if width==1{self.cache.push((old,kind,scalar))?;return Some(scalar);}(23,vec!(self.module.failed;scalar,width))};
   let id=if let Some(id)=self.existing(op,&args,before)?{id}else{let id=self.id()?;let mut values=vec!(self.module.failed;id);values.extend_from_slice(&args)?;emit(&mut self.pending,op,&values)?;id};self.cache.push((old,kind,id))?;return Some(id);
  }
  if let Some(v)=self.cache.iter().find(|v|v.0==old&&v.1==kind){return Some(v.2);}
  let d=if let Some(d)=self.module.def(old,28,1){let elem=self.ty(d.w[2],kind,before)?;Some((28,vec!(self.module.failed;elem,d.w[3])))}
   else if let Some(d)=self.module.def(old,23,1){let elem=self.ty(d.w[2],kind,before)?;Some((23,vec!(self.module.failed;elem,d.w[3])))}
   else {None};
  if let Some((op,args))=d{let id=if let Some(id)=self.existing(op,&args,before)?{id}else{let id=self.id()?;let mut values=vec!(self.module.failed;id);values.extend_from_slice(&args)?;emit(&mut self.pending,op,&values)?;id};self.cache.push((old,kind,id))?;return Some(id);}
  self.module.scalar(old)?;
  let args=if kind==3{vec!(self.module.failed;32)}else{vec!(self.module.failed;32,u32::from(kind==2))};let op=if kind==3{22}else{21};
  let id=if let Some(id)=self.existing(op,&args,before)?{id}else{let id=self.id()?;let mut words=vec!(self.module.failed;id);words.extend_from_slice(&args)?;emit(&mut self.pending,op,&words)?;id};
  self.cache.push((old,kind,id))?;Some(id)
 }
 fn ptr(&mut self,old:u32,kind:u32,before:usize)->Option<(u32,u32)>{
  let definition=self.module.def(old,32,1)?;let storage=definition.w[2];let elem=self.module.pointee(old)?;let target=self.ty(elem,kind,before)?;
  if elem==target{return Some((old,target));}
  if let Some(v)=self.cache.iter().find(|v|v.0==old&&v.1==kind){return Some((v.2,target));}
  let id=if let Some(id)=self.existing(32,&[storage,target],before)?{id}else{let id=self.id()?;emit(&mut self.pending,32,&[id,storage,target])?;id};self.cache.push((old,kind,id))?;Some((id,target))
 }
}
fn array_element_count(m:&Module<'_>,ty:u32)->Option<(u32,u32)>{
 let array=m.def(ty,28,1)?;let length=m.def(array.w[3],43,2)?;
 if length.w.len()!=4 || !matches!(m.scalar(length.w[1]),Some(1|2)) || length.w[3]==0 || length.w[3]as usize>MAX_OUTPUT/4{return None;}
 Some((array.w[2],length.w[3]))
}
#[derive(Clone,Copy)]
enum StageValueConversion { OutputType, OutputRead, InputWidth }
fn convert_stage_value(m:&Module<'_>,types:&mut Types<'_,'_>,out:&mut Vec<u32>,old:u32,kind:u32,value:u32,result:u32,before:usize,mode:StageValueConversion)->Option<()>{
 let target=types.ty(old,kind,before)?;
 let output=matches!(mode,StageValueConversion::OutputType);
 let destination=if output{target}else{old};
 if old==target{return emit(out,83,&[destination,result,value]);}
 if m.def(old,28,1).is_some(){
  let(element,count)=array_element_count(m,old)?;
  let source_element=if output{element}else{types.ty(element,kind,before)?};
  let mut args=vec!(m.failed;destination,result);
  for index in 0..count {
   let extracted=types.id()?;emit(out,81,&[source_element,extracted,value,index])?;
   let converted=types.id()?;convert_stage_value(m,types,out,element,kind,extracted,converted,before,mode)?;args.push(converted)?;
   if out.len()>MAX_OUTPUT/4{return None;}
  }
  emit(out,80,&args)
 }else if matches!(mode,StageValueConversion::InputWidth){
  let from=kind>>8;let to=m.width(old)?;
  if to==1{emit(out,81,&[old,result,value,0])}
  else if from==1{let mut args=vec!(m.failed;old,result);for _ in 0..to{args.push(value)?;}emit(out,80,&args)}
  else{let mut args=vec!(m.failed;old,result,value,value);for lane in 0..to{args.push(if lane<from{lane}else{u32::MAX})?;}emit(out,79,&args)}
 }else{emit(out,124,&[destination,result,value])}
}
fn copy_stage_memory(m:&Module<'_>,types:&mut Types<'_,'_>,pointers:&[(u32,u32,u32,u32)],out:&mut Vec<u32>,w:&[u32],before:usize,read_mode:StageValueConversion)->Option<bool>{
 if w.len()<3{return None;}
 let destination=pointers.iter().find(|v|v.0==w[1]).copied();
 let source=pointers.iter().find(|v|v.0==w[2]).copied();
 if destination.is_none()&&source.is_none(){return Some(false);}
 if w.len()>5 || w[3..].iter().any(|v|*v!=0) || (destination.is_some()&&matches!(read_mode,StageValueConversion::InputWidth)){return None;}
 let old=source.or(destination)?.1;
 if destination.is_some_and(|v|v.1!=old){return None;}
 let physical=source.map_or(old,|v|v.2);let mut value=types.id()?;
 emit(out,61,&[physical,value,w[2]])?;
 if let Some((_,_,target,kind))=source {
  if old!=target{let converted=types.id()?;convert_stage_value(m,types,out,old,kind,value,converted,before,read_mode)?;value=converted;}
 }
 if let Some((_,_,target,kind))=destination {
  if old!=target{let converted=types.id()?;convert_stage_value(m,types,out,old,kind,value,converted,before,StageValueConversion::OutputType)?;value=converted;}
 }
 emit(out,62,&[w[1],value])?;Some(true)
}
fn retype(m:&Module<'_>,kinds:&[u32;32])->Option<Vec<u32>>{
 let first_fn=m.inst.iter().find(|i|i.w[0]&65535==54)?.at;
 let mut types=Types{module:m,next:m.words[3],cache:Vec::new(m.failed),pending:Vec::new(m.failed),hoisted:Vec::new(m.failed)};
 let mut pointers:Vec<(u32,u32,u32,u32)>=Vec::new(m.failed); // id,old value type,new value type,class
 let mut replacements:Vec<(usize,u32)>=Vec::new(m.failed);let mut declarations:Vec<(usize,Vec<u32>)>=Vec::new(m.failed);
 for i in m.inst.iter(){
  let w=i.w;let op=w[0]&65535;
  if op==59&&w.len()==4&&w[3]==3{let Some(loc)=m.ordinary(w[2])else{continue;};let kind=kinds[loc];if kind==0{continue;}
   let (ptr,target)=types.ptr(w[1],kind,i.at)?;pointers.push((w[2],m.pointee(w[1])?,target,kind))?;replacements.push((i.at,ptr))?;declarations.push((i.at,types.pending.take()))?;
  }else if (matches!(op,65|66)&&w.len()>=5)||(op==83&&w.len()==4){
   if let Some(&(_,_,_,kind))=pointers.iter().find(|v|v.0==w[3]){
    let (ptr,target)=types.ptr(w[1],kind,first_fn)?;pointers.push((w[2],m.pointee(w[1])?,target,kind))?;replacements.push((i.at,ptr))?;
   }
  }
 }
 declarations.push((first_fn,types.pending.take()))?;
 let mut out=Vec::from_slice(&m.words[..5],m.failed)?;
 for i in m.inst.iter(){
  if let Some((_,words))=declarations.iter().find(|v|v.0==i.at){out.extend_from_slice(words)?;}
  let w=i.w;let op=w[0]&65535;
  if types.hoisted.contains(&i.at){continue;}
  if let Some((_,ty))=replacements.iter().find(|v|v.0==i.at){let mut value=Vec::from_slice(w,m.failed)?;value[1]=*ty;out.extend_from_slice(&value)?;continue;}
  if op==62&&w.len()>=3{
   if let Some(&(_,old,target,kind))=pointers.iter().find(|v|v.0==w[1]){
    if old!=target{m.class(old)?;let id=types.id()?;convert_stage_value(m,&mut types,&mut out,old,kind,w[2],id,first_fn,StageValueConversion::OutputType)?;let mut value=Vec::from_slice(w,m.failed)?;value[2]=id;out.extend_from_slice(&value)?;continue;}
   }
  }else if op==61&&w.len()>=4{
   if let Some(&(_,old,target,kind))=pointers.iter().find(|v|v.0==w[3]){
    if old!=target{let id=types.id()?;let mut load=Vec::from_slice(w,m.failed)?;load[1]=target;load[2]=id;out.extend_from_slice(&load)?;convert_stage_value(m,&mut types,&mut out,old,kind,id,w[2],first_fn,StageValueConversion::OutputRead)?;continue;}
   }
  }else if op==63{
   if copy_stage_memory(m,&mut types,&pointers,&mut out,w,first_fn,StageValueConversion::OutputRead)?{continue;}
  }else if matches!(op,64|83|169|245){
   // Sized copies and variable-pointer control flow require their own lowering.
   if w[1..].iter().any(|id|pointers.iter().any(|v|v.0==*id)){return None;}
  }
  out.extend_from_slice(w)?;
 }
 if out.len()>MAX_OUTPUT/4||types.next>0x3fffff{return None;}out[3]=types.next;Some(out)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_stage_output_types(source:*const u32,source_bytes:usize,consumer:*const u32,consumer_bytes:usize,output:*mut u32)->i32{
 if source.is_null()||consumer.is_null()||output.is_null()||source_bytes%4!=0||consumer_bytes%4!=0||source_bytes>MAX_OUTPUT||consumer_bytes>MAX_OUTPUT{return INVALID;}
 let mut failed=false;let Some(a)=Module::parse(unsafe{core::slice::from_raw_parts(source,source_bytes/4)},&mut failed)else{return if failed{NO_MEMORY}else{INVALID};};let Some(b)=Module::parse(unsafe{core::slice::from_raw_parts(consumer,consumer_bytes/4)},&mut failed)else{return if failed{NO_MEMORY}else{INVALID};};
 match targets(&a,&b){Some(v)=>{unsafe{core::ptr::copy_nonoverlapping(v.as_ptr(),output,32)};if v.iter().all(|v|*v==0){1}else{0}},None=>UNSUPPORTED}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_retype_stage_outputs(source:*const u32,bytes:usize,kinds:*const [u32;32],output:*mut u32,capacity:usize,written:*mut usize)->i32{
 if source.is_null()||kinds.is_null()||output.is_null()||written.is_null()||bytes%4!=0||capacity%4!=0||bytes>MAX_OUTPUT||capacity>MAX_OUTPUT{return INVALID;}
 let mut failed=false;let Some(m)=Module::parse(unsafe{core::slice::from_raw_parts(source,bytes/4)},&mut failed)else{return if failed{NO_MEMORY}else{INVALID};};let kinds=unsafe{&*kinds};if kinds.iter().any(|v|*v>3){return INVALID;}
 match retype(&m,kinds){Some(v) if v.len()*4<=capacity=>{unsafe{core::ptr::copy_nonoverlapping(v.as_ptr(),output,v.len());written.write(v.len()*4)};0},_=>if failed{NO_MEMORY}else{UNSUPPORTED}}
}

// Resize only pipeline-local input storage. Producer outputs and stream-output
// capture remain unchanged; the native linker already checked consumed lanes.
fn input_width_targets(producer:&Module<'_>,consumer:&Module<'_>)->Option<[u32;32]>{
 let mut widths=[0;32];let mut classes=[0;32];
 for i in producer.inst.iter(){if i.w[0]&65535!=59||i.w.len()!=4||i.w[3]!=3{continue;}let Some(loc)=producer.location(i.w[2])else{continue;};let ty=producer.pointee(i.w[1])?;widths[loc]=producer.width(ty)?;classes[loc]=producer.class(ty)?;}
 let mut result=[0;32];
 for i in consumer.inst.iter(){if i.w[0]&65535!=59||i.w.len()!=4||i.w[3]!=1{continue;}let Some(loc)=consumer.ordinary(i.w[2])else{continue;};if widths[loc]==0{continue;}let ty=consumer.pointee(i.w[1])?;if consumer.class(ty)?!=classes[loc]{return None;}if consumer.width(ty)?!=widths[loc]{result[loc]=widths[loc];}}
 Some(result)
}
fn resize_inputs(m:&Module<'_>,widths:&[u32;32])->Option<Vec<u32>>{
 let first_fn=m.inst.iter().find(|i|i.w[0]&65535==54)?.at;
 let mut types=Types{module:m,next:m.words[3],cache:Vec::new(m.failed),pending:Vec::new(m.failed),hoisted:Vec::new(m.failed)};
 let mut pointers:Vec<(u32,u32,u32,u32)>=Vec::new(m.failed);
 let mut replacements:Vec<(usize,u32)>=Vec::new(m.failed);let mut declarations:Vec<(usize,Vec<u32>)>=Vec::new(m.failed);let mut scalar_components:Vec<usize>=Vec::new(m.failed);
 for i in m.inst.iter(){let w=i.w;let op=w[0]&65535;
  if op==59&&w.len()==4&&w[3]==1{let Some(loc)=m.ordinary(w[2])else{continue;};let width=widths[loc];if width==0{continue;}let old=m.pointee(w[1])?;let kind=m.class(old)?|(width<<8);let(ptr,target)=types.ptr(w[1],kind,i.at)?;pointers.push((w[2],old,target,kind))?;replacements.push((i.at,ptr))?;declarations.push((i.at,types.pending.take()))?;
  }else if (matches!(op,65|66)&&w.len()>=5)||(op==83&&w.len()==4){
   if let Some(&(_,parent,_,kind))=pointers.iter().find(|v|v.0==w[3]){
    let component=matches!(op,65|66)&&w.len()-4>m.array_depth(parent);
    if component&&kind>>8==1{
     if w.len()!=5+m.array_depth(parent){return None;}
     let index=m.def(*w.last()?,43,2)?;
     if index.w.len()!=4 || !matches!(m.scalar(index.w[1]),Some(1|2)) || index.w[3]!=0{return None;}
     scalar_components.push(i.at)?;
    }
    let kind=if component{kind&3}else{kind};let(ptr,target)=types.ptr(w[1],kind,first_fn)?;pointers.push((w[2],m.pointee(w[1])?,target,kind))?;replacements.push((i.at,ptr))?;
   }
  }
 }
 declarations.push((first_fn,types.pending.take()))?;let mut out=Vec::from_slice(&m.words[..5],m.failed)?;
 for i in m.inst.iter(){
  if let Some((_,words))=declarations.iter().find(|v|v.0==i.at){out.extend_from_slice(words)?;}
  let w=i.w;let op=w[0]&65535;if types.hoisted.contains(&i.at){continue;}
  if let Some((_,ty))=replacements.iter().find(|v|v.0==i.at){
   if scalar_components.contains(&i.at){
    if w.len()==5{emit(&mut out,83,&[*ty,w[2],w[3]])?;}
    else{let mut args=vec!(m.failed;*ty,w[2],w[3]);args.extend_from_slice(&w[4..w.len()-1])?;emit(&mut out,op,&args)?;}
   }else{let mut value=Vec::from_slice(w,m.failed)?;value[1]=*ty;out.extend_from_slice(&value)?;}
   continue;
  }
  if op==61&&w.len()>=4{
   if let Some(&(_,old,target,kind))=pointers.iter().find(|v|v.0==w[3]){
    if old!=target{let id=types.id()?;let mut load=Vec::from_slice(w,m.failed)?;load[1]=target;load[2]=id;out.extend_from_slice(&load)?;convert_stage_value(m,&mut types,&mut out,old,kind,id,w[2],first_fn,StageValueConversion::InputWidth)?;continue;}

   }
  }else if op==63{
   if copy_stage_memory(m,&mut types,&pointers,&mut out,w,first_fn,StageValueConversion::InputWidth)?{continue;}
  }else if matches!(op,62|64|83|169|245){if w[1..].iter().any(|id|pointers.iter().any(|v|v.0==*id)){return None;}}
  out.extend_from_slice(w)?;
 }
 if out.len()>MAX_OUTPUT/4||types.next>0x3fffff{return None;}out[3]=types.next;Some(out)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_stage_input_widths(producer:*const u32,producer_bytes:usize,consumer:*const u32,consumer_bytes:usize,output:*mut u32)->i32{
 if producer.is_null()||consumer.is_null()||output.is_null()||producer_bytes%4!=0||consumer_bytes%4!=0||producer_bytes>MAX_OUTPUT||consumer_bytes>MAX_OUTPUT{return INVALID;}
 let mut failed=false;let Some(a)=Module::parse(unsafe{core::slice::from_raw_parts(producer,producer_bytes/4)},&mut failed)else{return if failed{NO_MEMORY}else{INVALID};};let Some(b)=Module::parse(unsafe{core::slice::from_raw_parts(consumer,consumer_bytes/4)},&mut failed)else{return if failed{NO_MEMORY}else{INVALID};};
 match input_width_targets(&a,&b){Some(v)=>{unsafe{core::ptr::copy_nonoverlapping(v.as_ptr(),output,32)};if v.iter().all(|v|*v==0){1}else{0}},None=>UNSUPPORTED}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resize_stage_inputs(source:*const u32,bytes:usize,widths:*const [u32;32],output:*mut u32,capacity:usize,written:*mut usize)->i32{
 if source.is_null()||widths.is_null()||output.is_null()||written.is_null()||bytes%4!=0||capacity%4!=0||bytes>MAX_OUTPUT||capacity>MAX_OUTPUT{return INVALID;}
 let widths=unsafe{&*widths};if widths.iter().any(|v|*v>4){return INVALID;}
 let mut failed=false;let Some(m)=Module::parse(unsafe{core::slice::from_raw_parts(source,bytes/4)},&mut failed)else{return if failed{NO_MEMORY}else{INVALID};};
 match resize_inputs(&m,widths){Some(v) if v.len()*4<=capacity=>{unsafe{core::ptr::copy_nonoverlapping(v.as_ptr(),output,v.len());written.write(v.len()*4)};0},_=>if failed{NO_MEMORY}else{UNSUPPORTED}}
}
