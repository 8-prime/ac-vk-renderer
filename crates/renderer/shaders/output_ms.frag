#version 460
#extension GL_GOOGLE_include_directive : require
#include "output.glsl"

layout(set = 1, binding = 2) uniform texture2DMS light;

vec3 light_at(ivec2 at, int number) {
    return texelFetch(light, at, number).rgb;
}

int sample_count() {
    return textureSamples(light);
}
