#version 450
#extension GL_EXT_buffer_reference2 : require
#extension GL_EXT_samplerless_texture_functions : require
layout(buffer_reference,std430,buffer_reference_align=4) buffer Words {uint data[];};
layout(set=0,binding=0) uniform texture2DMS source_image;
layout(push_constant) uniform Arguments {Words memory;uint row;uint samples;uint bytes;uint channels;ivec2 image_offset;} args;
void main(){
 if(gl_HelperInvocation)return;
 ivec2 p=ivec2(gl_FragCoord.xy);
 uint value=uint(roundEven(texelFetch(source_image,p+args.image_offset,gl_SampleID).a*255.0));
 uint byte=uint(p.y)*args.row+uint(p.x)*args.samples+uint(gl_SampleID),shift=(byte&3)*8;
 atomicAnd(args.memory.data[byte/4],~(255u<<shift));atomicOr(args.memory.data[byte/4],(value&255u)<<shift);
}
