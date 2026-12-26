#version 450
#extension GL_EXT_samplerless_texture_functions : require
layout(set=0, binding=0) uniform texture2DMS source_image;
layout(push_constant) uniform CopyOffset { ivec2 delta; } copy_offset;
layout(location=0) out vec4 color;
void main() {
    color = texelFetch(source_image, ivec2(gl_FragCoord.xy) + copy_offset.delta, gl_SampleID);
}
