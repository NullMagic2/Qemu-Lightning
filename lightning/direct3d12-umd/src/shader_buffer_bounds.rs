//! Bounded buffer views and empty sampled-image reads for native shaders. A read-only set1/binding0
//! contains (base DWORD bias, logical DWORD count) for each set0 root binding.
//! Typed texel views use (component map + missing-channel defaults, element count).
//! Storage texel views use (element bias + high-nibble defaults, element count).
//! Non-null OOB reads preserve format defaults; unbound views remain all-zero.
//! Every scalar storage access is checked before adding its binding-alignment
//! bias. The original buffers remain shared across aliased UAV views.
use super::shader_contract::MAX_OUTPUT;

pub(super) fn instrument(bytes: &[u8], mask: u64,mixed_arrays:u64,image_mask:u64,storage_image_mask:u64) -> Option<(Vec<u8>, u32)> {
    if mask == 0 || bytes.len() < 20 || bytes.len() % 4 != 0 { return None; }
    let w: Vec<u32> = bytes.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
    let mut annotations = w.len();
    let mut functions = w.len();
    let mut uint = 0;let mut float=0;let mut image_variables=Vec::new();
    let mut boolean = 0;
    let mut existing_vec2=0;
    let mut bindings = Vec::new();
    let mut sets = Vec::new();
    let mut variables = Vec::new();
    let mut zeros = Vec::new();
    let mut pointers=Vec::new();let mut arrays=Vec::new();let mut variable_types=Vec::new();let mut nonuniform=Vec::new();
    let mut at = 5;
    while at < w.len() {
        let n = (w[at] >> 16) as usize;let op = w[at] & 65535;
        if n == 0 || n > w.len() - at { return None; }
        if matches!(op, 19..=39) { annotations = annotations.min(at); }
        if op == 54 { functions = functions.min(at); }
        if op == 21 && n == 4 && w[at+2] == 32 && w[at+3] == 0 { uint = w[at+1]; }
        if op==22&&n==3&&w[at+2]==32{float=w[at+1];}
        if op == 20 && n == 2 { boolean = w[at+1]; }
        if op == 23 && n == 4 && w[at+2] == uint && w[at+3] == 2 { existing_vec2=w[at+1]; }
        if op==71 && n==3 && w[at+2]==5300{nonuniform.push(w[at+1]);}
        if op == 71 && n == 4 {
            if w[at+2] == 33 { bindings.push((w[at+1], w[at+3])); }
            if w[at+2] == 34 { sets.push((w[at+1], w[at+3])); }
        }
        if op==32 && n==4{pointers.push((w[at+1],w[at+3]));}
        if op==28 && n==4{arrays.push(w[at+1]);}
        if op == 59 && n >= 4 && w[at+3] == 2 { variables.push(w[at+2]);variable_types.push((w[at+2],w[at+1])); }
        if op==59&&n>=4&&w[at+3]==0{image_variables.push(w[at+2]);variable_types.push((w[at+2],w[at+1]));}
        if op == 43 && n == 4 && w[at+3] == 0 { zeros.push(w[at+2]); }
        at += n;
    }
    if (uint == 0 && image_mask==0 && storage_image_mask==0 && !bindings.iter().any(|&(_,b)|b>=64&&b<256)) || functions == w.len() || annotations >= functions { return None; }
    let resources: Vec<(u32,u32)> = bindings.iter().copied().filter(|(id,b)|
        *b<128 && *b==(*b%64)+if mixed_arrays&(1u64<<(*b%64))!=0{64}else{0} && mask&(1u64<<(*b%64))!=0 && sets.contains(&(*id,0)) && variables.contains(id)).collect();
    let is_array=|variable:u32|variable_types.iter().find(|&&(v,_)|v==variable).and_then(|&(_,p)|pointers.iter().find(|&&(id,_)|id==p)).is_some_and(|&(_,value)|arrays.contains(&value));
    let counters:Vec<(u32,u32)>=bindings.iter().copied().filter(|(v,b)|*b>=128&&*b<192&&mask&(1u64<<(*b-128))!=0&&sets.contains(&(*v,0))&&variables.contains(v)&&is_array(*v)).collect();
    let image_resources:Vec<(u32,u32)>=bindings.iter().copied().filter(|(id,b)|*b<64&&image_mask&(1u64<<b)!=0&&sets.contains(&(*id,0))&&image_variables.contains(id)).collect();
    let storage_image_resources:Vec<(u32,u32)>=bindings.iter().copied().filter(|(v,b)|*b<64&&storage_image_mask&(1u64<<b)!=0&&sets.contains(&(*v,0))&&image_variables.contains(v)).collect();
    let texel_resources:Vec<(u32,u32)>=bindings.iter().copied().filter(|(v,b)|*b>=192&&*b<256&&mask&(1u64<<(*b%64))!=0&&sets.contains(&(*v,0))&&image_variables.contains(v)).collect();
    let uav_texel_resources:Vec<(u32,u32)>=bindings.iter().copied().filter(|(v,b)|*b>=64&&*b<128&&mask&(1u64<<(*b%64))!=0&&sets.contains(&(*v,0))&&image_variables.contains(v)).collect();
    let sampler_resources:Vec<(u32,u32)>=bindings.iter().copied().filter(|(id,b)|*b<64&&mask&(1u64<<b)!=0&&(image_mask|storage_image_mask)&(1u64<<b)==0&&sets.contains(&(*id,0))&&image_variables.contains(id)).collect();
    if resources.is_empty()&&counters.is_empty()&&image_resources.is_empty()&&texel_resources.is_empty()&&uav_texel_resources.is_empty()&&storage_image_resources.is_empty(){return None;}
    let mut image_origins:Vec<(u32,u32,Option<u32>)>=image_resources.iter().filter(|&&(v,_)|!is_array(v)).map(|&(v,b)|(v,b,None)).collect();
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;
        if matches!(op,65|66)&&n==5{if let Some(&(_,binding))=image_resources.iter().find(|&&(v,_)|v==w[at+3]&&is_array(v)){image_origins.push((w[at+2],binding,Some(w[at+4])));}}
        if matches!(op,61|83|86|100)&&n>=4{if let Some(&(_,binding,index))=image_origins.iter().find(|&&(v,_,_)|v==w[at+3]){image_origins.push((w[at+2],binding,index));}}
        at+=n;
    }
    let mut storage_image_origins:Vec<(u32,u32,Option<u32>)>=storage_image_resources.iter().filter(|&&(v,_)|!is_array(v)).map(|&(v,b)|(v,b,None)).collect();
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;
        if matches!(op,65|66)&&n==5{if let Some(&(_,binding))=storage_image_resources.iter().find(|&&(v,_)|v==w[at+3]&&is_array(v)){storage_image_origins.push((w[at+2],binding,Some(w[at+4])));}}
        if matches!(op,61|83)&&n>=4{if let Some(&(_,binding,index))=storage_image_origins.iter().find(|&&(v,_,_)|v==w[at+3]){storage_image_origins.push((w[at+2],binding,index));}}
        at+=n;
    }
    let mut texel_origins:Vec<(u32,u32,Option<u32>)>=texel_resources.iter().filter(|&&(v,_)|!is_array(v)).map(|&(v,b)|(v,b,None)).collect();
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;
        if matches!(op,65|66)&&n==5{if let Some(&(_,binding))=texel_resources.iter().find(|&&(v,_)|v==w[at+3]&&is_array(v)){texel_origins.push((w[at+2],binding,Some(w[at+4])));}}
        if matches!(op,61|83)&&n>=4{if let Some(&(_,binding,index))=texel_origins.iter().find(|&&(v,_,_)|v==w[at+3]){texel_origins.push((w[at+2],binding,index));}}
        at+=n;
    }
    let mut uav_texel_origins:Vec<(u32,u32,Option<u32>)>=uav_texel_resources.iter().filter(|&&(v,_)|!is_array(v)).map(|&(v,b)|(v,b,None)).collect();
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;
        if matches!(op,65|66)&&n==5{if let Some(&(_,binding))=uav_texel_resources.iter().find(|&&(v,_)|v==w[at+3]&&is_array(v)){uav_texel_origins.push((w[at+2],binding,Some(w[at+4])));}}
        if matches!(op,61|83)&&n>=4{if let Some(&(_,binding,index))=uav_texel_origins.iter().find(|&&(v,_,_)|v==w[at+3]){uav_texel_origins.push((w[at+2],binding,index));}}
        at+=n;
    }
    let mut sampler_origins:Vec<(u32,u32,Option<u32>)>=sampler_resources.iter().filter(|&&(v,_)|!is_array(v)).map(|&(v,b)|(v,b,None)).collect();
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;
        if matches!(op,65|66)&&n==5{if let Some(&(_,binding))=sampler_resources.iter().find(|&&(v,_)|v==w[at+3]&&is_array(v)){sampler_origins.push((w[at+2],binding,Some(w[at+4])));}}
        let source=if op==86&&n==5{Some(w[at+4])}else if matches!(op,61|83)&&n>=4{Some(w[at+3])}else{None};
        if let Some(source)=source{if let Some(&(_,binding,index))=sampler_origins.iter().find(|q|q.0==source){sampler_origins.push((w[at+2],binding,index));}}
        at+=n;
    }
    let mut counter_pointers=Vec::new();
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;
        if op==65&&n==7&&zeros.contains(&w[at+5])&&zeros.contains(&w[at+6]){if let Some(&(_,binding))=counters.iter().find(|&&(v,_)|v==w[at+3]){counter_pointers.push((w[at+2],binding-128,w[at+4],w[at+3],w[at+1]));}}
        at+=n;
    }
    // A descriptor access may first obtain a pointer to its buffer block.
    // Preserve that SSA origin for subsequent member accesses and ArrayLength.
    let mut origins:Vec<(u32,u32,Option<u32>)>=resources.iter().filter(|&&(v,_)|!is_array(v)).map(|&(v,b)|(v,b,None)).collect();
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;
        if matches!(op,65|66)&&n==5{if let Some(&(_,binding))=resources.iter().find(|&&(v,_)|v==w[at+3]&&is_array(v)){origins.push((w[at+2],binding,Some(w[at+4])));}}
        if op==83&&n==4{if let Some(&(_,binding,index))=origins.iter().find(|&&(v,_,_)|v==w[at+3]){origins.push((w[at+2],binding,index));}}
        at+=n;
    }
    // DXBC may combine adjacent raw loads after a marked array access.
    // Keep all pointers from that descriptor binding nonuniform, including
    // the final scalar access chains required by Vulkan's SSBO contract.
    let nonuniform_bindings:Vec<u32>=origins.iter().filter(|&&(v,_,index)|nonuniform.contains(&v)||index.is_some_and(|i|nonuniform.contains(&i))).map(|&(_,b,_)|b).collect();
    let mut extra_nonuniform=Vec::new();
    for &(variable,binding,_) in &origins{if nonuniform_bindings.contains(&binding)&&!nonuniform.contains(&variable){extra_nonuniform.push(variable);}}
    at=5;while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;if matches!(op,65|66)&&n>=5&&origins.iter().any(|&(v,b,_)|v==w[at+3]&&nonuniform_bindings.contains(&b))&&!nonuniform.contains(&w[at+2]){extra_nonuniform.push(w[at+2]);}at+=n;}
    let mut image_reads=ImageReadTypes::new(&w);
    let mut loops=Vec::new();let mut read_blocks=Vec::new();let mut label=0;at=5;
    while at<w.len(){let n=(w[at]>>16)as usize;let op=w[at]&65535;if op==248{label=w[at+1];}if op==246{loops.push((label,w[at..at+n].to_vec()));}if matches!(op,87..=90|95..=99|103|104|106|107)&&n>=4&&(image_origins.iter().any(|q|q.0==w[at+3])||texel_origins.iter().any(|q|q.0==w[at+3])||uav_texel_origins.iter().any(|q|q.0==w[at+if op==99{1}else{3}])||storage_image_origins.iter().any(|q|q.0==w[at+if op==99{1}else{3}])){read_blocks.push(label);}at+=n;}
    loops.retain(|q|read_blocks.contains(&q.0));
    let mut block_ends:Vec<(u32,u32)>=Vec::new();let mut original_label=0;let mut loop_pending=false;
    let mut next = w[3];
    let mut id = || { let value = next;next += 1;value };
    let uint_new=uint==0;if uint_new{uint=id();}
    let float_zero=if image_resources.is_empty()||float==0{0}else{id()};
    let bool_new = boolean == 0;if bool_new { boolean = id(); }
    let new_vec2=existing_vec2==0;let vec2 = if new_vec2 { id() } else { existing_vec2 };let array = id();let structure = id();let pointer = id();let vector_pointer = id();let metadata = id();let zero = id();let sentinel = id();let one=id();
    let mut constant_bindings:Vec<u32>=resources.iter().map(|&(_,b)|b).collect();for &(_,b) in &counters{if !constant_bindings.contains(&(b-128)){constant_bindings.push(b-128);}}
    for &(_,b) in &image_resources{if !constant_bindings.contains(&b){constant_bindings.push(b);}}
    for &(_,b) in &texel_resources{if !constant_bindings.contains(&b){constant_bindings.push(b);}}
    for &(_,b) in &storage_image_resources{if !constant_bindings.contains(&b){constant_bindings.push(b);}}
    for &(_,b) in &uav_texel_resources{if !constant_bindings.contains(&b){constant_bindings.push(b);}}
    for &(_,b) in &sampler_resources{if !constant_bindings.contains(&b){constant_bindings.push(b);}}
    let constants:Vec<(u32,u32)>=constant_bindings.into_iter().map(|b|(b,id())).collect();
    let mut declarations = Vec::new();
    if uint_new{declarations.extend_from_slice(&[0x40015,uint,32,0]);}
    if float_zero!=0{declarations.extend_from_slice(&[0x4002b,float,float_zero,0]);}
    if bool_new { declarations.extend_from_slice(&[0x20014,boolean]); }
    if new_vec2 { declarations.extend_from_slice(&[0x40017,vec2,uint,2]); }
    declarations.extend_from_slice(&[0x3001d,array,vec2,0x3001e,structure,array,0x40020,pointer,2,structure,0x40020,vector_pointer,2,vec2,0x4003b,pointer,metadata,2,0x4002b,uint,zero,0,0x4002b,uint,sentinel,0x3fffffff,0x4002b,uint,one,1]);
    for &(binding,constant) in &constants { declarations.extend_from_slice(&[0x4002b,uint,constant,binding%64]); }
    let decorations = [0x40047,array,6,8,0x30047,structure,3,0x50048,structure,0,35,0,0x40047,metadata,34,1,0x40047,metadata,33,0,0x30047,metadata,24];
    let mut out = Vec::new();out.try_reserve(w.len()+declarations.len()+decorations.len()+128).ok()?;
    out.extend_from_slice(&w[..5]);
    let mut transformed = 0;let mut counter_nonuniform=Vec::new();
    at = 5;
    while at < w.len() {
        if at == annotations { out.extend_from_slice(&decorations);for &variable in &extra_nonuniform{out.extend_from_slice(&[0x30047,variable,5300]);} }

        let n = (w[at] >> 16) as usize;let op = w[at] & 65535;
        if op==248 {original_label=w[at+1];loop_pending=loops.iter().any(|q|q.0==original_label);}
        else if loop_pending && !matches!(op,245|8|317){
            let body=id();out.extend_from_slice(&loops.iter().find(|q|q.0==original_label)?.1);
            out.extend_from_slice(&[0x200f9,body,0x200f8,body]);block_ends.push((original_label,body));loop_pending=false;
        }
        if op==246 && loops.iter().any(|q|q.0==original_label){at+=n;continue;}
        if matches!(op,60|98|99|104|106|107)&&n>=4{
            let image=w[at+if op==99{1}else{3}];
            if let Some(&(_,binding,descriptor))=storage_image_origins.iter().find(|q|q.0==image){
                let constant=constants.iter().find(|q|q.0==binding)?.1;
                let dp=id();let directory=id();let base=id();
                out.extend_from_slice(&[0x60041,vector_pointer,dp,metadata,zero,constant,0x4003d,vec2,directory,dp,0x50051,uint,base,directory,0]);
                let coordinate=if let Some(index)=descriptor{ImageReadTypes::operation(128,uint,&[base,index],&mut out,&mut id)}else{base};
                let p=id();let entry=id();let low=id();let high=id();
                out.extend_from_slice(&[0x60041,vector_pointer,p,metadata,zero,coordinate,0x4003d,vec2,entry,p,0x50051,uint,low,entry,0,0x50051,uint,high,entry,1]);
                let merge=if matches!(op,104|106|107){
                    Some(image_reads.query(&w[at..at+n],zero,low,high,uint,boolean,zero,one,true,&mut out,&mut declarations,&mut id)?)
                }else{
                    let coordinate_at=if op==99{2}else{4};let original=w[at+coordinate_at];
                    let (valid,scalar,components)=image_reads.storage_coordinate(image,original,low,high,uint,boolean,zero,one,&mut out,&mut declarations,&mut id)?;
                    if op==60{
                        // The selected robust image contract supplies zero/discard
                        // for an invalid atomic address,including a null view.
                        let sentinel=ImageReadTypes::constant(scalar,0x3fff_ffff,&mut declarations,&mut id);
                        let selected:Vec<u32>=components.into_iter().map(|v|ImageReadTypes::operation(169,scalar,&[valid,v,sentinel],&mut out,&mut id)).collect();
                        let coordinate=if selected.len()==1{selected[0]}else{ImageReadTypes::operation(80,image_reads.value_type(original)?,&selected,&mut out,&mut id)};
                        out.extend_from_slice(&w[at..at+coordinate_at]);out.push(coordinate);out.extend_from_slice(&w[at+coordinate_at+1..at+n]);None
                    }else if op==99{
                        let body=id();let merge=id();out.extend_from_slice(&[0x300f7,merge,0,0x400fa,valid,body,merge,0x200f8,body]);
                        out.extend_from_slice(&w[at..at+n]);out.extend_from_slice(&[0x200f9,merge,0x200f8,merge]);Some(merge)
                    }else{
                        let empty=ImageReadTypes::operation(168,boolean,&[valid],&mut out,&mut id);
                        let mask=ImageReadTypes::constant(uint,15,&mut declarations,&mut id);
                        let defaults=ImageReadTypes::operation(199,uint,&[high,mask],&mut out,&mut id);
                        let shift=ImageReadTypes::constant(uint,16,&mut declarations,&mut id);
                        let defaults=ImageReadTypes::operation(196,uint,&[defaults,shift],&mut out,&mut id);
                        let identity=ImageReadTypes::constant(uint,0x1688,&mut declarations,&mut id);
                        let mapping=ImageReadTypes::operation(197,uint,&[defaults,identity],&mut out,&mut id);
                        Some(image_reads.typed_read(&w[at..at+n],empty,mapping,uint,boolean,zero,one,&mut out,&mut declarations,&mut id)?)
                    }
                };
                if let Some(merge)=merge{if let Some(q)=block_ends.iter_mut().find(|q|q.0==original_label){q.1=merge;}else{block_ends.push((original_label,merge));}}
                transformed+=1;at+=n;continue;
            }
        }
        if matches!(op,60|98|99|104)&&n>=4{
            let image=w[at+if op==99{1}else{3}];
            if let Some(&(_,binding,descriptor))=uav_texel_origins.iter().find(|q|q.0==image){
                let constant=constants.iter().find(|q|q.0==binding)?.1;
                let dp=id();let directory=id();let base=id();
                out.extend_from_slice(&[0x60041,vector_pointer,dp,metadata,zero,constant,0x4003d,vec2,directory,dp,0x50051,uint,base,directory,0]);
                let coordinate=if let Some(index)=descriptor{let value=id();out.extend_from_slice(&[0x50080,uint,value,base,index]);value}else{base};
                let p=id();let entry=id();let length=id();
                out.extend_from_slice(&[0x60041,vector_pointer,p,metadata,zero,coordinate,0x4003d,vec2,entry,p,0x50051,uint,length,entry,1]);
                if op==104{
                    out.extend_from_slice(&[0x40000|if w[at+1]==uint{83}else{124},w[at+1],w[at+2],length]);
                }else{
                    let coordinate_at=if op==99{2}else{4};
                    let original=*w.get(at+coordinate_at)?;let coordinate_type=image_reads.value_type(original)?;
                    let index=if coordinate_type==uint{original}else{ImageReadTypes::operation(124,uint,&[original],&mut out,&mut id)};
                    let valid=ImageReadTypes::operation(176,boolean,&[index,length],&mut out,&mut id);
                    let flags=ImageReadTypes::operation(81,uint,&[entry,0],&mut out,&mut id);
                    let bias_mask=ImageReadTypes::constant(uint,0x0fff_ffff,&mut declarations,&mut id);
                    let bias=ImageReadTypes::operation(199,uint,&[flags,bias_mask],&mut out,&mut id);
                    let adjusted=ImageReadTypes::operation(128,uint,&[index,bias],&mut out,&mut id);
                    let adjusted=if op==60{ImageReadTypes::operation(169,uint,&[valid,adjusted,sentinel],&mut out,&mut id)}else{adjusted};
                    let adjusted=if coordinate_type==uint{adjusted}else{ImageReadTypes::operation(124,coordinate_type,&[adjusted],&mut out,&mut id)};
                    let mut instruction=w[at..at+n].to_vec();instruction[coordinate_at]=adjusted;
                    if op==60{
                        // R32 image atomics retain their image memory semantics.
                        // Robust texel-buffer access discards the sentinel address.
                        out.extend_from_slice(&instruction);
                    }else{
                        let merge=if op==99{
                            let body=id();let merge=id();out.extend_from_slice(&[0x300f7,merge,0,0x400fa,valid,body,merge,0x200f8,body]);
                            out.extend_from_slice(&instruction);out.extend_from_slice(&[0x200f9,merge,0x200f8,merge]);merge
                        }else{
                            let empty=ImageReadTypes::operation(168,boolean,&[valid],&mut out,&mut id);
                            let twelve=ImageReadTypes::constant(uint,12,&mut declarations,&mut id);
                            let defaults=ImageReadTypes::operation(194,uint,&[flags,twelve],&mut out,&mut id);
                            let default_mask=ImageReadTypes::constant(uint,0xf0000,&mut declarations,&mut id);
                            let defaults=ImageReadTypes::operation(199,uint,&[defaults,default_mask],&mut out,&mut id);
                            let identity=ImageReadTypes::constant(uint,0x1688,&mut declarations,&mut id);
                            let mapping=ImageReadTypes::operation(197,uint,&[defaults,identity],&mut out,&mut id);
                            image_reads.typed_read(&instruction,empty,mapping,uint,boolean,zero,one,&mut out,&mut declarations,&mut id)?
                        };
                        if let Some(q)=block_ends.iter_mut().find(|q|q.0==original_label){q.1=merge;}else{block_ends.push((original_label,merge));}
                    }
                }
                transformed+=1;at+=n;continue;
            }
        }
        if matches!(op,95|104)&&n>=4{
            if let Some(&(_,binding,descriptor))=texel_origins.iter().find(|q|q.0==w[at+3]){
                let constant=constants.iter().find(|q|q.0==binding)?.1;
                let dp=id();let directory=id();let base=id();
                out.extend_from_slice(&[0x60041,vector_pointer,dp,metadata,zero,constant,0x4003d,vec2,directory,dp,0x50051,uint,base,directory,0]);
                let coordinate=if let Some(index)=descriptor{let value=id();out.extend_from_slice(&[0x50080,uint,value,base,index]);value}else{base};
                let p=id();let entry=id();let length=id();
                out.extend_from_slice(&[0x60041,vector_pointer,p,metadata,zero,coordinate,0x4003d,vec2,entry,p,0x50051,uint,length,entry,1]);
                if op==104{
                    out.extend_from_slice(&[0x40000|if w[at+1]==uint{83}else{124},w[at+1],w[at+2],length]);
                }else{
                    if n<5{return None;}
                    let original=w[at+4];
                    let index=if image_reads.value_type(original)?==uint{original}else{ImageReadTypes::operation(124,uint,&[original],&mut out,&mut id)};
                    let empty=ImageReadTypes::operation(174,boolean,&[index,length],&mut out,&mut id);
                    let mapping=ImageReadTypes::operation(81,uint,&[entry,0],&mut out,&mut id);
                    let merge=image_reads.typed_read(&w[at..at+n],empty,mapping,uint,boolean,zero,one,&mut out,&mut declarations,&mut id)?;
                    if let Some(q)=block_ends.iter_mut().find(|q|q.0==original_label){q.1=merge;}else{block_ends.push((original_label,merge));}
                }
                transformed+=1;at+=n;continue;
            }
        }
        if matches!(op,87..=90|95..=97|103..=107)&&n>=4{
            if let Some(&(_,binding,descriptor))=image_origins.iter().find(|&&(v,_,_)|v==w[at+3]){
                let constant=constants.iter().find(|&&(b,_)|b==binding)?.1;
                let dp=id();let directory=id();let base=id();
                out.extend_from_slice(&[0x60041,vector_pointer,dp,metadata,zero,constant,0x4003d,vec2,directory,dp,0x50051,uint,base,directory,0]);
                let coordinate=if let Some(index)=descriptor{let value=id();out.extend_from_slice(&[0x50080,uint,value,base,index]);value}else{base};
                let p=id();let entry=id();let flags=id();let bit=id();let empty=id();
                out.extend_from_slice(&[0x60041,vector_pointer,p,metadata,zero,coordinate,0x4003d,vec2,entry,p,0x50051,uint,flags,entry,0,0x500c7,uint,bit,flags,one,0x500ab,boolean,empty,bit,zero]);
                if op==105{
                    let &(_,sampler,index)=sampler_origins.iter().find(|q|q.0==w[at+3])?;
                    let constant=constants.iter().find(|q|q.0==sampler)?.1;
                    let dp=id();let directory=id();let base=id();
                    out.extend_from_slice(&[0x60041,vector_pointer,dp,metadata,zero,constant,0x4003d,vec2,directory,dp,0x50051,uint,base,directory,0]);
                    let coordinate=if let Some(index)=index{let value=id();out.extend_from_slice(&[0x50080,uint,value,base,index]);value}else{base};
                    let p=id();let sampler_entry=id();let sampler_low=id();let bias=id();let high=id();
                    out.extend_from_slice(&[0x60041,vector_pointer,p,metadata,zero,coordinate,0x4003d,vec2,sampler_entry,p,
                        0x50051,uint,sampler_low,sampler_entry,0,0x50051,uint,bias,sampler_entry,1,0x50051,uint,high,entry,1]);
                    let (raw,ready)=image_reads.empty_lod(&w[at..at+n],flags,high,sampler_low,bias,uint,float,boolean,zero,one,&mut out,&mut declarations,&mut id)?;
                    let condition=id();let query=id();let clamped=id();let unclamped=id();let selected=id();let selected_raw=id();
                    // The query stays outside metadata-dependent control flow. Empty
                    // descriptors are physically null, so it accesses no backing image.
                    out.extend_from_slice(&[0x500a7,boolean,condition,empty,ready,w[at],w[at+1],query,w[at+3],w[at+4],
                        0x50051,float,clamped,query,0,0x50051,float,unclamped,query,1,0x600a9,float,selected,empty,float_zero,clamped,
                        0x600a9,float,selected_raw,condition,raw,unclamped,0x50050,w[at+1],w[at+2],selected,selected_raw]);
                }else{
                    let defaults=id();out.extend_from_slice(&[0x50051,uint,defaults,entry,1]);
                    let merge=if matches!(op,103|104|106|107){
                        image_reads.query(&w[at..at+n],empty,flags,defaults,uint,boolean,zero,one,false,&mut out,&mut declarations,&mut id)?
                    }else{
                    let comparison=if matches!(op,89|90|97){
                        let &(_,sampler,index)=sampler_origins.iter().find(|q|q.0==w[at+3])?;
                        let constant=constants.iter().find(|q|q.0==sampler)?.1;
                        let dp=id();let directory=id();let base=id();
                        out.extend_from_slice(&[0x60041,vector_pointer,dp,metadata,zero,constant,0x4003d,vec2,directory,dp,0x50051,uint,base,directory,0]);
                        let coordinate=if let Some(index)=index{let value=id();out.extend_from_slice(&[0x50080,uint,value,base,index]);value}else{base};
                        let p=id();let data=id();let function=id();
                        out.extend_from_slice(&[0x60041,vector_pointer,p,metadata,zero,coordinate,0x4003d,vec2,data,p,0x50051,uint,function,data,0]);Some(function)
                    }else{None};
                    let divergent=descriptor.is_some_and(|index|!image_reads.constants.contains(&index));
                    image_reads.read(&w[at..at+n],divergent,empty,defaults,comparison,uint,boolean,zero,one,&mut out,&mut declarations,&mut id)?
                    };
                    if let Some(q)=block_ends.iter_mut().find(|q|q.0==original_label){q.1=merge;}else{block_ends.push((original_label,merge));}
                }
                transformed+=1;at+=n;continue;
            }
        }
        if matches!(op,232|233)&&n==6{if let Some(&(_,binding,descriptor,variable,scalar_pointer))=counter_pointers.iter().find(|&&(p,_,_,_,_)|p==w[at+3]){
            let constant=constants.iter().find(|&&(b,_)|b==binding)?.1;
            let dp=id();let directory=id();let base=id();let count=id();let first=id();let coordinate=id();let p=id();let presence=id();let missing=id();let condition=id();
            out.extend_from_slice(&[0x60041,vector_pointer,dp,metadata,zero,constant,0x4003d,vec2,directory,dp,0x50051,uint,base,directory,0,0x50051,uint,count,directory,1,0x50080,uint,first,base,count,0x50080,uint,coordinate,first,descriptor,0x60041,vector_pointer,p,metadata,zero,coordinate,0x4003d,vec2,presence,p,0x50051,uint,missing,presence,0,0x500aa,boolean,condition,missing,one]);
            let body=id();let merge=id();let fault=id();let ignored=id();
            out.extend_from_slice(&[0x300f7,merge,0,0x400fa,condition,body,merge,0x200f8,body,0x70041,scalar_pointer,fault,variable,descriptor,zero,one,0x700f1,uint,ignored,fault,w[at+4],w[at+5],one,0x200f9,merge,0x200f8,merge]);
            if nonuniform.contains(&w[at+3])||nonuniform.contains(&descriptor){counter_nonuniform.push(fault);}
            transformed+=1;
        }}
        let target=if (matches!(op,65|66)&&n==6)||(op==68&&n==5){origins.iter().find(|&&(v,_,_)|v==w[at+3]).map(|&(_,b,index)|(b,index))}
            else if matches!(op,65|66)&&n==7{resources.iter().find(|&&(v,_)|v==w[at+3]&&is_array(v)).map(|&(_,b)|(b,Some(w[at+4])))}else{None};
        if let Some((binding,descriptor))=target {
            let constant=constants.iter().find(|(b,_)|*b==binding)?.1;
            // The first64 vectors are a binding directory. Buffer elements
            // follow it, so stages with different array uses share one layout.
            let directory_ptr=id();let directory=id();let base=id();
            out.extend_from_slice(&[0x60041,vector_pointer,directory_ptr,metadata,zero,constant,0x4003d,vec2,directory,directory_ptr,0x50051,uint,base,directory,0]);
            let coordinate=if let Some(descriptor)=descriptor{let coordinate=id();out.extend_from_slice(&[0x50080,uint,coordinate,base,descriptor]);coordinate}else{base};
            let ptr = id();let bounds = id();
            out.extend_from_slice(&[0x60041,vector_pointer,ptr,metadata,zero,coordinate,0x4003d,vec2,bounds,ptr]);
            if op == 68 {
                if w[at+1] != uint || w[at+4] != 0 { return None; }
                out.extend_from_slice(&[0x50051,uint,w[at+2],bounds,1]);
            } else {
                if !zeros.contains(&w[at+n-2]) { return None; }
                let bias = id();let length = id();let valid = id();let adjusted = id();let selected = id();
                out.extend_from_slice(&[0x50051,uint,bias,bounds,0,0x50051,uint,length,bounds,1,0x500b0,boolean,valid,w[at+n-1],length,0x50080,uint,adjusted,w[at+n-1],bias,0x600a9,uint,selected,valid,adjusted,sentinel]);
                // An out-of-range index deliberately forms an ordinary robust
                // access, so an upstream InBounds promise cannot survive it.
                out.push(((n as u32)<<16)|65);out.extend_from_slice(&w[at+1..at+n-1]);out.push(selected);
            }
            transformed += 1;
        } else { out.extend_from_slice(&w[at..at+n]); }
        at += n;
    }
    drop(id);
    if (transformed == 0 && image_resources.is_empty()) || out.len() > MAX_OUTPUT / 4 || next > 0x3fffff { return None; }
    let mut function_at=5;while function_at<out.len()&&out[function_at]&65535!=54{function_at+=(out[function_at]>>16)as usize;}
    out.splice(function_at..function_at,declarations);
    if !image_reads.imports.is_empty(){let mut i=5;while i<out.len()&&out[i]&65535!=14{i+=(out[i]>>16)as usize;}out.splice(i..i,image_reads.imports);}
    let mut i=5;while i<out.len(){let n=(out[i]>>16)as usize;if out[i]&65535==245{for j in (i+4..i+n).step_by(2){if let Some(q)=block_ends.iter().find(|q|q.0==out[j]){out[j]=q.1;}}}i+=n;}
    for variable in counter_nonuniform{out.splice(annotations..annotations,[0x30047,variable,5300]);}
    if out.len()>MAX_OUTPUT/4{return None;}
    out = local_sampled_images(&out, &mut next)?;
    if out.len()>MAX_OUTPUT/4 || next>0x3fffff{return None;}
    out[3] = next;
    let mut result = Vec::new();result.try_reserve_exact(out.len()*4).ok()?;
    for word in out { result.extend_from_slice(&word.to_le_bytes()); }
    Some((result,metadata))
}

