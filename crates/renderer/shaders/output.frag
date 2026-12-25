#version 460
#extension GL_GOOGLE_include_directive : require
#include "output.glsl"

layout(set = 1, binding = 2) uniform texture2D light;

vec3 light_at(ivec2 at, int number) {
    return texelFetch(light, at, 0).rgb;
}

int sample_count() {
    return 1;
}
