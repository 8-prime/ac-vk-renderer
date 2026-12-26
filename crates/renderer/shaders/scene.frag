#version 460
#extension GL_GOOGLE_include_directive : require
#extension GL_EXT_samplerless_texture_functions : require
#include "scene.glsl"
#include "sample.glsl"
#include "light.glsl"

layout(constant_id = 0) const bool ALPHA_TEST = false;
layout(constant_id = 1) const bool MULTISAMPLED = false;
layout(constant_id = 2) const bool OPAQUE = false;
// Opaque surfaces have their gloss in the alpha channel. For others it is their opacity.
const bool GLOSS_IN_ALPHA = OPAQUE && !ALPHA_TEST;
// Blended surfaces are not in the depth image that it is made from.
const bool HAS_OCCLUSION = OPAQUE;

layout(set = 1, binding = 0) uniform sampler2DArrayShadow shadow_map;
layout(set = 1, binding = 4) uniform texture2D occlusion_map;

layout(location = 0) in vec3 position;
layout(location = 1) in vec3 vertex_normal;
layout(location = 2) in vec2 uv;
layout(location = 3) in vec3 vertex_tangent;
layout(location = 4) flat in uint material_index;
// A factor for the colour, and how much of the surroundings a plant leaves open.
layout(location = 5) in vec4 tint;

layout(location = 0) out vec4 result;

// `bumps` is a normal from a texture.
vec3 bumped_normal(vec3 n, vec3 bumps) {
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
    vec3 mapped = t * bumps.x + b * bumps.y + n * bumps.z;
    return dot(mapped, mapped) < 1e-8 ? n : normalize(mapped);
}

// Of one shadow map, for a place in its clip space. 1 in the sun, 0 in the shadow.
float filtered_shadow(uint cascade, vec3 at) {
    vec2 uv = at.xy * 0.5 + 0.5;
    vec2 texel = 1.0 / textureSize(shadow_map, 0).xy;
    float sum = 0.0;
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            vec4 place = vec4(uv + vec2(x, y) * texel, cascade, at.z);
            sum += textureGrad(shadow_map, place, vec2(0.0), vec2(0.0));
        }
    }
    return sum / 9.0;
}

// 1 in the sun, 0 in the shadow.
float sunlight(vec3 place, vec3 n, float facing) {
    // Where a map fades into the next one, as a part of its half size.
    const float FADE = 0.1;
    // The largest place that the filter can handle.
    float limit = 1.0 - 4.0 / textureSize(shadow_map, 0).x;
    float lit = 0.0;
    float weight = 1.0;
    // The first map that has the point is the finest one.
    for (uint i = 0; i < frame.cascades; i++) {
        View cascade = frame.views[1 + i];
        // Moves the point off the surface, more so where the light grazes it.
        vec3 offset = n * cascade.texel * (1.0 + 2.0 * (1.0 - facing));
        vec3 at = (cascade.matrix * vec4(place + offset, 1.0)).xyz;
        float border = max(abs(at.x), abs(at.y));
        if (border >= limit || at.z < 0.0 || at.z > 1.0) {
            continue;
        }
        float share = i + 1 < frame.cascades ? min((limit - border) / FADE, 1.0) : 1.0;
        lit += weight * share * filtered_shadow(i, at);
        weight *= 1.0 - share;
        if (weight <= 0.0) {
            break;
        }
    }
    // What is in no map is in the sun.
    return lit + weight;
}

struct Surface {
    vec3 n;
    vec3 to_eye;
    // For light that is reflected in all directions.
    vec3 color;
    // The part that mirrors, from the front.
    vec3 reflectance;
    float roughness;
    float coat;
    float coat_roughness;
    // The normal without bumps, which the coat has.
    vec3 coat_normal;
    float translucency;
    bool leaves;
};

