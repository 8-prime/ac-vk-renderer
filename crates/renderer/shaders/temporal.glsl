// Blends each picture with the earlier ones, moved to where things are now. temporal.comp and temporal_ms.comp say
// how to read the samples of a pixel. After B. Karis, "High Quality Temporal Supersampling" (2014).
#extension GL_EXT_samplerless_texture_functions : require
#include "scene.glsl"
#include "tone.glsl"
#include "glow.glsl"

layout(local_size_x = 8, local_size_y = 8) in;

// What this shader made in the last frame, and now.
layout(set = 2, binding = 0) uniform texture2D before;
layout(set = 2, binding = 1, rgba16f) uniform writeonly image2D target;

// How much a new picture counts, where things stand still and where they move fast. There, nobody sees flicker, but
// all that is blended gets softer.
const float NEW = 0.1;
const float NEW_IN_MOTION = 0.25;

int sample_count();
vec3 light_at(ivec2 at, int number);
// Of the first sample. z is the depth.
vec3 motion_at(ivec2 at);

// Brightness, and two differences of colours. Neighbours differ mostly in the first.
vec3 to_ycocg(vec3 c) {
    return vec3(0.25 * c.r + 0.5 * c.g + 0.25 * c.b, 0.5 * c.r - 0.5 * c.b, -0.25 * c.r + 0.5 * c.g - 0.25 * c.b);
}

vec3 from_ycocg(vec3 c) {
    return vec3(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

vec3 color_at(ivec2 at, vec3 glow) {
    vec3 sum = vec3(0.0);
    for (int i = 0; i < sample_count(); i++) {
        sum += tone_map(max(mix(light_at(at, i), glow, frame.glow) * frame.exposure, vec3(0.0)));
    }
    return sum / float(sample_count());
}

// With a filter that keeps edges sharp (Catmull-Rom), from 5 places between the texels.
vec3 earlier(vec2 uv) {
    vec2 size = vec2(frame.size);
    vec2 at = uv * size;
    vec2 middle = floor(at - 0.5) + 0.5;
    vec2 f = at - middle;
    vec2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    vec2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    vec2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    vec2 w3 = f * f * (-0.5 + 0.5 * f);
    vec2 w12 = w1 + w2;
    vec2 p0 = (middle - 1.0) / size;
    vec2 p12 = (middle + w2 / w12) / size;
    vec2 p3 = (middle + 2.0) / size;
    vec4 sum = vec4(textureLod(sampler2D(before, glow_sampler), p12, 0.0).rgb, 1.0) * w12.x * w12.y;
    sum += vec4(textureLod(sampler2D(before, glow_sampler), vec2(p12.x, p0.y), 0.0).rgb, 1.0) * w12.x * w0.y;
    sum += vec4(textureLod(sampler2D(before, glow_sampler), vec2(p0.x, p12.y), 0.0).rgb, 1.0) * w0.x * w12.y;
    sum += vec4(textureLod(sampler2D(before, glow_sampler), vec2(p3.x, p12.y), 0.0).rgb, 1.0) * w3.x * w12.y;
    sum += vec4(textureLod(sampler2D(before, glow_sampler), vec2(p12.x, p3.y), 0.0).rgb, 1.0) * w12.x * w3.y;
    return max(sum.rgb / sum.a, vec3(0.0));
}

void main() {
    ivec2 at = ivec2(gl_GlobalInvocationID.xy);
    ivec2 last = ivec2(frame.size) - 1;
    if (any(greaterThan(at, last))) {
        return;
    }
    // It changes slowly from pixel to pixel.
    vec3 glow = glow_at(vec2(at));
    vec3 now = vec3(0.0);
    vec3 mean = vec3(0.0);
    vec3 squares = vec3(0.0);
    // The motion of the closest thing, so that its edges move with it.
    vec3 closest = vec3(0.0);
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            ivec2 there = clamp(at + ivec2(x, y), ivec2(0), last);
            vec3 color = to_ycocg(color_at(there, glow));
            mean += color / 9.0;
            squares += color * color / 9.0;
            if (x == 0 && y == 0) {
                now = color;
            }
            vec3 motion = motion_at(there);
            closest = motion.z > closest.z ? motion : closest;
        }
    }
    vec2 uv = (vec2(at) + 0.5) / vec2(frame.size);
    vec2 motion = closest.xy;
    if (closest.z <= 0.0) {
        // The sky is infinitely far away.
        vec2 screen = uv * 2.0 - 1.0;
        vec3 direction = frame.forward.xyz + frame.right.xyz * screen.x - frame.up.xyz * screen.y;
        vec4 old = frame.motion_matrices[1] * vec4(direction, 0.0);
        motion = old.w > 0.0 ? (screen - old.xy / old.w) * 0.5 : vec2(2.0);
    }
    vec2 from = uv - motion;
    vec3 color = now;
    if (frame.has_history != 0 && all(greaterThanEqual(from, vec2(0.0))) && all(lessThanEqual(from, vec2(1.0)))) {
        // What is not between the colours around must have come from something else. Where nearly nothing moves, it
        // is more likely a thin thing that this frame has missed.
        float pixels = length(motion * vec2(frame.size));
        float still = 1.0 - smoothstep(0.2, 2.0, pixels);
        vec3 spread = mix(1.25, 2.5, still) * sqrt(max(squares - mean * mean, vec3(0.0))) + 1e-4;
        vec3 old = to_ycocg(earlier(from));
        vec3 off = abs(old - mean) / spread;
        float most = max(max(off.x, off.y), off.z);
        old = most > 1.0 ? mean + (old - mean) / most : old;
        color = mix(old, now, mix(NEW, NEW_IN_MOTION, smoothstep(2.0, 16.0, pixels)));
    }
    imageStore(target, at, vec4(max(from_ycocg(color), vec3(0.0)), 1.0));
}
