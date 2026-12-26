// The light that lenses and eyes spread around bright things. Needs scene.glsl.
layout(set = 1, binding = 15) uniform texture2D glow_map;
layout(set = 3, binding = 3) uniform sampler glow_sampler;

vec3 glow_at(vec2 pixel) {
    if (frame.glow == 0.0) {
        return vec3(0.0);
    }
    return textureLod(sampler2D(glow_map, glow_sampler), (pixel + 0.5) / vec2(frame.size), 0.0).rgb;
}
