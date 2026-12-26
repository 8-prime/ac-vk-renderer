// What the film of water on a wet road mirrors, as far as the picture shows it: follows the reflected rays through the
// depth image. The road already has the reflections of the closest cubes, so the result is only the difference to
// them. reflections.comp and reflections_ms.comp say how to read the depth.
#extension GL_EXT_samplerless_texture_functions : require
#include "scene.glsl"
#include "light.glsl"

layout(local_size_x = 8, local_size_y = 8) in;

// See `water` in surface.glsl.
layout(set = 1, binding = 11) uniform texture2D water_map;
layout(set = 1, binding = 12) uniform texture2D light_map;
layout(set = 1, binding = 13, rgba16f) uniform writeonly image2D target;
layout(set = 1, binding = 15) uniform texture2D blurred;
layout(set = 3, binding = 3) uniform sampler smooth_sampler;

const int STEPS = 40;
const int REFINED = 5;
const int RAYS = 4;

float depth_at(ivec2 at);

// From the eye, along the axes of the picture. z is the distance along the view.
vec3 to_view(vec3 way) {
    return vec3(dot(way, normalize(frame.right.xyz)), dot(way, normalize(frame.up.xyz)), dot(way, normalize(frame.forward.xyz)));
}

vec2 to_screen(vec3 place) {
    vec2 half_size = vec2(length(frame.right.xyz), length(frame.up.xyz));
    return vec2(place.x, -place.y) / (place.z * half_size) * 0.5 + 0.5;
}

