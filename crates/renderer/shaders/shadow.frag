#version 460
#extension GL_GOOGLE_include_directive : require
#include "frame.glsl"
#include "sample.glsl"

// Used for alpha-tested surfaces only.
layout(set = 1, binding = 0) uniform sampler2D diffuse_map;

layout(location = 0) in vec2 uv;

void main() {
    if (sample_map(diffuse_map, uv).a < alpha_ref) {
        discard;
    }
}
