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

// The passes after the first one test for the same depth.
invariant gl_Position;

void main() {
    Object object = frame.objects.at[gl_InstanceIndex];
    Transform to_world = frame.transforms.at[object.transform];
    vec3 world = transform_point(to_world, position);
    vec2 root = vec2(to_world.rows[0].w, to_world.rows[2].w);
    world = swayed(world, root, sway.x, sway.y);
    out_position = world;
    out_tint = vec4(1.0, 1.0, 1.0, 1.0 - sway.z);
    // Right for rotations and equal scales, which is all that models use.
    out_normal = transform_vector(to_world, normal);
    out_tangent = transform_vector(to_world, tangent);
    out_uv = uv;
    out_material = frame.meshes.at[object.mesh].material;
    gl_Position = frame.views[view].matrix * vec4(world, 1.0);
}
