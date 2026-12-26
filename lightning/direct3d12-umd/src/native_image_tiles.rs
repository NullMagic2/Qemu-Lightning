//! Module: lightning.direct3d12_umd.native_image_tiles
//! Purpose: Record linear64KiB tile transfers through retained native copies.
//! Created: 2026-11-28
//! Architecture: Tile geometry is scalar policy;existing transfers own backing,
//! resource state,predication,submission and completion without another registry.
use super::*;
use crate::shader_contract::UNSUPPORTED;

const TILE_BYTES:u64=65536;
#[derive(Clone,Copy)]
struct Layout {format:u32,tile:[u32;3],extent:[u32;3],layers:u32,mips:u32,samples:u32}
impl Layout {
    fn new(image:&ImageLease)->Result<Self,i32>{
        // These logical tiles use standard geometry at every mip. Small mips
        // keep separate tiles rather than sharing an opaque packed tail.
        if !matches!(image.sample_count(),1|2|4|8|16) || native_images::resource_plane_count(image.format())!=1{return Err(UNSUPPORTED);}
        let format=if image.is_depth(){match image.format(){39|40=>41,53|55=>56,_=>return Err(UNSUPPORTED)}}
            else if let Some(f)=native_images::formats::color_resource_format(image.format()){f.dxgi}
            else if let Some(f)=native_images::formats::block_resource_format(image.format()){f.dxgi}
            else{return Err(UNSUPPORTED)};
        let (bw,bh,bytes)=native_images::formats::copy_geometry(format).ok_or(UNSUPPORTED)?;
        let samples=image.sample_count();
        if samples>1 && (image.resource_type()!=native_images::IMAGE_RESOURCE_TEXTURE2D || bw!=1 || bh!=1){return Err(UNSUPPORTED);}
        let mut tile=match image.resource_type(){
            native_images::IMAGE_RESOURCE_TEXTURE1D if bw==1 && bh==1 && matches!(bytes,1|2|4|8|16)=>[65536/bytes,1,1],
            native_images::IMAGE_RESOURCE_TEXTURE2D=>match(bw,bh,bytes){
                (1,1,1)=>[256,256,1],(1,1,2)=>[256,128,1],(1,1,4)=>[128,128,1],
                (1,1,8)=>[128,64,1],(1,1,16)=>[64,64,1],
                (4,4,8)=>[512,256,1],(4,4,16)=>[256,256,1],_=>return Err(UNSUPPORTED)},
            native_images::IMAGE_RESOURCE_TEXTURE3D=>match(bw,bh,bytes){
                (1,1,1)=>[64,32,32],(1,1,2)=>[32,32,32],(1,1,4)=>[32,32,16],
                (1,1,8)=>[32,16,16],(1,1,16)=>[16,16,16],
                (4,4,8)=>[128,64,16],(4,4,16)=>[64,64,16],_=>return Err(UNSUPPORTED)},
            _=>return Err(UNSUPPORTED),
        };
        for shift in 0..samples.trailing_zeros(){tile[if shift%2==0{1}else{0}]/=2;}
        let e=image.subresource_extent(0).ok_or(INVALID)?;let extent=[e.0,e.1,e.2];
        Ok(Self{format,tile,extent,layers:image.array_layers(),mips:image.mip_levels(),samples})
    }
    fn extent_at(&self,mip:u32)->[u32;3]{self.extent.map(|n|(n>>mip).max(1))}
    fn grid(&self,mip:u32)->[u32;3]{let e=self.extent_at(mip);[e[0].div_ceil(self.tile[0]),e[1].div_ceil(self.tile[1]),e[2].div_ceil(self.tile[2])]}
    fn tiles_at(&self,mip:u32)->u64{self.grid(mip).iter().map(|v|u64::from(*v)).product()}
    fn mip_start(&self,mip:u32)->u64{(0..mip).map(|m|self.tiles_at(m)).sum()}
    fn per_layer(&self)->u64{self.mip_start(self.mips)}
    fn linear_start(&self,input:&[u32;9])->u64{
        let mip=input[3]%self.mips;let grid=self.grid(mip);
        u64::from(input[3]/self.mips)*self.per_layer()+self.mip_start(mip)+u64::from(input[0])+u64::from(grid[0])*(u64::from(input[1])+u64::from(grid[1])*u64::from(input[2]))
    }
    fn location(&self,input:&[u32;9],n:u32)->(u32,[u32;3]){
        if input[5]!=0 {
            let x=n%input[6];let y=(n/input[6])%input[7];let z=n/input[6]/input[7];
            if self.layers>1{return(input[3]+z*self.mips,[input[0]+x,input[1]+y,0]);}
            (input[3],[input[0]+x,input[1]+y,input[2]+z])
        }else{
            let at=self.linear_start(input)+u64::from(n);let layer=at/self.per_layer();let mut at=at%self.per_layer();let mut mip=0;
            while at>=self.tiles_at(mip){at-=self.tiles_at(mip);mip+=1;}
            let grid=self.grid(mip);
            ((layer as u32)*self.mips+mip,[(at%u64::from(grid[0]))as u32,((at/u64::from(grid[0]))%u64::from(grid[1]))as u32,(at/u64::from(grid[0])/u64::from(grid[1]))as u32])
        }
    }
    fn validate(&self,input:&[u32;9])->Result<u32,i32>{
        if input[5]>1 || input[3]>=self.layers*self.mips{return Err(INVALID);}
        let grid=self.grid(input[3]%self.mips);
        if input[0]>=grid[0] || input[1]>=grid[1] || input[2]>=grid[2]{return Err(INVALID);}
        if input[5]!=0 {
            let count=input[6].checked_mul(input[7]).and_then(|v|v.checked_mul(input[8])).filter(|n|*n!=0).ok_or(INVALID)?;
            let depth_limit=if self.layers>1{self.layers-input[3]/self.mips}else{grid[2]-input[2]};
            if input[6]>grid[0]-input[0] || input[7]>grid[1]-input[1] || input[8]>depth_limit{return Err(INVALID);}
            Ok(count)
        }else{
            let available=self.per_layer()*u64::from(self.layers)-self.linear_start(input);
            if input[4]==0 || u64::from(input[4])>available{return Err(INVALID);}Ok(input[4])
        }
    }
    fn footprint(&self,input:&[u32;9],n:u32,buffer_offset:u64)->ImageReadbackFootprint{
        let(subresource,t)=self.location(input,n);let extent=self.extent_at(subresource%self.mips);let xyz=[t[0]*self.tile[0],t[1]*self.tile[1],t[2]*self.tile[2]];
        let (bw,bh,bytes)=native_images::formats::copy_geometry(self.format).unwrap();let row_pitch=self.tile[0]/bw*bytes*self.samples;
        ImageReadbackFootprint{offset:buffer_offset+u64::from(n)*TILE_BYTES,source_subresource:u64::from(subresource),row_pitch,slice_pitch:row_pitch*(self.tile[1]/bh),
            width:self.tile[0].min(extent[0]-xyz[0]),height:self.tile[1].min(extent[1]-xyz[1]),depth:self.tile[2].min(extent[2]-xyz[2]),format:self.format,
            destination_x:xyz[0],destination_y:xyz[1],destination_z:xyz[2],reserved:0}
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_tile_packing(device:usize,cookie:u64,resource:usize,resource_cookie:u64)->i32{
    let image=match native_images::retain_recorded_image(device,cookie,resource,resource_cookie){Ok(v)=>v,Err(e)=>return e};
    let result=Layout::new(&image);native_images::release_initialized_image(image);match result{Ok(_)=>0,Err(e)=>e}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_tiles_record(storage:usize,cookie:u64,resource:usize,resource_cookie:u64,
    buffer:usize,buffer_cookie:u64,buffer_offset:u64,upload:u32,input:*const[u32;9])->i32{
    if input.is_null() || upload>1 || buffer_offset%TILE_BYTES!=0{return INVALID;}
    let input=unsafe{input.read_unaligned()};
    let parent=with_registry(|r|{let list=&r.lists[r.list(storage,cookie).ok_or(INVALID)?];
        if list.operating{return Err(BUSY);}if !public_work_stream(list)||list.phase!=Phase::Recording{return Err(INVALID);}
        Ok((list.device,list.device_cookie))});
    let(device,device_cookie)=match parent{Ok(v)=>v,Err(e)=>return e};
    let image=match native_images::retain_recorded_image(device,device_cookie,resource,resource_cookie){Ok(v)=>v,Err(e)=>return e};
    let layout=if image.logical(){Layout::new(&image)}else{Err(INVALID)};native_images::release_initialized_image(image);
    let layout=match layout{Ok(v)=>v,Err(e)=>return e};let count=match layout.validate(&input){Ok(v)=>v,Err(e)=>return e};
    let mut extent=native_resources::Extent::default();let status=unsafe{native_resources::ql_dx12_native_resources_extent(device,device_cookie,buffer,buffer_cookie,&mut extent)};
    if status<0{return status;}
    if buffer_offset.checked_add(u64::from(count)*TILE_BYTES).is_none_or(|end|end>extent.resource_bytes){return INVALID;}
    for n in 0..count {
        let status=record_texture_transfer(storage,cookie,resource,resource_cookie,buffer,buffer_cookie,layout.footprint(&input,n,buffer_offset),upload!=0,2+layout.samples.trailing_zeros());
        if status<0{return status;}
    }
    0
}
