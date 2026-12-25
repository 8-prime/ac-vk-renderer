// Writes the farthest depth of each 2x2 texels of the source. Reversed depth: 0 is far.
layout(local_size_x = 8, local_size_y = 8) in;

layout(set = 2, binding = 1, r32f) uniform writeonly image2D target;

layout(push_constant) uniform Constants {
    uvec2 source_size;
};

float farthest(ivec2 at);

void main() {
    ivec2 at = ivec2(gl_GlobalInvocationID.xy);
    if (any(greaterThanEqual(at, imageSize(target)))) {
        return;
    }
    float depth = 1.0;
    for (int i = 0; i < 4; i++) {
        ivec2 from = min(at * 2 + ivec2(i & 1, i >> 1), ivec2(source_size) - 1);
        depth = min(depth, farthest(from));
    }
    imageStore(target, at, vec4(depth));
}
