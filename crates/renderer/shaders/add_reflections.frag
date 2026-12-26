#version 460
#extension GL_GOOGLE_include_directive : require
#extension GL_EXT_samplerless_texture_functions : require
#include "scene.glsl"

// Adds what reflections.glsl has found to the picture, and smooths it where the road is rough, as only a few rays were
// followed for each pixel.
layout(set = 1, binding = 11) uniform texture2D water_map;
layout(set = 1, binding = 14) uniform texture2D reflections;

layout(location = 0) out vec4 result;

void main() {
    ivec2 at = ivec2(gl_FragCoord.xy);
    vec4 middle = texelFetch(reflections, at, 0);
    if (middle.a <= 0.0) {
        discard;
    }
    vec4 water = texelFetch(water_map, at, 0);
    vec3 sum = middle.rgb;
    float weight = 1.0;
    float roughness = water.a / max(water.b, 1e-3);
    int radius = roughness < 0.06 ? 1 : 3;
    ivec2 last = ivec2(frame.size) - 1;
    for (int y = -radius; y <= radius; y++) {
        for (int x = -radius; x <= radius; x++) {
            ivec2 there = clamp(at + ivec2(x, y), ivec2(0), last);
            vec4 neighbour = texelFetch(reflections, there, 0);
            vec4 other = texelFetch(water_map, there, 0);
            if ((x == 0 && y == 0) || neighbour.a <= 0.0 || abs(other.a / max(other.b, 1e-3) - roughness) > 0.1) {
                continue;
            }
            float share = exp(-(radius == 1 ? 0.7 : 0.1) * float(x * x + y * y));
            sum += neighbour.rgb * share;
            weight += share;
        }
    }
    // An alpha of 0 leaves all of what is there.
    result = vec4(sum / weight * middle.a, 0.0);
}
