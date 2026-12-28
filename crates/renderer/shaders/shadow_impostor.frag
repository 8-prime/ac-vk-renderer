#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "sample.glsl"
#include "impostor.glsl"

layout(location = 4) flat in uint material;

void main() {
    if (look_at_pictures(frame.materials.at[material], false).alpha < 0.4) {
        discard;
    }
}
