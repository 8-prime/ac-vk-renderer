// Like texture(), but also right where `uv` is constant. lavapipe's anisotropic filter gives NaN
// without a gradient.
vec4 sample_map(sampler2D map, vec2 uv) {
    vec2 dx = dFdx(uv);
    vec2 dy = dFdy(uv);
    if (max(dot(dx, dx), dot(dy, dy)) < 1e-20) {
        return textureLod(map, uv, 0.0);
    }
    return textureGrad(map, uv, dx, dy);
}
