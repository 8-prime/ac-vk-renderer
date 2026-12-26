#version 460
#extension GL_GOOGLE_include_directive : require
#extension GL_EXT_samplerless_texture_functions : require
#include "tone.glsl"

// Shows what temporal.glsl made.
layout(set = 2, binding = 0) uniform texture2D blended;

layout(location = 0) out vec4 result;

void main() {
    ivec2 at = ivec2(gl_FragCoord.xy);
    result = for_screen(texelFetch(blended, at, 0).rgb, vec2(at));
}