// How much of an even light is mirrored, and how much of it is left for the matt part. Light that
// bounces between the bumps of a rough surface is not lost. After C. Fdez-Aguera, "A Multiple-
// Scattering Microfacet Model for Real-Time Image-based Lighting" (2019).
void even_parts(vec3 reflectance, float nv, float roughness,
                out vec3 once, out vec3 often, out vec3 rest) {
    vec2 size = textureSize(reflected_part, 0);
    vec2 at = vec2(nv, roughness) * (size - 1.0) / size + 0.5 / size;
    vec2 part = textureLod(reflected_part, at, 0.0).rg;
    // What mirrors nothing from the front does not do so at flat angles either.
    vec3 grazing = clamp(reflectance * 50.0, 0.0, 1.0);
    once = reflectance * part.x + grazing * part.y;
    float missed = 1.0 - (part.x + part.y);
    vec3 average = reflectance + (grazing - reflectance) / 21.0;
    often = once * average / (1.0 - missed * average) * missed;
    rest = 1.0 - (once + often);
}

// Light that comes from below the surface as the picture sees it would be a leak.
float mirror_occlusion(float nv, float occlusion, float roughness) {
    return clamp(pow(nv + occlusion, exp2(-16.0 * roughness - 1.0)) - 1.0 + occlusion, 0.0, 1.0);
}

struct Shine {
    // Reflected by the matt part, and mirrored.
    vec3 matt;
    vec3 mirrored;
};

Shine shine(Surface s, vec3 to_sun, vec3 sun, float occlusion) {
    float nv = clamp(dot(s.n, s.to_eye), 0.0, 1.0);
    vec3 once, often, rest;
    even_parts(s.reflectance, nv, s.roughness, once, often, rest);

    // Light that was reflected once by the surroundings brightens the dark parts, in their colour.
    vec3 open = max(vec3(occlusion), pow(vec3(occlusion), 1.0 / (1.0 + 0.8 * s.color)));
    vec3 around = ambient_light(s.n);
    if (s.translucency > 0.0) {
        around = mix(around, ambient_light(-s.n), s.translucency);
    }
    float facing = dot(s.n, to_sun);
    float from_front = max(facing, 0.0) * (1.0 - s.translucency)
        + max(-facing, 0.0) * s.translucency;
    if (s.leaves) {
        // The averages over all directions, whichever way the picture itself is turned.
        around = mix(frame.harmonics[0].rgb, ambient_light(vec3(0.0, 1.0, 0.0)), 0.5);
        from_front = 0.5;
    }
    around *= open;
    vec3 mirror = reflect(-s.to_eye, s.n);
    vec3 seen = reflected_light(position, mirror, s.roughness)
        * mirror_occlusion(nv, occlusion, s.roughness);

    Shine result;
    result.matt = s.color * rest * (around + from_front / PI * sun);
    result.mirrored = once * seen + often * around
        + sun_highlight(s.n, s.to_eye, to_sun, s.reflectance, s.roughness) * sun;

    if (s.coat > 0.0) {
        nv = clamp(dot(s.coat_normal, s.to_eye), 0.0, 1.0);
        even_parts(vec3(0.04), nv, s.coat_roughness, once, often, rest);
        float passes = 1.0 - s.coat * (once + often).x;
        mirror = reflect(-s.to_eye, s.coat_normal);
        seen = reflected_light(position, mirror, s.coat_roughness)
            * mirror_occlusion(nv, occlusion, s.coat_roughness);
        vec3 coat = (once + often) * seen + sun_highlight(s.coat_normal, s.to_eye, to_sun,
            vec3(0.04), s.coat_roughness) * sun;
        result.matt *= passes;
        result.mirrored = result.mirrored * passes + s.coat * coat;
    }
    return result;
}

