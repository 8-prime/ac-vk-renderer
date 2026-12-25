#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "sample.glsl"

layout(constant_id = 0) const bool ALPHA_TEST = false;
layout(constant_id = 1) const bool MULTISAMPLED = false;
layout(constant_id = 2) const bool GLOSS_IN_ALPHA = false;

layout(set = 1, binding = 0) uniform sampler2DArrayShadow shadow_map;

layout(location = 0) in vec3 position;
layout(location = 1) in vec3 vertex_normal;
layout(location = 2) in vec2 uv;
layout(location = 3) in vec3 vertex_tangent;
layout(location = 4) flat in uint material_index;

layout(location = 0) out vec4 result;

vec3 mapped_normal(vec3 n, uint normal_map) {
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
    View cascade = frame.views[1];
    // Moves the point off the surface, more so where the light grazes it.
    vec3 offset = n * cascade.texel * (1.0 + 2.0 * (1.0 - facing));
    vec3 at = (cascade.matrix * vec4(position + offset, 1.0)).xyz;
    vec2 uv = at.xy * 0.5 + 0.5;
    vec2 texel = 1.0 / textureSize(shadow_map, 0).xy;
    float sum = 0.0;
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            sum += texture(shadow_map, vec4(uv + vec2(x, y) * texel, 0.0, at.z));
        }
    }
    return sum / 9.0;
}

void main() {
    Material material = frame.materials.at[material_index];
    vec4 color = sample_map(material.maps[0], uv);
    // Whatever the depth pre-pass did not draw at all. The depth test does the rest.
    if (ALPHA_TEST && coverage(color.a, material.alpha_ref, MULTISAMPLED) <= 0.0) {
        discard;
    }
    bool detail = (material.flags & DETAIL_MAP) != 0;
    if (detail) {
        vec3 paint = sample_map(material.maps[2], uv * material.detail_scale).rgb;
        color.rgb *= mix(paint, vec3(1.0), color.a);
    }

    if ((material.flags & LAYERS) != 0) {
        vec2 at = (material.flags & LAYERS_FROM_TOP) != 0 ? position.xz : uv;
        vec4 mask = sample_map(material.maps[3], uv);
        vec4 sum = vec4(0.0);
        for (int i = 0; i < 4; i++) {
            sum += sample_map(material.maps[4 + i], at * material.layer_scales[i]) * mask[i];
        }
        color *= sum;
    }

    vec3 flat_normal = normalize(vertex_normal);
    vec3 n = flat_normal;
    if ((material.flags & NORMAL_MAP) != 0) {
        n = mapped_normal(flat_normal, material.maps[1]);
    }
    vec3 to_sun = frame.sun_direction.xyz;
    vec3 sun = frame.sun.rgb;
    float facing = max(dot(n, to_sun), 0.0);
    float lit = facing > 0.0 ? sunlight(flat_normal, facing) : 0.0;

    vec3 light = material.ambient * mix(frame.ground.rgb, frame.sky.rgb, n.y * 0.5 + 0.5);
    light += material.diffuse * facing * lit * sun;
    vec3 halfway = normalize(to_sun + normalize(frame.eye.xyz - position));
    // Opaque surfaces have their gloss in the alpha channel, unless paint uses it. For others it
    // is their opacity, which the blending applies.
    float gloss = GLOSS_IN_ALPHA && !detail ? color.a : 1.0;
    float highlight = gloss * material.specular
        * pow(max(dot(n, halfway), 0.0), max(material.shininess, 1.0));
    color.rgb = color.rgb * (light + material.emissive) + highlight * lit * sun;
    result = color;
}
