layout(set = 0, binding = 0) uniform sampler2D textures[];

// lavapipe, whose anisotropic filter gives NaN where `uv` is constant.
layout(constant_id = 4) const bool SOFTWARE = false;

// With given gradients, so it may be called for some pixels only. Slower than `sample_map` on a GPU.
vec4 sample_with_gradients(uint map, vec2 uv, vec2 dx, vec2 dy) {
    if (SOFTWARE && max(dot(dx, dx), dot(dy, dy)) < 1e-20) {
        return textureLod(textures[nonuniformEXT(map)], uv, 0.0);
    }
    return textureGrad(textures[nonuniformEXT(map)], uv, dx, dy);
}

// Blended pictures have more samples, so they can show finer textures.
float finer() {
    return frame.temporal != 0 ? 0.7 : 1.0;
}

vec4 sample_map(uint map, vec2 uv) {
    if (SOFTWARE) {
        return sample_with_gradients(map, uv, dFdx(uv) * finer(), dFdy(uv) * finer());
    }
    // The bias is the logarithm of `finer`.
    return texture(textures[nonuniformEXT(map)], uv, frame.temporal != 0 ? -0.515 : 0.0);
}

// The share of a pixel that a cut-out surface covers. With multisampling, it goes from 0 to 1
// within one pixel, else it is one of both.
float coverage(float alpha, float limit, bool smooth_edge) {
    if (smooth_edge) {
        return clamp((alpha - limit) / max(fwidth(alpha), 1e-4) + 0.5, 0.0, 1.0);
    }
    return alpha < limit ? 0.0 : 1.0;
}