// Image reads branch around empty views. Compute implicit gradients before the
// branch so a per-descriptor flag cannot introduce divergent derivatives.
struct ImageReadTypes {
    types: Vec<(u32, u32, Vec<u32>)>,
    values: Vec<(u32, u32)>,
    constants: Vec<u32>,
    glsl: u32,
    imports: Vec<u32>,
}
impl ImageReadTypes {
    fn new(words: &[u32]) -> Self {
        let mut result = Self { types: Vec::new(), values: Vec::new(), constants: Vec::new(), glsl: 0, imports: Vec::new() };
        let mut at = 5;
        let mut function = false;
        while at < words.len() {
            let n = (words[at] >> 16) as usize;
            let op = words[at] & 65535;
            if (19..=39).contains(&op) { result.types.push((words[at + 1], op, words[at + 2..at + n].to_vec())); }
            if op == 11 && n == 6 && words[at + 2..at + 6] == [0x4c534c47, 0x6474732e, 0x3035342e, 0] { result.glsl = words[at + 1]; }
            if (41..=52).contains(&op) { result.constants.push(words[at+2]); }
            if op == 54 { function = true; }
            if (function || op==59 || (41..=52).contains(&op)) && n >= 3 && result.types.iter().any(|t| t.0 == words[at + 1]) { result.values.push((words[at + 2], words[at + 1])); }
            at += n;
        }
        result
    }
    fn ty(&self, id: u32) -> Option<(u32, &[u32])> { self.types.iter().find(|t| t.0 == id).map(|t| (t.1, t.2.as_slice())) }
    fn value_type(&self, id: u32) -> Option<u32> { self.values.iter().find(|t| t.0 == id).map(|t| t.1) }
    fn constant(ty: u32, bits: u32, declarations: &mut Vec<u32>, id: &mut impl FnMut() -> u32) -> u32 {
        let value = id(); declarations.extend_from_slice(&[0x4002b, ty, value, bits]); value
    }
    fn scalar_vector(&mut self, ty: u32, count: u32, declarations: &mut Vec<u32>, id: &mut impl FnMut() -> u32) -> u32 {
        if count == 1 { return ty; }
        if let Some(t) = self.types.iter().find(|t| t.1 == 23 && t.2 == [ty, count]) { return t.0; }
        let value = id(); declarations.extend_from_slice(&[0x40017, value, ty, count]); self.types.push((value, 23, vec![ty, count])); value
    }
    fn guarded_result(instruction:&[u32],condition:u32,default_value:u32,out:&mut Vec<u32>,id:&mut impl FnMut()->u32)->u32 {
        let empty_block=id();let read_block=id();let merge=id();let read_value=id();
        out.extend_from_slice(&[0x300f7,merge,0,0x400fa,condition,empty_block,read_block,0x200f8,empty_block,
            0x200f9,merge,0x200f8,read_block]);
        out.extend_from_slice(&instruction[..2]);out.push(read_value);out.extend_from_slice(&instruction[3..]);
        out.extend_from_slice(&[0x200f9,merge,0x200f8,merge,0x700f5,instruction[1],instruction[2],default_value,empty_block,read_value,read_block]);merge
    }
    fn typed_read(&mut self,instruction:&[u32],empty:u32,mapping:u32,uint:u32,boolean:u32,zero:u32,one:u32,
        out:&mut Vec<u32>,declarations:&mut Vec<u32>,id:&mut impl FnMut()->u32)->Option<u32>{
        let (op,args)=self.ty(instruction[1])?;if op!=23 || args.len()!=2 || args[1]!=4{return None;}
        let scalar=args[0];let (op,args)=self.ty(scalar)?;
        if !((op==21 && args.len()==2 && args[0]==32)||(op==22 && args==[32])){return None;}
        let scalar_zero=Self::constant(scalar,0,declarations,id);
        let scalar_one=Self::constant(scalar,if op==22{1f32.to_bits()}else{1},declarations,id);
        let nineteen=Self::constant(uint,19,declarations,id);
        let absent=Self::operation(194,uint,&[mapping,nineteen],out,id);
        let absent=Self::operation(199,uint,&[absent,one],out,id);
        let present=Self::operation(171,boolean,&[absent,zero],out,id);
        let alpha=Self::operation(169,scalar,&[present,scalar_one,scalar_zero],out,id);
        // Format defaults precede the SRV component map. Null descriptors have
        // both metadata words zero,so neither defaults nor forced selectors leak.
        let defaults=Self::operation(80,instruction[1],&[scalar_zero,scalar_zero,scalar_zero,alpha],out,id);
        let mut fetch=instruction.to_vec();let raw=id();fetch[2]=raw;
        let merge=Self::guarded_result(&fetch,empty,defaults,out,id);
        let seven=Self::constant(uint,7,declarations,id);let four=Self::constant(uint,4,declarations,id);let five=Self::constant(uint,5,declarations,id);
        let mut components=Vec::new();
        for lane in 0..4{
            let shift=Self::constant(uint,lane*3,declarations,id);
            let selector=Self::operation(194,uint,&[mapping,shift],out,id);
            let selector=Self::operation(199,uint,&[selector,seven],out,id);
            let source=Self::operation(176,boolean,&[selector,four],out,id);
            let safe=Self::operation(169,uint,&[source,selector,zero],out,id);
            let component=Self::operation(77,scalar,&[raw,safe],out,id);
            let force_one=Self::operation(170,boolean,&[selector,five],out,id);
            let forced=Self::operation(169,scalar,&[force_one,scalar_one,scalar_zero],out,id);
            components.push(Self::operation(169,scalar,&[source,component,forced],out,id));
        }
        out.extend_from_slice(&[0x70050,instruction[1],instruction[2]]);out.extend(components);Some(merge)
    }
    fn gather_offset(&mut self,read:&mut [u32],declarations:&mut Vec<u32>,out:&mut Vec<u32>,id:&mut impl FnMut()->u32)->Option<()>{
        if !matches!(read[0]&65535,96|97) || read.len()<=6 || read[6]&16==0{return Some(());}
        let mask=read[6];let offset_at=7+usize::from(mask&1!=0)+usize::from(mask&2!=0)+2*usize::from(mask&4!=0)+usize::from(mask&8!=0);
        let offset=*read.get(offset_at)?;let ty=self.value_type(offset)?;let (op,args)=self.ty(ty)?;
        if op!=23 || args.len()!=2 || args[1]!=2{return None;}
        let scalar=args[0];let (op,args)=self.ty(scalar)?;if op!=21 || args.len()!=2 || args[0]!=32{return None;}
        let shift=Self::constant(scalar,26,declarations,id);let shifts=id();declarations.extend_from_slice(&[0x5002c,ty,shifts,shift,shift]);
        let shifted=Self::operation(196,ty,&[offset,shifts],out,id);
        let wrapped=Self::operation(195,ty,&[shifted,shifts],out,id);read[offset_at]=wrapped;Some(())
    }
    fn operation(op:u32,ty:u32,args:&[u32],out:&mut Vec<u32>,id:&mut impl FnMut()->u32)->u32{
        let value=id();out.extend_from_slice(&[(((args.len()+3)as u32)<<16)|op,ty,value]);out.extend_from_slice(args);value
    }
    fn extended(&mut self,ty:u32,op:u32,args:&[u32],out:&mut Vec<u32>,id:&mut impl FnMut()->u32)->u32{
        if self.glsl==0{self.glsl=id();self.imports.extend_from_slice(&[0x6000b,self.glsl,0x4c534c47,0x6474732e,0x3035342e,0]);}
        let mut values=vec![self.glsl,op];values.extend_from_slice(args);Self::operation(12,ty,&values,out,id)
    }
    /// Empty LOD uses the same coarse coordinate derivatives as sampling. It
    /// never needs a physical image; dimensions and sampler facts are retained.
    fn empty_lod(&mut self,instruction:&[u32],low:u32,high:u32,sampler:u32,bias:u32,uint:u32,float:u32,boolean:u32,zero:u32,one:u32,
        out:&mut Vec<u32>,declarations:&mut Vec<u32>,id:&mut impl FnMut()->u32)->Option<(u32,u32)>{
        let sampled=self.value_type(instruction[3])?;let (kind,args)=self.ty(sampled)?;if kind!=27{return None;}
        let image=args[0];let (kind,args)=self.ty(image)?;if kind!=25{return None;}let dimension=args[1];
        let coord_type=self.value_type(instruction[4])?;let (kind,args)=self.ty(coord_type)?;
        let components=if kind==23{if args[0]!=float{return None;}args[1]}else if coord_type==float{1}else{return None;};
        let needed=match dimension{0=>1,1=>2,2|3=>3,_=>return None};if components<needed{return None;}
        let dx=Self::operation(207,coord_type,&[instruction[4]],out,id);let dy=Self::operation(208,coord_type,&[instruction[4]],out,id);
        let mut tc=Vec::new();let mut x=Vec::new();let mut y=Vec::new();
        for lane in 0..needed{
            tc.push(if components==1{instruction[4]}else{Self::operation(81,float,&[instruction[4],lane],out,id)});
            x.push(if components==1{dx}else{Self::operation(81,float,&[dx,lane],out,id)});
            y.push(if components==1{dy}else{Self::operation(81,float,&[dy,lane],out,id)});
        }
        let fzero=Self::constant(float,0,declarations,id);let fone=Self::constant(float,1f32.to_bits(),declarations,id);
        let half=Self::constant(float,0.5f32.to_bits(),declarations,id);let four=Self::constant(float,4f32.to_bits(),declarations,id);
        let mut field=|word:u32,shift:u32,mask:u32,plus:bool|{
            let shift=Self::constant(uint,shift,declarations,id);let mask=Self::constant(uint,mask,declarations,id);
            let shifted=Self::operation(194,uint,&[word,shift],out,id);let value=Self::operation(199,uint,&[shifted,mask],out,id);
            if plus{Self::operation(128,uint,&[value,one],out,id)}else{value}
        };
        let width=field(low,1,0x3fff,true);let height=field(low,15,0x3fff,true);let depth=field(high,4,0x7ff,true);
        let image_ready=field(high,31,1,false);let sampler_ready=field(sampler,31,1,false);let aniso=field(sampler,4,31,false);drop(field);
        let ready_image=Self::operation(171,boolean,&[image_ready,zero],out,id);let ready_sampler=Self::operation(171,boolean,&[sampler_ready,zero],out,id);
        let ready=Self::operation(167,boolean,&[ready_image,ready_sampler],out,id);
        if dimension==3{
            let mut abs=Vec::new();for &v in &tc{abs.push(self.extended(float,4,&[v],out,id));}
            let zy=Self::operation(190,boolean,&[abs[2],abs[1]],out,id);let zx=Self::operation(190,boolean,&[abs[2],abs[0]],out,id);
            let z=Self::operation(167,boolean,&[zy,zx],out,id);let y_major=Self::operation(190,boolean,&[abs[1],abs[0]],out,id);
            let choose=|v:&[u32],out:&mut Vec<u32>,id:&mut _|{let xy=Self::operation(169,float,&[y_major,v[1],v[0]],out,id);Self::operation(169,float,&[z,v[2],xy],out,id)};
            let major=choose(&tc,out,id);let axis=self.extended(float,4,&[major],out,id);let sign=self.extended(float,6,&[major],out,id);
            let major_x=choose(&x,out,id);let major_y=choose(&y,out,id);let major_x=Self::operation(133,float,&[major_x,sign],out,id);let major_y=Self::operation(133,float,&[major_y,sign],out,id);
            let yz=Self::operation(166,boolean,&[z,y_major],out,id);
            let mut minor=Vec::new();let mut minor_x=Vec::new();let mut minor_y=Vec::new();
            for v in [&tc,&x,&y]{let a=Self::operation(169,float,&[yz,v[0],v[1]],out,id);let b=Self::operation(169,float,&[z,v[1],v[2]],out,id);if minor.is_empty(){minor=vec![a,b];}else if minor_x.is_empty(){minor_x=vec![a,b];}else{minor_y=vec![a,b];}}
            let square=Self::operation(133,float,&[axis,axis],out,id);x.clear();y.clear();
            for lane in 0..2{
                for (derivative,major_derivative,destination)in[(&minor_x,major_x,&mut x),(&minor_y,major_y,&mut y)]{
                    let a=Self::operation(133,float,&[axis,derivative[lane]],out,id);let b=Self::operation(133,float,&[minor[lane],major_derivative],out,id);
                    let difference=Self::operation(131,float,&[a,b],out,id);destination.push(Self::operation(136,float,&[difference,square],out,id));
                }
            }
        }
        let dimensions=if dimension==3{vec![width,width]}else{vec![width,height,depth]};
        for lane in 0..x.len(){let size=Self::operation(112,float,&[dimensions[lane]],out,id);let size=if dimension==3{Self::operation(133,float,&[size,half],out,id)}else{size};x[lane]=Self::operation(133,float,&[x[lane],size],out,id);y[lane]=Self::operation(133,float,&[y[lane],size],out,id);}
        let mut xx=fzero;let mut yy=fzero;let mut xy=fzero;
        for lane in 0..x.len(){let a=Self::operation(133,float,&[x[lane],x[lane]],out,id);let b=Self::operation(133,float,&[y[lane],y[lane]],out,id);let c=Self::operation(133,float,&[x[lane],y[lane]],out,id);xx=Self::operation(129,float,&[xx,a],out,id);yy=Self::operation(129,float,&[yy,b],out,id);xy=Self::operation(129,float,&[xy,c],out,id);}
        let maximum=self.extended(float,40,&[xx,yy],out,id);let product=Self::operation(133,float,&[xx,yy],out,id);let cross=Self::operation(133,float,&[xy,xy],out,id);let det=Self::operation(131,float,&[product,cross],out,id);
        let difference=Self::operation(131,float,&[xx,yy],out,id);let square=Self::operation(133,float,&[difference,difference],out,id);let cross4=Self::operation(133,float,&[cross,four],out,id);let disc=Self::operation(129,float,&[square,cross4],out,id);let root=self.extended(float,31,&[disc],out,id);let sum=Self::operation(129,float,&[xx,yy],out,id);let sum=Self::operation(129,float,&[sum,root],out,id);let eigen=Self::operation(133,float,&[sum,half],out,id);
        let positive=Self::operation(186,boolean,&[det,fzero],out,id);let not_perpendicular=Self::operation(182,boolean,&[xy,fzero],out,id);let finite=Self::operation(157,boolean,&[disc],out,id);let finite=Self::operation(168,boolean,&[finite],out,id);let transform=Self::operation(167,boolean,&[positive,not_perpendicular],out,id);let transform=Self::operation(167,boolean,&[transform,finite],out,id);
        let major_square=Self::operation(169,float,&[transform,eigen,maximum],out,id);let major=self.extended(float,31,&[major_square],out,id);let mut footprint=major;
        if dimension==1{
            let present=Self::operation(171,boolean,&[aniso,zero],out,id);let aniso=Self::operation(112,float,&[aniso],out,id);let aniso=self.extended(float,40,&[aniso,fone],out,id);let limited=Self::operation(136,float,&[major,aniso],out,id);
            let is_positive=Self::operation(186,boolean,&[major_square,fzero],out,id);let safe=Self::operation(169,float,&[is_positive,major_square,fone],out,id);let minor_square=Self::operation(136,float,&[det,safe],out,id);let minor_square=self.extended(float,40,&[minor_square,fzero],out,id);let minor=self.extended(float,31,&[minor_square],out,id);let minor=self.extended(float,40,&[minor,limited],out,id);footprint=Self::operation(169,float,&[present,minor,major],out,id);
        }
        let positive=Self::operation(186,boolean,&[footprint,fzero],out,id);
        let smallest=Self::constant(float,0x00800000,declarations,id);let negative_infinity=Self::constant(float,0xff800000,declarations,id);
        let safe=Self::operation(169,float,&[positive,footprint,smallest],out,id);let lod=self.extended(float,30,&[safe],out,id);
        let lod=Self::operation(169,float,&[positive,lod,negative_infinity],out,id);
        let bias=Self::operation(124,float,&[bias],out,id);let raw=Self::operation(129,float,&[lod,bias],out,id);Some((raw,ready))
    }
    /// Validate the complete logical coordinate before a storage-image access.
    /// View-relative mip,layer and sliced-volume extents share the image packet.
    fn storage_coordinate(&mut self,image:u32,coordinate:u32,low:u32,high:u32,uint:u32,boolean:u32,zero:u32,one:u32,
        out:&mut Vec<u32>,declarations:&mut Vec<u32>,id:&mut impl FnMut()->u32)->Option<(u32,u32,Vec<u32>)>{
        let mut image_type=self.value_type(image)?;
        if let (32,args)=self.ty(image_type)?{image_type=args[1];}
        let (op,args)=self.ty(image_type)?;if op!=25 || args.len()!=7 || args[5]!=2 || args[1]>2{return None;}
        let dimension=args[1];let arrayed=args[3]!=0;
        let coordinate_type=self.value_type(coordinate)?;let (op,args)=self.ty(coordinate_type)?;
        let (scalar,count)=if op==23{(args[0],args[1])}else{(coordinate_type,1)};
        let (op,args)=self.ty(scalar)?;if op!=21 || args.len()!=2 || args[0]!=32 || !(1..=4).contains(&count){return None;}
        let mut field=|word:u32,shift:u32,mask:u32,add:bool|{
            let shift=Self::constant(uint,shift,declarations,id);let mask=Self::constant(uint,mask,declarations,id);
            let value=Self::operation(194,uint,&[word,shift],out,id);let value=Self::operation(199,uint,&[value,mask],out,id);
            if add{Self::operation(128,uint,&[value,one],out,id)}else{value}
        };
        let width=field(low,1,0x3fff,true);let height=field(low,15,0x3fff,true);
        let depth=field(high,4,0x7ff,true);let layers=field(high,15,0x7ff,true);let ready=field(high,31,1,false);drop(field);
        let mut extents=match dimension{0=>vec![width],1=>vec![width,height],2=>vec![width,height,depth],_=>return None};
        if arrayed{extents.push(layers);}if count<extents.len()as u32{return None;}
        let mut valid=Self::operation(171,boolean,&[ready,zero],out,id);let mut components=Vec::new();
        for lane in 0..count{
            let component=if count==1{coordinate}else{Self::operation(81,scalar,&[coordinate,lane],out,id)};components.push(component);
            if let Some(&extent)=extents.get(lane as usize){
                let index=if scalar==uint{component}else{Self::operation(124,uint,&[component],out,id)};
                let inside=Self::operation(176,boolean,&[index,extent],out,id);
                valid=Self::operation(167,boolean,&[valid,inside],out,id);
            }
        }Some((valid,scalar,components))
    }
    fn query(&mut self,instruction:&[u32],empty:u32,low:u32,high:u32,uint:u32,boolean:u32,zero:u32,one:u32,metadata_only:bool,
        out:&mut Vec<u32>,declarations:&mut Vec<u32>,id:&mut impl FnMut()->u32)->Option<u32>{
        let op=instruction[0]&65535;let result_type=instruction[1];
        let (kind,args)=self.ty(result_type)?;let (scalar,count)=if kind==23{(args[0],args[1])}else{(result_type,1)};
        let (kind,args)=self.ty(scalar)?;if kind!=21 || args[0]!=32{return None;}
        let mut image_type=self.value_type(instruction[3])?;
        if let (27,args)=self.ty(image_type)?{image_type=args[0];}
        let (kind,args)=self.ty(image_type)?;if kind!=25{return None;}
        let dimension=args[1];let arrayed=args[3]!=0;
        let mut field=|word:u32,shift:u32,mask:u32,add_one:bool|{
            let shift=Self::constant(uint,shift,declarations,id);let mask=Self::constant(uint,mask,declarations,id);
            let shifted=id();let value=id();out.extend_from_slice(&[0x500c2,uint,shifted,word,shift,0x500c7,uint,value,shifted,mask]);
            if add_one{let result=id();out.extend_from_slice(&[0x50080,uint,result,value,one]);result}else{value}
        };
        let width=field(low,1,0x3fff,true);let height=field(low,15,0x3fff,true);
        let sample_log=field(low,29,7,false);let depth=field(high,4,0x7ff,true);
        let layers=field(high,15,0x7ff,true);let levels=field(high,26,15,true);
        let ready=field(high,31,1,false);drop(field);
        let present=id();let condition=id();out.extend_from_slice(&[0x500ab,boolean,present,ready,zero]);
        if !metadata_only{out.extend_from_slice(&[0x500a7,boolean,condition,empty,present]);}
        let values=if op==106{vec![levels]}else if op==107{
            let samples=id();out.extend_from_slice(&[0x500c4,uint,samples,one,sample_log]);vec![samples]
        }else{
            let mut dimensions=match dimension{0=>vec![width],1|3=>vec![width,height],2=>vec![width,height,depth],_=>return None};
            if op==103{
                let lod=if self.value_type(instruction[4])?==uint{instruction[4]}else{let value=id();out.extend_from_slice(&[0x4007c,uint,value,instruction[4]]);value};
                let valid=id();let safe=id();out.extend_from_slice(&[0x500b0,boolean,valid,lod,levels,0x600a9,uint,safe,valid,lod,zero]);
                for value in &mut dimensions{let shifted=id();let is_zero=id();let clamped=id();let result=id();
                    out.extend_from_slice(&[0x500c2,uint,shifted,*value,safe,0x500aa,boolean,is_zero,shifted,zero,
                        0x600a9,uint,clamped,is_zero,one,shifted,0x600a9,uint,result,valid,clamped,zero]);*value=result;
                }
            }
            if arrayed{
                let layers=if dimension==3{let six=Self::constant(uint,6,declarations,id);let cubes=id();out.extend_from_slice(&[0x50086,uint,cubes,layers,six]);cubes}else{layers};
                dimensions.push(layers);
            }
            dimensions
        };
        if values.len()!=count as usize{return None;}
        let unsigned_type=self.scalar_vector(uint,count,declarations,id);
        let default=if count==1{values[0]}else{let value=id();out.extend_from_slice(&[((3+count)<<16)|80,unsigned_type,value]);out.extend(values);value};
        let default=if unsigned_type==result_type{default}else{let value=id();out.extend_from_slice(&[0x4007c,result_type,value,default]);value};
        if metadata_only{
            let null=id();declarations.extend_from_slice(&[0x3002e,result_type,null]);
            let fallback=[0x40053,result_type,instruction[2],null];
            Some(Self::guarded_result(&fallback,present,default,out,id))
        }else{Some(Self::guarded_result(instruction,condition,default,out,id))}
    }
    fn read(&mut self, instruction: &[u32], divergent: bool, empty: u32, defaults: u32, comparison: Option<u32>, uint: u32, boolean: u32, zero: u32, one: u32,
        out: &mut Vec<u32>, declarations: &mut Vec<u32>, id: &mut impl FnMut() -> u32) -> Option<u32> {
        let op = instruction[0] & 65535;
        let result_type = instruction[1];
        let (type_op, args) = self.ty(result_type)?;
        let (scalar, count) = if type_op == 23 { (args[0], args[1]) } else { (result_type, 1) };
        let float = self.ty(scalar)?.0 == 22;
        let scalar_zero = Self::constant(scalar, 0, declarations, id);
        let scalar_one = Self::constant(scalar, if float { 1.0f32.to_bits() } else { 1 }, declarations, id);
        let mut read = instruction.to_vec();
        self.gather_offset(&mut read,declarations,out,id)?;
        if matches!(op,87|89) && divergent {
            let image_type = self.value_type(instruction[3])?;
            let (type_op, args) = self.ty(image_type)?;
            let image_type = if type_op == 27 { args[0] } else { image_type };
            let (type_op, args) = self.ty(image_type)?;
            if type_op != 25 { return None; }
            let dimensions = match args[1] { 0 => 1, 1 => 2, 2 | 3 => 3, _ => return None };
            let coordinate_type = self.value_type(instruction[4])?;
            let (type_op, args) = self.ty(coordinate_type)?;
            let (component, components) = if type_op == 23 { (args[0], args[1]) } else { (coordinate_type, 1) };
            if self.ty(component)? != (22, &[32][..]) || components < dimensions { return None; }
            let gradient_type = self.scalar_vector(component, dimensions, declarations, id);
            let coordinate = if components == dimensions { instruction[4] } else {
                let value = id();
                if dimensions == 1 { out.extend_from_slice(&[0x50051, component, value, instruction[4], 0]); }
                else { out.extend_from_slice(&[((5 + dimensions) << 16) | 79, gradient_type, value, instruction[4], instruction[4]]); out.extend(0..dimensions); }
                value
            };
            let mut dx = id(); let mut dy = id();
            out.extend_from_slice(&[0x400cf, gradient_type, dx, coordinate, 0x400d0, gradient_type, dy, coordinate]);
            let mask_at = if op==89{6}else{5};
            let mask = instruction.get(mask_at).copied().unwrap_or(0);
            if mask & 6 != 0 { return None; }
            let mut operands = instruction.get(mask_at + 1..).unwrap_or(&[]);
            if mask & 1 != 0 {
                let (&bias, rest) = operands.split_first()?; operands = rest;
                if self.glsl == 0 { self.glsl = id(); self.imports.extend_from_slice(&[0x6000b, self.glsl, 0x4c534c47, 0x6474732e, 0x3035342e, 0]); }
                let scale = id(); out.extend_from_slice(&[0x6000c, component, scale, self.glsl, 29, bias]);
                let scaled_x = id(); let scaled_y = id(); let multiply = if dimensions == 1 { 133 } else { 142 };
                out.extend_from_slice(&[0x50000 | multiply, gradient_type, scaled_x, dx, scale, 0x50000 | multiply, gradient_type, scaled_y, dy, scale]); dx = scaled_x; dy = scaled_y;
            }
            read = instruction[..mask_at].to_vec(); read.push((mask & !1) | 4); read.push(dx); read.push(dy); read.extend_from_slice(operands);
            read[0] = ((read.len() as u32) << 16) | (op + 1);
        }
        let reference=if comparison.is_some(){
            // D3D float32 comparisons flush denormal inputs to signed zero;
            // bit operations leave NaNs, infinities and source registers intact.
            let absolute_mask=Self::constant(uint,0x7fffffff,declarations,id);
            let sign_mask=Self::constant(uint,0x80000000,declarations,id);
            let normal_limit=Self::constant(uint,0x00800000,declarations,id);
            let bits=id();let absolute=id();let denormal=id();let sign=id();let selected=id();let value=id();
            out.extend_from_slice(&[0x4007c,uint,bits,instruction[5],0x500c7,uint,absolute,bits,absolute_mask,
                0x500b0,boolean,denormal,absolute,normal_limit,0x500c7,uint,sign,bits,sign_mask,
                0x600a9,uint,selected,denormal,sign,bits,0x4007c,scalar,value,selected]);
            // Compare at the actual UNORM code precision. Integer wide
            // multiplication preserves the rounding bit even at 24 bits;
            // no float64/int64 feature or floating contraction is required.
            let shift=Self::constant(uint,4,declarations,id);let mask=Self::constant(uint,3,declarations,id);
            let precision=Self::operation(194,uint,&[defaults,shift],out,id);
            let precision=Self::operation(199,uint,&[precision,mask],out,id);
            let two=Self::constant(uint,2,declarations,id);
            let unorm16=Self::operation(170,boolean,&[precision,one],out,id);
            let unorm24=Self::operation(170,boolean,&[precision,two],out,id);
            let normalized=Self::operation(166,boolean,&[unorm16,unorm24],out,id);
            let positive=Self::operation(186,boolean,&[value,scalar_zero],out,id);
            let clamped=Self::operation(169,scalar,&[positive,value,scalar_zero],out,id);
            let below_one=Self::operation(184,boolean,&[clamped,scalar_one],out,id);
            let clamped=Self::operation(169,scalar,&[below_one,clamped,scalar_one],out,id);
            let bits=Self::operation(124,uint,&[clamped],out,id);
            let c23=Self::constant(uint,23,declarations,id);let c255=Self::constant(uint,255,declarations,id);
            let exponent=Self::operation(194,uint,&[bits,c23],out,id);
            let exponent=Self::operation(199,uint,&[exponent,c255],out,id);
            let fraction_mask=Self::constant(uint,0x7fffff,declarations,id);
            let hidden=Self::constant(uint,0x800000,declarations,id);
            let mantissa=Self::operation(199,uint,&[bits,fraction_mask],out,id);
            let mantissa=Self::operation(197,uint,&[mantissa,hidden],out,id);
            let max16=Self::constant(uint,65535,declarations,id);let max24=Self::constant(uint,16777215,declarations,id);
            let maximum=Self::operation(169,uint,&[unorm24,max24,max16],out,id);
            let pair=id();declarations.extend_from_slice(&[0x4001e,pair,uint,uint]);
            let product=Self::operation(151,pair,&[mantissa,maximum],out,id);
            let low=Self::operation(81,uint,&[product,0],out,id);let high=Self::operation(81,uint,&[product,1],out,id);
            let c150=Self::constant(uint,150,declarations,id);let c63=Self::constant(uint,63,declarations,id);
            let shift=Self::operation(130,uint,&[c150,exponent],out,id);
            let bounded=Self::operation(176,boolean,&[shift,c63],out,id);
            let shift=Self::operation(169,uint,&[bounded,shift,c63],out,id);
            let c31=Self::constant(uint,31,declarations,id);let c32=Self::constant(uint,32,declarations,id);let c33=Self::constant(uint,33,declarations,id);
            let small=Self::operation(176,boolean,&[shift,c32],out,id);
            let short=Self::operation(199,uint,&[shift,c31],out,id);
            let reverse=Self::operation(130,uint,&[c32,short],out,id);
            let reverse=Self::operation(199,uint,&[reverse,c31],out,id);
            let tail=Self::operation(194,uint,&[low,short],out,id);
            let head=Self::operation(196,uint,&[high,reverse],out,id);
            let joined=Self::operation(197,uint,&[tail,head],out,id);
            let top=Self::operation(194,uint,&[high,short],out,id);
            let integral=Self::operation(169,uint,&[small,joined,top],out,id);
            let lower=Self::operation(176,boolean,&[shift,c33],out,id);
            let round_word=Self::operation(169,uint,&[lower,low,high],out,id);
            let before=Self::operation(130,uint,&[shift,one],out,id);
            let before=Self::operation(199,uint,&[before,c31],out,id);
            let round=Self::operation(194,uint,&[round_word,before],out,id);
            let round=Self::operation(199,uint,&[round,one],out,id);
            let quantized=Self::operation(128,uint,&[integral,round],out,id);
            let quantized=Self::operation(112,scalar,&[quantized],out,id);
            let maximum=Self::operation(112,scalar,&[maximum],out,id);
            let converted=Self::operation(136,scalar,&[quantized,maximum],out,id);
            let reference=Self::operation(169,scalar,&[normalized,converted,value],out,id);
            read[5]=reference;reference
        }else{0};
        let compared=if let Some(function)=comparison {
            let mask=Self::constant(uint,15,declarations,id);let source=function;let function=id();
            out.extend_from_slice(&[0x500c7,uint,function,source,mask]);
            let bit=id();let present=id();let texel=id();
            out.extend_from_slice(&[0x500c7,uint,bit,defaults,one,0x500ab,boolean,present,bit,zero,0x600a9,scalar,texel,present,scalar_one,scalar_zero]);
            let always=Self::constant(uint,8,declarations,id);let mut predicate=id();
            out.extend_from_slice(&[0x500aa,boolean,predicate,function,always]);
            for (value,operation) in [(2,184),(3,180),(4,188),(5,186),(6,183),(7,190)]{
                let value=Self::constant(uint,value,declarations,id);let selected=id();let result=id();let active=id();let combined=id();
                out.extend_from_slice(&[0x500aa,boolean,selected,function,value,0x50000|operation,boolean,result,reference,texel,
                    0x500a7,boolean,active,selected,result,0x500a6,boolean,combined,predicate,active]);predicate=combined;
            }
            let result=id();out.extend_from_slice(&[0x600a9,scalar,result,predicate,scalar_one,scalar_zero]);Some(result)
        }else{None};
        let mut components = Vec::new();
        for lane in 0..count {
            if let Some(value)=compared{components.push(value);continue;}
            let shift = if op == 96 { instruction[5] } else { Self::constant(uint, lane, declarations, id) };
            let shifted = id(); let bit = id(); let present = id(); let selected = id();
            out.extend_from_slice(&[0x500c2, uint, shifted, defaults, shift, 0x500c7, uint, bit, shifted, one,
                0x500ab, boolean, present, bit, zero, 0x600a9, scalar, selected, present, scalar_one, scalar_zero]);
            components.push(selected);
        }
        let default_value = if count == 1 { components[0] } else {
            let value = id(); out.extend_from_slice(&[((3 + count) << 16) | 80, result_type, value]); out.extend(components); value
        };
        Some(Self::guarded_result(&read,empty,default_value,out,id))
    }
}

