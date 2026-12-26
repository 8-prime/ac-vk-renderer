// Averages the pattern of 4x4 pixels in the occlusion and contact shadows, but not over the edges of things.
#extension GL_EXT_samplerless_texture_functions : require
#include "scene.glsl"

layout(local_size_x = 8, local_size_y = 8) in;

layout(set = 1, binding = 6) uniform texture2D source;
layout(set = 1, binding = 8, rgba8) uniform writeonly image2D target;

float depth_at(ivec2 at);

void main() {
    ivec2 at = ivec2(gl_GlobalInvocationID.xy);
    ivec2 last = ivec2(frame.size) - 1;
    if (any(greaterThan(at, last))) {
        return;
    }
    float depth = depth_at(at);
    // 1 / distance changes evenly over a flat surface in the picture, and depth is just that.
    vec2 slope;
    for (int axis = 0; axis < 2; axis++) {
        ivec2 to = axis == 0 ? ivec2(1, 0) : ivec2(0, 1);
        float before = depth - depth_at(max(at - to, ivec2(0)));
        float after = depth_at(min(at + to, last)) - depth;
        slope[axis] = abs(before) < abs(after) ? before : after;
    }
    vec2 sum = vec2(0.0);
    float weights = 0.0;
    for (int y = -2; y < 2; y++) {
        for (int x = -2; x < 2; x++) {
            ivec2 there = clamp(at + ivec2(x, y), ivec2(0), last);
            float expected = depth + dot(slope, vec2(there - at));
            float off = abs(depth_at(there) - expected) / max(depth, 1e-9);
            float weight = max(1.0 - off * 40.0, 0.0) + 1e-3;
            sum += texelFetch(source, there, 0).rg * weight;
            weights += weight;
        }
    }
    imageStore(target, at, vec4(sum / weights, 1.0, 1.0));
}
