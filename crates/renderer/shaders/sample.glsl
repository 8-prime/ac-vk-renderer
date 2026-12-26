layout(set = 0, binding = 0) uniform sampler2D textures[];

// Like texture(), but also right where `uv` is constant. lavapipe's anisotropic filter gives NaN
// without a gradient.
vec4 sample_map(uint map, vec2 uv) {
    // Blended pictures have more samples, so they can show finer textures.
    float finer = frame.temporal != 0 ? 0.7 : 1.0;
    vec2 dx = dFdx(uv) * finer;
    vec2 dy = dFdy(uv) * finer;
    if (max(dot(dx, dx), dot(dy, dy)) < 1e-20) {
        return textureLod(textures[nonuniformEXT(map)], uv, 0.0);
    }
    return textureGrad(textures[nonuniformEXT(map)], uv, dx, dy);
}

// The share of a pixel that a cut-out surface covers. With multisampling, it goes from 0 to 1
// within one pixel, else it is one of both.
float coverage(float alpha, float limit, bool smooth_edge) {
    if (smooth_edge) {
        return clamp((alpha - limit) / max(fwidth(alpha), 1e-4) + 0.5, 0.0, 1.0);
    }
    return alpha < limit ? 0.0 : 1.0;
}
