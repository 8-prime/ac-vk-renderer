#version 460
#extension GL_GOOGLE_include_directive : require
#extension GL_EXT_samplerless_texture_functions : require
#include "scene.glsl"

// Adds what reflections.comp has found to the picture, and smooths it where the road is rough, as only a few rays were
// followed there, for one of 2x2 pixels.
layout(set = 1, binding = 11) uniform texture2D water_map;
layout(set = 1, binding = 13) uniform texture2D rough_reflections;
layout(set = 1, binding = 14) uniform texture2D reflections;

layout(location = 0) out vec4 result;

const float SMOOTH = 0.06;

float roughness_at(ivec2 at) {
    vec4 water = texelFetch(water_map, at, 0);
    return water.a / max(water.b, 1e-3);
}

void main() {
    ivec2 at = ivec2(gl_FragCoord.xy);
    vec4 middle = texelFetch(reflections, at, 0);
    if (middle.a <= 0.0) {
        discard;
    }
    float roughness = roughness_at(at);
    bool rough = roughness >= SMOOTH;
    vec3 sum = vec3(0.0);
    float weight = 0.0;
    // Of the pixels with rays, as many on both sides.
    ivec2 first = rough ? at / 2 - 2 : at - 1;
    ivec2 last = rough ? at / 2 + 2 + (at & 1) : at + 1;
    ivec2 end = rough ? (ivec2(frame.size) + 1) / 2 - 1 : ivec2(frame.size) - 1;
    for (int y = max(first.y, 0); y <= min(last.y, end.y); y++) {
        for (int x = max(first.x, 0); x <= min(last.x, end.x); x++) {
            ivec2 from = ivec2(x, y);
            ivec2 there = rough ? from * 2 : from;
            vec4 found = rough ? texelFetch(rough_reflections, from, 0) : texelFetch(reflections, from, 0);
            // Smooth puddles and the rough road each have their own.
            float other = rough ? found.a - 1.0 : roughness_at(there);
            if (found.a <= 0.0 || abs(other - roughness) > 0.1 || (other >= SMOOTH) != rough) {
                continue;
            }
            vec2 off = vec2(there - at);
            float share = exp(-(rough ? 0.08 : 0.7) * dot(off, off));
            sum += found.rgb * share;
            weight += share;
        }
    }
    // An alpha of 0 leaves all of what is there.
    result = vec4(sum / max(weight, 1e-6) * middle.a, 0.0);
}
