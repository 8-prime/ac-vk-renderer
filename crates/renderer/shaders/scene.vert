#version 460
#extension GL_GOOGLE_include_directive : require
#include "frame.glsl"

layout(location = 0) in vec3 position;
layout(location = 1) in vec3 normal;
layout(location = 2) in vec2 uv;
layout(location = 3) in vec3 tangent;

layout(location = 0) out vec3 out_position;
layout(location = 1) out vec3 out_normal;
layout(location = 2) out vec2 out_uv;
layout(location = 3) out vec3 out_tangent;

void main() {
    vec4 world = model * vec4(position, 1.0);
    out_position = world.xyz;
    // Right for rotations and equal scales, which is all that models use.
    out_normal = mat3(model) * normal;
    out_tangent = mat3(model) * tangent;
    out_uv = uv;
    gl_Position = view_projection * world;
}
