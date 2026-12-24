#version 460
#extension GL_GOOGLE_include_directive : require
#include "frame.glsl"

layout(location = 0) in vec3 position;
layout(location = 2) in vec2 uv;

layout(location = 0) out vec2 out_uv;

void main() {
    vec4 at = shadow * (model * vec4(position, 1.0));
    gl_Position = vec4(at.xy * 2.0 - 1.0, at.z, 1.0);
    out_uv = uv;
}
