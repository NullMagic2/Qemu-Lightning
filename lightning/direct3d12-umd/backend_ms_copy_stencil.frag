#version 450
#extension GL_EXT_samplerless_texture_functions : require
layout(set=0,binding=1) uniform utexture2DMS source_stencil;
layout(push_constant) uniform CopyOffset { ivec2 delta; uint bit_mask; } copy_offset;
void main() {
    if (copy_offset.bit_mask != 0 &&
        (texelFetch(source_stencil, ivec2(gl_FragCoord.xy) + copy_offset.delta, gl_SampleID).r & copy_offset.bit_mask) == 0)
        discard;
}
