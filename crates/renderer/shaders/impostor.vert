#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "foliage.glsl"
#define VERTEX
#include "impostor.glsl"

// A rectangle for each plant, which faces the eye, or the light in a shadow map.

layout(location = 4) flat out uint out_material;
// A factor for the colour.
layout(location = 5) out vec4 out_tint;
layout(location = 6) out vec3 out_now;
layout(location = 7) out vec3 out_before;

layout(location = 0) out vec3 out_position;

invariant gl_Position;

const float TURN = 6.2831853;

void main() {
    Object object = frame.objects.at[gl_InstanceIndex];
    Transform to_world = frame.transforms.at[object.transform];
    Mesh mesh = frame.meshes.at[object.mesh];
    Seed seed = frame.seeds.at[mesh.first + gl_VertexIndex / 4];
    vec2 corner = vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1 & 1) * 2.0 - 1.0;
    vec3 root = transform_point(to_world, seed.position);
    // The plant's radius and half of its height.
    vec2 size = seed.uv * seed.height;
    float radius = length(size);
    middle = root + vec3(0.0, size.y, 0.0);
    out_material = seed.source;
    out_tint = vec4(color_of_plant(root), 1.0);
    out_now = vec3(0.0, 0.0, 1.0);
    out_before = out_now;
    out_position = middle;
    places = vec4(0.0);
    slopes = vec4(0.0);
    pictures = uvec2(0);
    mixed = vec4(0.0);
    towards = vec3(0.0, 0.0, 1.0);
    sun_from = vec4(0.0);
    nearness = vec3[](vec3(0.0), vec3(0.0));
    float shown = picture_shown(seed.normal.x * seed.height, distance(root, frame.eye.xyz));
    // Lamps are too close for a picture.
    if (shown <= 0.0 || view != 0 && frame.views[view].perspective != 0) {
        gl_Position = vec4(0.0);
        return;
    }
    vec3 to_eye = normalize(view == 0 ? frame.eye.xyz - middle : frame.sun_direction.xyz);
    // Straight from above, the picture's axes have no direction.
    to_eye = normalize(vec3(to_eye.x + 1e-4, to_eye.y, to_eye.z + 1e-4));
    towards = to_eye;
    vec3 right = normalize(cross(vec3(0.0, 1.0, 0.0), to_eye));
    vec3 up = cross(to_eye, right);
    float level = length(to_eye.xz);
    vec3 from_middle = right * (corner.x * size.x) + up * (corner.y * (size.y * level + size.x * abs(to_eye.y)));

    // The plant is turned, so it is seen from another side.
    float around = (atan(to_eye.x, to_eye.z) - seed.turned) / TURN;
    around = fract(around) * float(AROUND);
    float rise = asin(clamp(to_eye.y, -1.0, 1.0));
    uint row = rise > 0.5 * (RISES[1] + RISES[2]) ? 2 : rise > 0.5 * (RISES[0] + RISES[1]) ? 1 : 0;
    uint first = uint(around);
    pictures = row * AROUND + uvec2(first % AROUND, (first + 1) % AROUND);
    for (int i = 0; i < 2; i++) {
        float angle = float(pictures[i] % AROUND) / float(AROUND) * TURN + seed.turned;
        vec3 way = vec3(sin(angle) * cos(RISES[row]), sin(RISES[row]), cos(angle) * cos(RISES[row]));
        vec3 x = vec3(cos(angle), 0.0, -sin(angle));
        vec3 y = cross(way, x);
        vec2 extent = vec2(size.x, size.y * cos(RISES[row]) + size.x * sin(RISES[row]));
        // The ray through the corner, from where it is as far in front of the middle as the picture's plane.
        float along = dot(to_eye, way);
        vec3 start = from_middle - to_eye * (dot(from_middle, way) / along);
        vec2 place = vec2(dot(start, x), -dot(start, y)) / extent * 0.5 + 0.5;
        vec2 slope = vec2(dot(to_eye, x), -dot(to_eye, y)) / (along * extent) * 0.5 * radius;
        nearness[i] = vec3(dot(to_eye, x) * extent.x, -dot(to_eye, y) * extent.y, along * radius) / radius;
        if (i == 0) {
            places.xy = place;
            slopes.xy = slope;
        } else {
            places.zw = place;
            slopes.zw = slope;
        }
    }
    // Mostly one of them, as two at once are blurred.
    mixed = vec4(smoothstep(0.3, 0.7, fract(around)), shown, radius, seed.normal.y);

    // The first of the four directions is up, and the others are LOW above the horizon, around the plant. What a point sees of
    // the sun is taken to be a linear function of the direction.
    const float LOW = 0.35;
    vec3 sun = frame.sun_direction.xyz;
    float side = atan(sun.x, sun.z) - seed.turned;
    float from_up = (sun.y - sin(LOW)) / (1.0 - sin(LOW));
    float to_side = length(sun.xz) / cos(LOW) * 2.0 / 3.0;
    sun_from.x = from_up;
    for (int i = 0; i < 3; i++) {
        sun_from[i + 1] = (1.0 - from_up) / 3.0 + to_side * cos(side - float(i) * TURN / 3.0);
    }

    vec3 still = middle + from_middle;
    float high = clamp((still.y - root.y) / (2.0 * size.y), 0.0, 1.0);
    wind = frame.wind;
    vec3 world = swayed(still, root.xz, high * 0.7, 0.5);
    out_position = world;
    if (frame.temporal != 0) {
        wind = frame.wind_before;
        out_now = (frame.motion_matrices[0] * vec4(world, 1.0)).xyw;
        out_before = (frame.motion_matrices[1] * vec4(swayed(still, root.xz, high * 0.7, 0.5), 1.0)).xyw;
    }
    gl_Position = frame.views[view].matrix * vec4(world + (view == 0 ? vec3(0.0) : to_eye * radius * IN_FRONT), 1.0);
}
