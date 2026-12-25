#version 460
#extension GL_EXT_samplerless_texture_functions : require

layout(constant_id = 0) const bool SHOW_NORMALS = false;

layout(set = 1, binding = 2) uniform texture2D color;
layout(set = 1, binding = 3) uniform texture2D normals;

layout(location = 0) out vec4 result;

void main() {
    ivec2 at = ivec2(gl_FragCoord.xy);
    result = SHOW_NORMALS ? texelFetch(normals, at, 0) : texelFetch(color, at, 0);
}
