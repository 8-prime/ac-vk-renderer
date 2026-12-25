#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "sample.glsl"

layout(constant_id = 0) const bool ALPHA_TEST = false;
layout(constant_id = 1) const bool MULTISAMPLED = false;

layout(location = 1) in vec3 normal;
layout(location = 2) in vec2 uv;
layout(location = 4) flat in uint material;

// The world's normal, moved to 0 to 1. Alpha is the coverage.
layout(location = 0) out vec4 result;

void main() {
    float covered = 1.0;
    if (ALPHA_TEST) {
        Materials materials = frame.materials;
        float alpha = sample_map(materials.at[material].maps[0], uv).a;
        covered = coverage(alpha, materials.at[material].alpha_ref, MULTISAMPLED);
        if (covered <= 0.0) {
            discard;
        }
    }
    result = vec4(normalize(normal) * 0.5 + 0.5, covered);
}
