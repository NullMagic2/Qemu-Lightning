// Driver blits use bilinear filtering and rotate within the selected source box.
#version 450
layout(location=0) in vec2 uv;
layout(location=0) out vec4 color;
layout(push_constant) uniform Parameters{vec4 source;uvec4 mode;} p;
vec3 encode_gamma(vec3 v){vec3 x=max(v,vec3(0));return mix(x*12.92,1.055*pow(x,vec3(1.0/2.4))-.055,greaterThan(x,vec3(.0031308)));}
vec3 decode_gamma(vec3 v){return mix(v/12.92,pow(max((v+.055)/1.055,vec3(0)),vec3(2.4)),greaterThan(v,vec3(.04045)));}
vec4 input_color(vec4 v){
 // Recover the original8-bit sRGB codes before resolve/filtering. This also
 // works for imported images without requiring a mutable UNORM view.
 if((p.mode.y&1u)!=0u)v.rgb=round(clamp(encode_gamma(v.rgb),0.0,1.0)*255.0)/255.0;
 else if((p.mode.y&2u)!=0u)v.rgb=decode_gamma(v.rgb);
 return v;
}
#if QL_MULTISAMPLE
layout(set=0,binding=0) uniform sampler2DMS image;
vec4 fetched(ivec2 at){vec4 sum=vec4(0);int count=textureSamples(image);for(int i=0;i<count;++i)sum+=input_color(texelFetch(image,at,i));return sum/float(count);}
#else
layout(set=0,binding=0) uniform sampler2D image;
vec4 fetched(ivec2 at){return input_color(texelFetch(image,at,0));}
#endif
void main(){
 vec2 q=uv;if(p.mode.x==2u)q=vec2(1.0-q.y,q.x);else if(p.mode.x==3u)q=vec2(1.0)-q;else if(p.mode.x==4u)q=vec2(q.y,1.0-q.x);
 vec2 position=clamp(mix(p.source.xy,p.source.zw,q),p.source.xy+0.5,p.source.zw-0.5);
#if !QL_MULTISAMPLE
 if((p.mode.y&3u)==0u)color=textureLod(image,position/vec2(textureSize(image,0)),0.0);
 else
#endif
 {
 vec2 pixel=position-0.5;ivec2 lo=ivec2(floor(pixel)),hi=min(lo+1,ivec2(p.source.zw)-1);vec2 f=fract(pixel);
 color=mix(mix(fetched(lo),fetched(ivec2(hi.x,lo.y)),f.x),mix(fetched(ivec2(lo.x,hi.y)),fetched(hi),f.x),f.y);
 }
 if((p.mode.y&4u)!=0u)color.rgb=encode_gamma(color.rgb);
}