// SPIR-V sampled-image results cannot cross basic blocks. Read guards split
// blocks, so rebuild the inexpensive image/sampler pair at each consumer.
fn local_sampled_images(words: &[u32], next: &mut u32) -> Option<Vec<u32>> {
    let mut definitions: Vec<(u32,u32,u32,u32)> = Vec::new();
    let mut nonuniform=Vec::new();let mut decorations=Vec::new();
    let mut at=5;
    while at<words.len(){
        let n=(words[at]>>16)as usize;let op=words[at]&65535;
        if op==71&&n==3&&words[at+2]==5300{nonuniform.push(words[at+1]);}
        if op==86&&n==5 {definitions.push((words[at+2],words[at+1],words[at+3],words[at+4]));}
        if op==83&&n==4 {if let Some(&(_,ty,image,sampler))=definitions.iter().find(|q|q.0==words[at+3]) {definitions.push((words[at+2],ty,image,sampler));}}
        at+=n;
    }
    let mut out=words[..5].to_vec();at=5;
    while at<words.len(){
        let n=(words[at]>>16)as usize;let op=words[at]&65535;
        if n>=4 && matches!(op,83|87..=94|96|97|100|105) {
            if let Some(&(_,ty,image,sampler))=definitions.iter().find(|q|q.0==words[at+3]) {
                if op==83 {out.extend_from_slice(&[0x50056,ty,words[at+2],image,sampler]);}
                else {let value=*next;*next=next.checked_add(1)?;if nonuniform.contains(&words[at+3])||nonuniform.contains(&image)||nonuniform.contains(&sampler){decorations.extend_from_slice(&[0x30047,value,5300]);}out.extend_from_slice(&[0x50056,ty,value,image,sampler]);out.extend_from_slice(&words[at..at+3]);out.push(value);out.extend_from_slice(&words[at+4..at+n]);}
                at+=n;continue;
            }
        }
        out.extend_from_slice(&words[at..at+n]);at+=n;
    }
    if !decorations.is_empty(){let mut i=5;while i<out.len()&&!matches!(out[i]&65535,19..=39){i+=(out[i]>>16)as usize;}out.splice(i..i,decorations);}
    Some(out)
}
