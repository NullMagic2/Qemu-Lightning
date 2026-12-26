#version 450
#extension GL_EXT_samplerless_texture_functions : require
layout(set=0,binding=0) uniform texture2DMS source_depth;
layout(push_constant) uniform CopyOffset { ivec2 delta; uint bit_mask; } copy_offset;
void main() {
    gl_FragDepth = texelFetch(source_depth, ivec2(gl_FragCoord.xy) + copy_offset.delta, gl_SampleID).r;
}
