#version 450
#extension GL_EXT_buffer_reference2 : require
#extension GL_EXT_samplerless_texture_functions : require
layout(buffer_reference,std430,buffer_reference_align=4) buffer Words {uint data[];};
layout(set=0,binding=0) uniform utexture2DMS source_image;
layout(push_constant) uniform Arguments {Words memory;uint row;uint samples;uint bytes;uint channels;ivec2 image_offset;} args;
void main(){
 if(gl_HelperInvocation)return;
 ivec2 p=ivec2(gl_FragCoord.xy);
 uvec4 color=texelFetch(source_image,p+args.image_offset,gl_SampleID);
 uint byte=uint(p.y)*args.row+(uint(p.x)*args.samples+uint(gl_SampleID))*args.bytes;
 if(args.bytes<4){uint shift=(byte&3)*8,mask=((1u<<(args.bytes*8))-1u)<<shift;
  atomicAnd(args.memory.data[byte/4],~mask);atomicOr(args.memory.data[byte/4],(color.x<<shift)&mask);}
 else for(uint lane=0;lane<args.channels;++lane)args.memory.data[byte/4+lane]=color[lane];
}