// Small bumps that a pixel cannot show make a surface rougher. Else they would sparkle.
float widened(float roughness, vec3 n) {
    vec3 dx = dFdx(n);
    vec3 dy = dFdy(n);
    float spread = min(0.5 * (dot(dx, dx) + dot(dy, dy)), 0.18);
    float a = roughness * roughness;
    return sqrt(sqrt(min(a * a + spread, 1.0)));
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

    Surface s;
    s.to_eye = normalize(frame.eye.xyz - position);
    s.coat_normal = normalize(vertex_normal);
    s.n = s.coat_normal;
    if ((material.flags & (NORMAL_MAP | DETAIL_NORMAL_MAP)) != 0) {
        vec3 bumps = vec3(0.0, 0.0, 1.0);
        if ((material.flags & NORMAL_MAP) != 0) {
            bumps = sample_map(material.maps[1], uv).xyz * 2.0 - 1.0;
        }
        if ((material.flags & DETAIL_NORMAL_MAP) != 0) {
            vec2 at = uv * material.detail_normal_scale;
            bumps.xy += sample_map(material.maps[9], at).xy * 2.0 - 1.0;
        }
        s.n = bumped_normal(s.coat_normal, bumps);
    }

    // How smooth the surface is and how much it reflects, as parts of what the material says.
    // Opaque surfaces have this in the alpha channel, unless paint uses it.
    float gloss = GLOSS_IN_ALPHA && !detail ? color.a : 1.0;
    float reflects = gloss;
    float coat = material.coat;
    if ((material.flags & SHINE_MAP) != 0) {
        vec3 map = sample_map(material.maps[8], uv).rgb;
        gloss = map.g;
        reflects = max(map.r, map.b);
        coat *= map.b;
    }
    // AC scales the exponent of its highlight with the gloss.
    s.roughness = min(material.roughness / sqrt(sqrt(max(gloss, 0.01))), 1.0);
    s.roughness = widened(s.roughness, s.n);
    s.coat = coat;
    s.coat_roughness = widened(material.coat_roughness, s.coat_normal);
    s.translucency = material.translucency;
    s.leaves = material.leaves > 0.0;

    float highest = max(max(color.r, color.g), color.b);
    float lowest = min(min(color.r, color.g), color.b);
    float strong = (highest - lowest) / max(highest, 1e-3);
    float metallic = material.metallic * (1.0 - smoothstep(0.45, 0.75, strong));
    color.rgb = clamp(color.rgb * material.albedo * mix(1.0, material.metal_gain, metallic), 0.0, 1.0);
    color.rgb = clamp(color.rgb * tint.rgb, 0.0, 1.0);
    s.color = color.rgb * (1.0 - metallic);
    s.reflectance = mix(vec3(material.reflectance * mix(0.4, 1.0, reflects)), color.rgb, metallic);

    vec3 to_sun = frame.sun_direction.xyz;
    float facing = dot(s.n, to_sun);
    float lit = facing > 0.0 || s.translucency > 0.0 || s.leaves
        // A plant's crossed pictures would shade each other as whole planes.
        ? sunlight(position + to_sun * material.leaves, s.coat_normal, abs(facing)) : 0.0;
    float occlusion = 1.0;
    if (HAS_OCCLUSION && frame.has_occlusion != 0) {
        occlusion = texelFetch(occlusion_map, ivec2(gl_FragCoord.xy), 0).r;
    }
    if ((material.flags & FOLIAGE) != 0) {
        // Leaves are not walls: light comes through between them.
        occlusion = mix(1.0, occlusion, 0.5);
    }
    occlusion *= tint.a;
    Shine light = shine(s, to_sun, frame.sun.rgb * lit, occlusion);
    light.matt += s.color * material.emissive;

    // Blended surfaces add their light to what is behind them. Glass always mirrors fully.
    float alpha = OPAQUE ? 1.0 : color.a;
    bool glass = (material.flags & GLASS) != 0;
    vec3 sum = light.matt * alpha + light.mirrored * (glass ? 1.0 : alpha);
    if (glass) {
        // What is mirrored does not come through.
        vec3 once, often, rest;
        even_parts(s.reflectance, clamp(dot(s.n, s.to_eye), 0.0, 1.0), s.roughness, once, often, rest);
        alpha = 1.0 - (1.0 - alpha) * rest.g;
    }
    // Haze covers what is behind the surface too, but that has its own.
    vec3 added = through_haze(vec3(0.0), position);
    sum = through_haze(sum, position) - added * (1.0 - alpha);
    result = vec4(min(max(sum, vec3(0.0)), vec3(60000.0)), alpha);
}
