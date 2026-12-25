// For shaders that write one side of a cube of images.

layout(set = 2, binding = 1, rgba16f) uniform writeonly image2D target;

layout(push_constant) uniform Constants {
    Frame frame;
    uint side;
    float roughness;
};

// The direction of a place on a side, from -1 to 1. Vulkan defines this.
vec3 cube_direction(uint side, vec2 at) {
    switch (side) {
        case 0: return vec3(1.0, -at.y, -at.x);
        case 1: return vec3(-1.0, -at.y, at.x);
        case 2: return vec3(at.x, 1.0, at.y);
        case 3: return vec3(at.x, -1.0, -at.y);
        case 4: return vec3(at.x, -at.y, 1.0);
        default: return vec3(-at.x, -at.y, -1.0);
    }
}

vec3 target_direction() {
    vec2 at = (vec2(gl_GlobalInvocationID.xy) + 0.5) / vec2(imageSize(target)) * 2.0 - 1.0;
    return normalize(cube_direction(side, at));
}

bool outside() {
    return any(greaterThanEqual(ivec2(gl_GlobalInvocationID.xy), imageSize(target)));
}
