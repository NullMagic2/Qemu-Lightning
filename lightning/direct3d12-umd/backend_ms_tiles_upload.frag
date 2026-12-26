#version 450
#extension GL_EXT_buffer_reference2 : require
layout(buffer_reference,std430,buffer_reference_align=4) readonly buffer Words {uint data[];};
layout(push_constant) uniform Arguments {Words memory;uint row;uint samples;uint bytes;uint channels;ivec2 image_offset;} args;
layout(location=0) out uvec4 color;
void main(){
 color=uvec4(0);
 if(gl_HelperInvocation)return;
 ivec2 p=ivec2(gl_FragCoord.xy)-args.image_offset;
 uint byte=uint(p.y)*args.row+(uint(p.x)*args.samples+uint(gl_SampleID))*args.bytes;
 if(args.bytes<4){uint bits=args.bytes*8;color.x=(args.memory.data[byte/4]>>((byte&3)*8))&((1u<<bits)-1u);}
 else for(uint lane=0;lane<args.channels;++lane)color[lane]=args.memory.data[byte/4+lane];
}