// The light from a direction. Alpha is 0 if the picture does not show it, and 1 if it does.
vec4 seen(vec3 from, vec3 way, float roughness, float start) {
    // Where the ray leaves the picture's depth: at the near plane, or infinitely far away.
    bool away = way.z > 0.0;
    float most = away ? 0.0 : (from.z - frame.near) / max(-way.z, 1e-6);
    vec2 first = to_screen(from);
    vec2 last = away ? to_screen(way) : to_screen(from + way * most);
    float first_near = 1.0 / from.z;
    float last_near = away ? 0.0 : 1.0 / frame.near;
    // Up to the edge of the picture.
    vec2 along = last - first;
    vec2 edge = mix(vec2(0.0), vec2(1.0), greaterThan(along, vec2(0.0)));
    vec2 parts = mix(vec2(1e9), (edge - first) / along, greaterThan(abs(along), vec2(1e-6)));
    float part = min(min(parts.x, parts.y), 1.0);
    vec2 size = vec2(frame.size);
    ivec2 border = ivec2(frame.size) - 1;
    float pixels = length(along * part * size);
    if (pixels < 1.0) {
        return vec4(0.0);
    }
    // At least a pixel per step.
    int steps = min(STEPS, int(ceil(pixels)));
    float before = 0.0;
    float hit = -1.0;
    for (int i = 0; i < steps; i++) {
        // Denser at first, where things touch the road.
        float share = (float(i) + start) / float(steps);
        float now = part * share * mix(share, 1.0, 0.35);
        vec2 uv = first + along * now;
        float ray = 1.0 / max(mix(first_near, last_near, now), 1e-6);
        float there = frame.near / max(depth_at(min(ivec2(uv * size), border)), 1e-9);
        float step_depth = abs(ray - 1.0 / max(mix(first_near, last_near, before), 1e-6));
        // Nobody knows how thick things are.
        if (ray > there * 1.002 + 0.01 && ray < there + max(0.4 + 0.03 * there, step_depth * 1.5)) {
            float low = before;
            float high = now;
            for (int j = 0; j < REFINED; j++) {
                float middle = 0.5 * (low + high);
                uv = first + along * middle;
                ray = 1.0 / max(mix(first_near, last_near, middle), 1e-6);
                there = frame.near / max(depth_at(min(ivec2(uv * size), border)), 1e-9);
                if (ray > there) {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            hit = high;
            break;
        }
        before = now;
    }
    if (hit < 0.0) {
        // Nothing was in the way: the sky, if the picture shows it there.
        if (!away || part < 1.0 || depth_at(min(ivec2(last * size), border)) > 0.0) {
            return vec4(0.0);
        }
        hit = 1.0;
    }
    vec2 uv = first + along * hit;
    // Fades out before the edges of the picture.
    vec2 inside = smoothstep(vec2(0.0), vec2(0.08), min(uv, 1.0 - uv));
    // The rays of rough surfaces stand for all those between them.
    float width = roughness * roughness * 0.35 * hit * length(along * size);
    float level = log2(max(width, 1.0));
    vec3 light = level < 0.5 ? textureLod(sampler2D(light_map, smooth_sampler), uv, 0.0).rgb
        : textureLod(sampler2D(blurred, smooth_sampler), uv, level - 1.0).rgb;
    return vec4(light, inside.x * inside.y);
}

void main() {
    ivec2 at = ivec2(gl_GlobalInvocationID.xy);
    if (any(greaterThanEqual(at, ivec2(frame.size)))) {
        return;
    }
    vec4 water = texelFetch(water_map, at, 0);
    float depth = depth_at(at);
    if (water.b < 0.01 || depth <= 0.0) {
        imageStore(target, at, vec4(0.0));
        return;
    }
    water.rga /= water.b;
    vec3 n = vec3(water.r * 2.0 - 1.0, 0.0, water.g * 2.0 - 1.0);
    n.y = sqrt(max(1.0 - dot(n, n), 0.0));
    vec2 screen = (vec2(at) + 0.5) / vec2(frame.size) * 2.0 - 1.0;
    float far = frame.near / depth;
    vec3 way = (frame.forward.xyz + frame.right.xyz * screen.x - frame.up.xyz * screen.y) * far;
    vec3 place = frame.eye.xyz + way;
    vec3 to_eye = -normalize(way);
    float roughness = water.a;
    float nv = max(dot(n, to_eye), 1e-3);

    vec2 table = textureSize(reflected_part, 0);
    vec2 part = textureLod(reflected_part, vec2(nv, roughness) * (table - 1.0) / table + 0.5 / table, 0.0).rg;
    float strength = water.b * (0.02 * part.x + part.y);

    // Off the road, as the depth is not exact.
    vec3 from = to_view(way + n * (0.002 * far + 0.005));
    vec3 side = normalize(cross(abs(n.z) < 0.9 ? vec3(0.0, 0.0, 1.0) : vec3(1.0, 0.0, 0.0), n));
    vec3 other = cross(n, side);
    float a = roughness * roughness;
    int rays = roughness < 0.06 ? 1 : RAYS;
    vec4 sum = vec4(0.0);
    float weight = 0.0;
    float pattern = pixel_pattern(vec2(at));
    float other_pattern = pixel_pattern(vec2(at.y + 37, at.x + 11));
    for (int i = 0; i < rays; i++) {
        vec3 halfway = n;
        if (rays > 1) {
            // Small mirrors by the GGX distribution, without the rarest ones.
            float x = (float(i) + pattern) / float(rays) * 0.85;
            float angle = 6.2831853 * fract(other_pattern + float(i) * 0.61803399);
            float cosine = sqrt((1.0 - x) / (1.0 + (a * a - 1.0) * x));
            float sine = sqrt(max(1.0 - cosine * cosine, 0.0));
            halfway = side * (sine * cos(angle)) + other * (sine * sin(angle)) + n * cosine;
        }
        vec3 mirror = reflect(-to_eye, halfway);
        if (mirror.y <= 0.01) {
            // Below the road. The surface would throw it up again.
            mirror.y = abs(mirror.y) + 0.01;
        }
        mirror = normalize(mirror);
        vec4 found = seen(from, to_view(mirror), roughness, fract(pattern + float(i) * 0.38));
        // One very bright point must not decide alone.
        float share = 1.0 / (1.0 + dot(found.rgb, BRIGHTNESS) * frame.exposure);
        sum += vec4(found.rgb * found.a, found.a) * share;
        weight += share;
    }
    sum /= weight;
    // The same as `shine` in surface.glsl has added.
    Arriving light = arriving_light(place + n * 0.5);
    vec3 cube = reflected_light(place, reflect(-to_eye, n), roughness, light);
    vec3 left = through_haze(vec3(1.0), place) - through_haze(vec3(0.0), place);
    imageStore(target, at, vec4(clamp(sum.rgb - cube * sum.a, vec3(-60000.0), vec3(60000.0)), strength * left.g));
}
