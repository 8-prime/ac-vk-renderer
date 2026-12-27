#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "sample.glsl"

// Used for alpha-tested surfaces only.
layout(location = 2) in vec2 uv;
layout(location = 4) flat in uint material_and_lenses;

void main() {
    Materials materials = frame.materials;
    uint material = material_and_lenses & MATERIAL_MASK;
    if (sample_map(materials.at[material].maps[0], uv).a < materials.at[material].alpha_ref) {
        discard;
    }
}
