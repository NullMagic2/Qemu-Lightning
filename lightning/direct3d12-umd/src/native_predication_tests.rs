use super::*;
fn command(kind:u32,source:u64)->std::boxed::Box<GraphicsRecording>{
 let mut work=GraphicsWork{kind,..GraphicsWork::default()};work.copy.source=source;
 std::boxed::Box::new(GraphicsRecording{next:0,active_query_next:0,work,pipeline:None,root:None,target:None,extra_targets:[const{None};7],depth:None,index:None,query:None,destination_write:None,image_clear:None,copy:None,texture_upload:None,image_state:0,copy_source_image:None,predicate_source:None,indirect:None,stream_output:[const{None};4],vertices:VertexBindings::new(),cbvs:CbvBindings::new()})
}
fn append(stream:&mut GraphicsStream,command:&mut GraphicsRecording)->usize{let id=command as *mut GraphicsRecording as usize;stream.append(id);id}
#[test]
fn predicates_snapshot_replace_disable_and_do_not_leak_to_another_list(){
 let mut stream=GraphicsStream::new();let mut first=command(PREDICATE_SET,11);let mut draw=command(0,0);let mut second=command(PREDICATE_SET,22);let mut dispatch=command(COMPUTE_DISPATCH,0);let mut disable=command(PREDICATE_SET,0);let mut unpredicated=command(0,0);
 let a=append(&mut stream,&mut first);append(&mut stream,&mut draw);let b=append(&mut stream,&mut second);append(&mut stream,&mut dispatch);append(&mut stream,&mut disable);append(&mut stream,&mut unpredicated);
 assert_ne!(a,b);assert_eq!(first.work.buffer,a as u64);assert_eq!(first.work.predicate,0);assert_eq!(draw.work.predicate,a as u64);assert_eq!(second.work.predicate,0);assert_eq!(dispatch.work.predicate,b as u64);assert_eq!(unpredicated.work.predicate,0);
 let mut other=GraphicsStream::new();let mut other_draw=command(0,0);append(&mut other,&mut other_draw);assert_eq!(other_draw.work.predicate,0);assert_eq!(stream.count,6);
}
#[test]
fn expanded_bundle_actions_capture_the_parent_predicate_at_expansion(){
 let mut stream=GraphicsStream::new();let mut set=command(PREDICATE_SET,9);let key=append(&mut stream,&mut set);let mut expanded_draw=command(0,0);let mut expanded_dispatch=command(COMPUTE_DISPATCH,0);append(&mut stream,&mut expanded_draw);append(&mut stream,&mut expanded_dispatch);assert_eq!(expanded_draw.work.predicate,key as u64);assert_eq!(expanded_dispatch.work.predicate,key as u64);
}

#[test]
fn buffer_copy_and_uav_clear_capture_the_ordered_parent_predicate(){
 let mut stream=GraphicsStream::new();let mut set=command(PREDICATE_SET,19);let key=append(&mut stream,&mut set);let mut copy=command(BUFFER_COPY,0);let mut clear=command(BUFFER_UAV_CLEAR,0);let mut image=command(IMAGE_UAV_CLEAR,0);append(&mut stream,&mut copy);append(&mut stream,&mut clear);let mut staged=GraphicsStream::new();append(&mut staged,&mut image);append_clear_commands(&mut stream,&staged).unwrap();assert_eq!(copy.work.predicate,key as u64);assert_eq!(clear.work.predicate,key as u64);assert_eq!(image.work.predicate,key as u64);
}

#[test]
fn staged_rectangle_clears_inherit_predication_without_turning_empty_spans_into_work(){
 let mut stream=GraphicsStream::new();let mut set=command(PREDICATE_SET,29);let key=append(&mut stream,&mut set);
 let mut staged=GraphicsStream::new();let mut a=command(BUFFER_UAV_CLEAR,0);let mut b=command(BUFFER_UAV_CLEAR,0);append(&mut staged,&mut a);append(&mut staged,&mut b);
 append_clear_commands(&mut stream,&staged).unwrap();assert_eq!((a.work.predicate,b.work.predicate),(key as u64,key as u64));assert_eq!(stream.predicate,key);assert_eq!(stream.count,3);
 let tail=stream.tail;append_clear_commands(&mut stream,&GraphicsStream::new()).unwrap();assert_eq!((stream.count,stream.tail,stream.predicate),(3,tail,key));
}
