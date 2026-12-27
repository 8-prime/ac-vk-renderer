#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "foliage.glsl"

layout(location = 0) in vec3 position;
layout(location = 1) in vec3 normal;
layout(location = 2) in vec2 uv;
layout(location = 3) in vec3 tangent;
// See `Sway` in scene.rs.
layout(location = 4) in vec4 sway;

layout(location = 0) out vec3 out_position;
layout(location = 1) out vec3 out_normal;
layout(location = 2) out vec2 out_uv;
layout(location = 3) out vec3 out_tangent;
layout(location = 4) flat out uint out_material;
layout(location = 5) out vec4 out_tint;

// Where the point is in the picture, and where it was in the last frame. x, y and w of the clip space.
layout(location = 6) out vec3 out_now;
layout(location = 7) out vec3 out_before;
layout(location = 8) flat out uvec2 out_glow;

// The passes after the first one test for the same depth.
invariant gl_Position;

void main() {
    Object object = frame.objects.at[gl_InstanceIndex];
    Transform to_world = frame.transforms.at[object.transform];
    vec3 world = transform_point(to_world, position);
    vec2 root = vec2(to_world.rows[0].w, to_world.rows[2].w);
    wind = frame.wind;
    world = swayed(world, root, sway.x, sway.y);
    out_position = world;
    out_tint = vec4(1.0, 1.0, 1.0, 1.0 - sway.z);
    // Right for rotations and equal scales, which is all that models use.
    out_normal = transform_vector(to_world, normal);
    out_tangent = transform_vector(to_world, tangent);
    out_uv = uv;
    out_glow = uvec2(object.glow, object.flags);
    out_material = frame.meshes.at[object.mesh].material | object.flags / LENS_ON << MATERIAL_BITS;
    out_now = vec3(0.0, 0.0, 1.0);
    out_before = out_now;
    if (frame.temporal != 0) {
        Transform old = frame.transforms.at[object.transform + frame.transforms_before.x];
        vec3 before = transform_point(old, position);
        wind = frame.wind_before;
        before = swayed(before, vec2(old.rows[0].w, old.rows[2].w), sway.x, sway.y);
        out_now = (frame.motion_matrices[0] * vec4(world, 1.0)).xyw;
        out_before = (frame.motion_matrices[1] * vec4(before, 1.0)).xyw;
    }
    gl_Position = frame.views[view].matrix * vec4(world, 1.0);
}
