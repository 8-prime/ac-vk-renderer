// Finds how much of its surroundings a point sees within a short distance, from the depth image. Also looks for
// things that shade the point from close by, for which the shadow maps are too coarse.
// After J. Jimenez et al., "Practical Realtime Strategies for Accurate Indirect Occlusion" (2016).
#extension GL_EXT_samplerless_texture_functions : require
#include "scene.glsl"

layout(local_size_x = 8, local_size_y = 8) in;

// Few directions and steps, or more.
layout(constant_id = 0) const bool FINE = false;

layout(set = 1, binding = 3) uniform texture2D normals;
layout(set = 1, binding = 5, rgba8) uniform writeonly image2D target;

const float PI = 3.14159265;
// How far away things may be to count, in metres.
const float REACH = 1.5;
// In pixels. Further ones would miss each other in the cache.
const float MOST_PIXELS = 160.0;
// How far to look for what shades a point.
const float CONTACT_PIXELS = 20.0;

float depth_at(ivec2 at);

// From the eye. x and y go to the right and up in the picture, z is the distance along the view.
vec3 place_at(ivec2 at, float depth) {
    vec2 screen = (vec2(at) + 0.5) / vec2(frame.size) * 2.0 - 1.0;
    float far = frame.near / max(depth, 1e-9);
    return vec3(screen.x * length(frame.right.xyz), -screen.y * length(frame.up.xyz), 1.0) * far;
}

// 0 if something close stands between the point and the sun, from 0 to 1. Follows the way to the sun through the
// depth image for some pixels.
float contact_light(vec3 place, vec3 n, float start) {
    vec3 sun = frame.sun_direction.xyz;
    vec3 to_sun = vec3(dot(sun, normalize(frame.right.xyz)), dot(sun, normalize(frame.up.xyz)),
        dot(sun, normalize(frame.forward.xyz)));
    if (dot(n, to_sun) <= 0.0) {
        return 1.0;
    }
    // As far as the shadow maps may be wrong, which grows with the distance.
    float reach = CONTACT_PIXELS * place.z / frame.views[0].scale;
    // Off the surface, as its depth is not exact.
    vec3 from = place + n * (0.0015 * place.z);
    vec2 half_size = vec2(length(frame.right.xyz), length(frame.up.xyz));
    int steps = FINE ? 12 : 6;
    for (int i = 0; i < steps; i++) {
        float part = (float(i) + start) / float(steps);
        vec3 there = from + to_sun * (reach * part);
        if (there.z <= frame.near) {
            break;
        }
        vec2 screen = vec2(there.x, -there.y) / (there.z * half_size) * 0.5 + 0.5;
        ivec2 at = ivec2(floor(screen * vec2(frame.size)));
        if (any(lessThan(at, ivec2(0))) || any(greaterThanEqual(at, ivec2(frame.size)))) {
            break;
        }
        float before = there.z - frame.near / max(depth_at(at), 1e-9);
        // Nobody knows how thick things are. Far ones in front would throw shadows on all behind them.
        if (before > 0.0005 * place.z && before < 0.2 * reach) {
            // It ends softly.
            return smoothstep(0.6, 1.0, part);
        }
    }
    return 1.0;
}

void main() {
    ivec2 at = ivec2(gl_GlobalInvocationID.xy);
    ivec2 size = ivec2(frame.size);
    if (any(greaterThanEqual(at, size))) {
        return;
    }
    float depth = depth_at(at);
    vec3 world_normal = texelFetch(normals, at, 0).xyz * 2.0 - 1.0;
    if (depth <= 0.0 || dot(world_normal, world_normal) < 0.25) {
        imageStore(target, at, vec4(1.0));
        return;
    }
    vec3 place = place_at(at, depth);
    vec3 n = normalize(vec3(dot(world_normal, normalize(frame.right.xyz)),
        dot(world_normal, normalize(frame.up.xyz)), dot(world_normal, normalize(frame.forward.xyz))));
    vec3 to_eye = -normalize(place);
    // Pixels of the reach at this distance. Close to the surface, depth is not exact enough.
    float pixels = min(REACH * frame.views[0].scale / place.z, MOST_PIXELS);
    // A pattern of 4x4 pixels, which the blur removes.
    int cell = (at.x & 3) + 4 * (at.y & 3);
    const int ORDER[16] = int[](0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5);
    float turn = (float(ORDER[cell]) + 0.5) / 16.0;
    float lit = contact_light(place, n, turn);
    if (pixels < 1.5) {
        imageStore(target, at, vec4(1.0, lit, 1.0, 1.0));
        return;
    }

    int directions = FINE ? 3 : 1;
    int steps = FINE ? 6 : 4;
    float start = fract(float(ORDER[cell]) * 0.61803399 + 0.5);

    float seen = 0.0;
    for (int i = 0; i < directions; i++) {
        float angle = (float(i) + turn) / float(directions) * PI;
        vec2 along = vec2(cos(angle), sin(angle));
        vec3 line = vec3(along, 0.0);
        // The plane through the eye and the line.
        vec3 across = normalize(cross(line, to_eye));
        vec3 tangent = cross(to_eye, across);
        vec3 in_plane = n - across * dot(n, across);
        float weight = length(in_plane);
        float cosine = clamp(dot(in_plane, to_eye) / max(weight, 1e-5), -1.0, 1.0);
        float slope = sign(dot(in_plane, tangent)) * acos(cosine);

        for (int side = 0; side < 2; side++) {
            float way = side == 0 ? -1.0 : 1.0;
            // The horizon that the surface itself has on this side.
            float lowest = cos(slope + way * PI / 2.0);
            float highest = lowest;
            for (int j = 0; j < steps; j++) {
                float part = (float(j) + start) / float(steps);
                float far = max(part * part * pixels, float(j) + 1.0);
                ivec2 there = at + ivec2(round(vec2(along.x, -along.y) * way * far));
                if (any(lessThan(there, ivec2(0))) || any(greaterThanEqual(there, size))) {
                    break;
                }
                vec3 offset = place_at(there, depth_at(there)) - place;
                float distance_to = length(offset);
                float rise = dot(offset, to_eye) / max(distance_to, 1e-5);
                // Things fade out towards the end of the reach.
                float counts = clamp(2.0 - 2.0 * distance_to / REACH, 0.0, 1.0);
                highest = max(highest, mix(lowest, rise, counts));
            }
            float horizon = way * acos(clamp(highest, -1.0, 1.0));
            horizon = slope + clamp(horizon - slope, -PI / 2.0, PI / 2.0);
            seen += weight * 0.25
                * (cosine + 2.0 * horizon * sin(slope) - cos(2.0 * horizon - slope));
        }
    }
    seen = clamp(seen / float(directions), 0.0, 1.0);
    imageStore(target, at, vec4(seen, lit, 1.0, 1.0));
}
