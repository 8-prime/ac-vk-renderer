#version 460
#extension GL_GOOGLE_include_directive : require
#include "frame.glsl"
#include "sample.glsl"

layout(constant_id = 0) const bool ALPHA_TEST = false;
layout(constant_id = 1) const bool GLOSS_IN_ALPHA = false;

layout(set = 0, binding = 1) uniform sampler2DShadow shadow_map;
layout(set = 1, binding = 0) uniform sampler2D diffuse_map;
layout(set = 1, binding = 1) uniform sampler2D normal_map;
layout(set = 1, binding = 2) uniform sampler2D detail_map;
layout(set = 1, binding = 3) uniform sampler2D layer_mask;
layout(set = 1, binding = 4) uniform sampler2D layer_r;
layout(set = 1, binding = 5) uniform sampler2D layer_g;
layout(set = 1, binding = 6) uniform sampler2D layer_b;
layout(set = 1, binding = 7) uniform sampler2D layer_a;

layout(location = 0) in vec3 position;
layout(location = 1) in vec3 vertex_normal;
layout(location = 2) in vec2 uv;
layout(location = 3) in vec3 vertex_tangent;

layout(location = 0) out vec4 result;

vec3 mapped_normal(vec3 n) {
    vec3 t = vertex_tangent - n * dot(vertex_tangent, n);
    if (dot(t, t) < 1e-8) {
        return n;
    }
    t = normalize(t);
    // The files do not say on which side the bitangent is. It points to where v grows, which
    // the derivatives show, also for mirrored textures.
    vec2 du = vec2(dFdx(uv.x), dFdy(uv.x));
    vec2 dv = vec2(dFdx(uv.y), dFdy(uv.y));
    vec3 along_v = (dFdy(position) * du.x - dFdx(position) * du.y) * (du.x * dv.y - du.y * dv.x);
    vec3 b = cross(n, t);
    b = dot(b, along_v) < 0.0 ? -b : b;
    vec3 m = sample_map(normal_map, uv).xyz * 2.0 - 1.0;
    vec3 mapped = t * m.x + b * m.y + n * m.z;
    return dot(mapped, mapped) < 1e-8 ? n : normalize(mapped);
}

// 1 in the sun, 0 in the shadow.
float sunlight(vec3 n, float facing) {
    // Moves the point off the surface, more so where the light grazes it.
    vec3 offset = n * shadow_texel.x * (1.0 + 2.0 * (1.0 - facing));
    vec3 at = (shadow * vec4(position + offset, 1.0)).xyz;
    vec2 texel = 1.0 / textureSize(shadow_map, 0);
    float sum = 0.0;
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            sum += texture(shadow_map, vec3(at.xy + vec2(x, y) * texel, at.z));
        }
    }
    return sum / 9.0;
}

void main() {
    vec4 color = sample_map(diffuse_map, uv);
    if (ALPHA_TEST && color.a < alpha_ref) {
        discard;
    }
    if ((flags & DETAIL_MAP) != 0) {
        color.rgb *= mix(sample_map(detail_map, uv * detail_scale).rgb, vec3(1.0), color.a);
    }

    if ((flags & LAYERS) != 0) {
        vec2 at = (flags & LAYERS_FROM_TOP) != 0 ? position.xz : uv;
        vec4 mask = sample_map(layer_mask, uv);
        color *= sample_map(layer_r, at * layer_scales[0]) * mask.r
            + sample_map(layer_g, at * layer_scales[1]) * mask.g
            + sample_map(layer_b, at * layer_scales[2]) * mask.b
            + sample_map(layer_a, at * layer_scales[3]) * mask.a;
    }

    vec3 flat_normal = normalize(vertex_normal);
    vec3 n = (flags & NORMAL_MAP) != 0 ? mapped_normal(flat_normal) : flat_normal;
    vec3 to_sun = sun_direction.xyz;
    float facing = max(dot(n, to_sun), 0.0);
    float lit = facing > 0.0 ? sunlight(flat_normal, facing) : 0.0;

    vec3 light = ambient * mix(ground.rgb, sky.rgb, n.y * 0.5 + 0.5);
    light += diffuse * facing * lit * sun.rgb;
    vec3 halfway = normalize(to_sun + normalize(eye.xyz - position));
    // Opaque surfaces have their gloss in the alpha channel, unless paint uses it. For others it
    // is their opacity, which the blending applies.
    float gloss = GLOSS_IN_ALPHA && (flags & DETAIL_MAP) == 0 ? color.a : 1.0;
    float highlight = gloss * specular * pow(max(dot(n, halfway), 0.0), max(shininess, 1.0));
    color.rgb = color.rgb * (light + emissive) + highlight * lit * sun.rgb;
    result = color;
}
