#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "sample.glsl"

// How blended surfaces move, where they hide most of what is behind them. See depth.glsl.
layout(location = 2) in vec2 uv;
layout(location = 4) flat in uint material;
layout(location = 6) in vec3 now;
layout(location = 7) in vec3 before;

layout(location = 0) out vec4 motion;

void main() {
    if (sample_map(frame.materials.at[material].maps[0], uv).a < 0.4) {
        discard;
    }
    motion = vec4((now.xy / now.z - before.xy / before.z) * 0.5, gl_FragCoord.z, 1.0);
}
