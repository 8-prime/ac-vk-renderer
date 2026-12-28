#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "sample.glsl"
#include "impostor.glsl"

layout(location = 4) flat in uint material;

// The vertex shader has put the picture in front of all of the plant. So what is behind other plants is left out early.
layout(depth_greater) out float gl_FragDepth;

void main() {
    Material map = frame.materials.at[material];
    float near;
    View light = frame.views[view];
    bool exact = shades_itself(light.texel, mixed.z);
    if (!stops_light(map, exact, near)) {
        discard;
    }
    // The plant has a depth of its own, or else half of it would be in the shade of its picture. Where the map is too coarse
    // for that, all of the plant is in front of its shadow.
    float depth = exact ? min(near, IN_FRONT) : -1.0;
    gl_FragDepth = gl_FragCoord.z + (IN_FRONT - depth) * mixed.z / light.reach;
}
