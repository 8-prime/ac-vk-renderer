// Everything that is drawn as triangles. With WATER, it also says where water lies on it.
#extension GL_EXT_samplerless_texture_functions : require
#extension GL_EXT_texture_shadow_lod : require
#include "scene.glsl"
#include "sample.glsl"
#include "light.glsl"

layout(constant_id = 0) const bool ALPHA_TEST = false;
layout(constant_id = 1) const bool MULTISAMPLED = false;
layout(constant_id = 2) const bool OPAQUE = false;
// Only leaves and blades of grass from foliage.vert. They are small, so they need less than other things.
layout(constant_id = 3) const bool PLANT = false;
// Opaque surfaces have their gloss in the alpha channel. For others it is their opacity.
const bool GLOSS_IN_ALPHA = OPAQUE && !ALPHA_TEST;
// Blended surfaces are not in the depth image that it is made from.
const bool HAS_OCCLUSION = OPAQUE;

layout(set = 1, binding = 0) uniform sampler2DArrayShadow shadow_map;
layout(set = 1, binding = 4) uniform texture2D occlusion_map;
layout(set = 1, binding = 9) uniform texture2DArray shadow_depth;

// The pictures of the car's mirrors.
layout(set = 3, binding = 6) uniform sampler2D mirror_pictures[MAX_MIRRORS];

layout(location = 4) flat in uint material_and_lenses;
#ifdef IMPOSTOR
#include "impostor.glsl"
#include "foliage.glsl"
layout(location = 0) in vec3 position_on_picture;
layout(location = 5) in vec4 tint_of_plant;
// The pictures say what the vertices do for other things.
vec3 position;
vec3 vertex_normal;
vec3 vertex_tangent;
vec4 tint;
const vec2 uv = vec2(0.0);
const uvec2 glow_and_flags = uvec2(0);
#else
layout(location = 0) in vec3 position;
layout(location = 1) in vec3 vertex_normal;
layout(location = 2) in vec2 uv;
// For leaves, a way out of the crown.
layout(location = 3) in vec3 vertex_tangent;
// A factor for the colour, and how much of the surroundings a plant leaves open.
layout(location = 5) in vec4 tint;
// See `Object`: its glow and its flags.
layout(location = 8) flat in uvec2 glow_and_flags;
#endif

// The exposure at noon, see `SkyLight::exposure`.
const float NOON_EXPOSURE = 1.666;

layout(location = 0) out vec4 result;

#ifdef WATER
// Of the film of water: the x and z of its normal, how much it mirrors apart from Fresnel's law, and its roughness.
// All but the third are multiplied with that. See `reflections.comp`.
layout(location = 1) out vec4 water;
#endif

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

// Points that cover a disc evenly, also the first ones of them: `on_disc` makes them fill it. The number `i` is at the
// angle 2.39996323 * i, and at the distance sqrt(i + 0.5) from the middle.
const vec2 SPIRAL[16] = vec2[](
    vec2(0.70711, 0.00000), vec2(-0.90309, 0.82730), vec2(0.13823, -1.57508), vec2(1.13828, 1.48469),
    vec2(-2.08889, -0.36950), vec2(1.97878, -1.25874), vec2(-0.66186, 2.46210), vec2(-1.26225, -2.43038),
    vec2(2.73857, 1.00012), vec2(-2.84902, 1.17604), vec2(1.37342, -2.93491), vec2(1.01492, 3.23573),
    vec2(-3.05898, -1.77274), vec2(3.58854, -0.78893), vec2(-2.19003, 3.11509), vec2(-0.50595, -3.90436));

// Turns the points of a spiral, and scales them so that the first `count` fill a disc with this radius.
mat2 on_disc(int count, float turn, float radius) {
    float angle = 6.2831853 * turn;
    vec2 along = vec2(cos(angle), sin(angle)) * radius * inversesqrt(float(count));
    return mat2(along, vec2(-along.y, along.x));
}

// Of one shadow map, for a place in its clip space. 1 in the sun, 0 in the shadow. The further away the edge of
// what throws the shadow, the more of the sun's disc shows beside it. After R. Fernando, "Percentage-Closer Soft
// Shadows" (2005).
float filtered_shadow(uint number, vec3 at, vec3 n, float turn) {
    // The sun's radius at a distance of 1.
    const float SUN = 0.00465;
    // Things further away than that have edges as if they were there.
    const float FARTHEST = 40.0;
    const int LOOKS = PLANT ? 6 : 12;
    View cascade = frame.views[1 + number];
    float texels = float(textureSize(shadow_map, 0).x);
    float in_metres = 1.0 / (cascade.texel * texels);
    vec2 uv = at.xy * 0.5 + 0.5;

    // How the depth of the surface itself changes over the map, for one metre.
    vec3 right = vec3(cascade.matrix[0].x, cascade.matrix[1].x, cascade.matrix[2].x);
    vec3 down = vec3(cascade.matrix[0].y, cascade.matrix[1].y, cascade.matrix[2].y);
    float facing = max(abs(dot(n, frame.sun_direction.xyz)), 0.2);
    vec2 slope = vec2(dot(n, normalize(right)), dot(n, normalize(down))) / (facing * cascade.reach);

    // What is between the point and the sun?
    float radius = min(SUN * min(at.z * cascade.reach, FARTHEST), 40.0 * cascade.texel);
    radius = max(radius, 1.5 * cascade.texel);
    float sum = 0.0;
    float count = 0.0;
    mat2 disc = on_disc(LOOKS, turn, radius);
    for (int i = 0; i < LOOKS; i++) {
        vec2 offset = disc * SPIRAL[i];
        ivec2 texel = clamp(ivec2((uv + offset * in_metres) * texels), ivec2(0), ivec2(texels) - 1);
        float depth = texelFetch(shadow_depth, ivec3(texel, number), 0).r;
        float expected = at.z + dot(offset, slope);
        if (depth < expected) {
            sum += expected - depth;
            count += 1.0;
        }
    }
    // Most points are fully in the sun or in the shadow.
    if (count == 0.0) {
        return 1.0;
    }
    radius = clamp(SUN * sum / count * cascade.reach, 1.25 * cascade.texel, radius);
    // Each one covers 2x2 texels, so a small disc needs fewer.
    int samples = PLANT ? 6 : radius < 2.5 * cascade.texel ? 8 : 16;
    disc = on_disc(samples, turn, radius);
    float lit = 0.0;
    for (int i = 0; i < samples; i++) {
        vec2 offset = disc * SPIRAL[i];
        vec4 place = vec4(uv + offset * in_metres, number, at.z + dot(offset, slope));
        lit += textureLod(shadow_map, place, 0.0);
        // Where all of the looks met something, there may still be a patch of sun that is smaller than they are apart,
        // as in a car. The first few, in the middle, tell.
        if (i == 3 && lit == 0.0 && count == float(LOOKS)) {
            return 0.0;
        }
    }
    return lit / float(samples);
}

#ifdef IMPOSTOR
// `Seen::sun`.
float sun_on_plant = 1.0;
#endif

// 1 in the sun, 0 in the shadow.
float sunlight(vec3 place, vec3 n, float facing) {
    // Where a map fades into the next one, or into no shadow, as a part of its half size.
    const float FADE = 0.1;
    // The largest place that the filter can handle.
    float limit = 1.0 - 4.0 / textureSize(shadow_map, 0).x;
    float turn = pixel_pattern(gl_FragCoord.xy);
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
        float share = min((limit - border) / FADE, 1.0);
        float in_sun = filtered_shadow(i, at, n, turn);
#ifdef IMPOSTOR
        in_sun *= shades_itself(cascade.texel, mixed.z) ? mix(1.0, sun_on_plant, 0.5) : sun_on_plant;
#endif
        lit += weight * share * in_sun;
        weight *= 1.0 - share;
        if (weight <= 0.0) {
            break;
        }
    }
    // What is in no map is in the sun.
#ifdef IMPOSTOR
    weight *= sun_on_plant;
#endif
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
    float coat_reflectance;
    // The normal without bumps, which the coat has.
    vec3 coat_normal;
    float translucency;
    bool leaves;
    // 1 for blades of grass, and less far away, where they turn into the ground.
    float grass;
    // The part of the mirrored light that nothing next to it is in the way of.
    float free;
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

// The part of the light from all around that a rectangle takes from a surface. After J. H. Lambert, "Photometria"
// (1760): each edge counts by itself.
float covered_part(vec3 n, vec3 a, vec3 b, vec3 c, vec3 d) {
    vec3 corners[5] = vec3[](normalize(a), normalize(b), normalize(c), normalize(d), normalize(a));
    float sum = 0.0;
    for (int i = 0; i < 4; i++) {
        vec3 across = cross(corners[i], corners[i + 1]);
        sum += acos(clamp(dot(corners[i], corners[i + 1]), -0.9999, 0.9999))
            * dot(n, across) * inversesqrt(max(dot(across, across), 1e-8));
    }
    return abs(sum) / (2.0 * PI);
}

// Whether a place is on a thing that moves, for a place in its box.
bool belongs_to(vec3 at, vec3 size) {
    // The ground may be a bit higher than the lowest point.
    vec3 outside = abs(at) - size;
    return max(outside.x, outside.z) < 0.02 && at.y < size.y + 0.02 && at.y > 0.05 - size.y;
}

// Whether the point is on the thing that has a cube of its own.
bool has_live_cube;

// What a mirror at the point shows. Things that move see what is around them now, all else what is around all day.
vec3 mirrored_light(vec3 direction, float roughness, Arriving light) {
    if (PLANT) {
        // They are so rough that this is about the same.
        return ambient_light(light, direction);
    }
    if (!has_live_cube) {
        return reflected_light(position, direction, roughness, light);
    }
    // The cube was captured in the middle of the thing. So follow the way from here to what is seen: the road below,
    // or something at about this distance.
    float far = 15.0;
    float below = position.y - (frame.live.y - frame.blockers[0].half_size.y);
    if (direction.y < 0.0) {
        far = min(far, max(below, 0.02) / max(-direction.y, 1e-4));
    }
    vec3 from_middle = position + direction * far - frame.live.xyz;
    return textureLod(live_surroundings, from_middle, roughness * LAST_LEVEL).rgb;
}

// How much of its surroundings a point sees past the things that move, of which it takes the boxes.
float past_blockers(vec3 place, vec3 n) {
    float open = 1.0;
    for (uint i = 0; i < MAX_BLOCKERS && frame.blockers[i].half_size.w != 0.0; i++) {
        Blocker blocker = frame.blockers[i];
        vec3 at = transform_point(blocker.to_box, place);
        vec3 size = blocker.half_size.xyz;
        // Its own surface knows better.
        vec3 outside = abs(at) - size;
        if (belongs_to(at, size) || dot(outside, outside) > 25.0 && max(outside.x, max(outside.y, outside.z)) > 4.0) {
            continue;
        }
        vec3 facing = transform_vector(blocker.to_box, n);
        // Things are not boxes: narrower at their ends, and they stand on something.
        float lift = 0.24 * size.y;
        size *= vec3(0.88, 0.8, 0.92);
        at.y -= lift * 0.5;
        // The middle of each side that the point is in front of.
        for (int axis = 0; axis < 3; axis++) {
            if (abs(at[axis]) <= size[axis]) {
                continue;
            }
            vec3 middle = vec3(0.0);
            middle[axis] = sign(at[axis]) * size[axis];
            vec3 u = vec3(0.0);
            vec3 v = vec3(0.0);
            u[(axis + 1) % 3] = size[(axis + 1) % 3];
            v[(axis + 2) % 3] = size[(axis + 2) % 3];
            middle -= at;
            // Only from the front of the surface.
            if (dot(middle, facing) + dot(abs(facing), u + v) > 0.0) {
                open -= covered_part(facing, middle - u - v, middle + u - v, middle + u + v, middle - u + v);
            }
        }
    }
    return max(open, 0.05);
}

// The part of the sunlight that a field of grass reflects towards the eye, for `facing` as in Lambert's law. Blades
// stand in all directions and shade each other, so that a low sun behind the eye lights them more than a high one
// in front of it. After J. Ross, "The Radiation Regime and Architecture of Plant Stands" (1981).
float light_on_grass(vec3 to_eye, vec3 to_sun, float translucency) {
    // Fits pictures from a path tracer, see scripts/reference.py. Stands for what is between the blades.
    const float SCALE = 0.33;
    float cosine = clamp(-dot(to_eye, to_sun), -1.0, 1.0);
    float angle = acos(cosine);
    // What leaves in all directions reflect, and what they let through.
    float reflected = sin(angle) - angle * cosine;
    float through = reflected + PI * cosine;
    float phase = 8.0 / (3.0 * PI) * mix(reflected, through, translucency);
    // Who looks along the light sees no shadows.
    float half_way = sqrt(max(1.0 + cosine, 0.0) / max(1.0 - cosine, 1e-4));
    phase *= 1.0 + 1.0 / (1.0 + half_way / 0.4);
    float sun = max(to_sun.y, 0.0);
    return SCALE * PI * phase / 4.0 * sun / max(sun + abs(to_eye.y), 0.05);
}

struct Shine {
    // Reflected by the matt part, and mirrored.
    vec3 matt;
    vec3 mirrored;
};

// Which part of a lamp's light reaches the point past other things.
float lamp_shadow(uint number, vec3 n, float turn) {
    View map = frame.views[1 + number];
    vec4 at = map.matrix * vec4(position, 1.0);
    if (at.w <= 0.0) {
        return 1.0;
    }
    // Off the surface, by some texels at that distance.
    float texel = map.texel * at.w;
    at = map.matrix * vec4(position + n * texel * 2.0, 1.0);
    vec3 place = at.xyz / at.w;
    if (any(greaterThan(abs(place.xy), vec2(0.99))) || place.z > 1.0) {
        return 1.0;
    }
    // Lamps use a part of each map only, see `LAMP_MAP` in lamps.rs.
    float size = float(textureSize(shadow_map, 0).x);
    float part = min(2048.0 / size, 1.0);
    // The lamp is no point, so edges get softer with the distance.
    float radius = 2.0 / size;
    mat2 disc = on_disc(10, turn, radius);
    float lit = 0.0;
    for (int i = 0; i < 10; i++) {
        vec2 uv = (place.xy * 0.5 + 0.5) * part + disc * SPIRAL[i];
        lit += textureLod(shadow_map, vec4(uv, number, place.z), 0.0);
    }
    return lit / 10.0;
}

// The light of a lamp on a surface at the point that faces it, if nothing is in the way.
vec3 lamp_light(Lamp lamp, vec3 to_lamp, float far) {
    float part = far / lamp.position.w;
    part *= part;
    float fade = clamp(1.0 - part * part, 0.0, 1.0);
    // Closer than that, a lamp is no point.
    float strength = fade * fade / max(far * far, 0.04);
    float cosine = dot(-to_lamp, lamp.direction.xyz);
    if (lamp.direction.w <= 1.0) {
        strength *= smoothstep(lamp.direction.w, lamp.color.w, cosine);
    } else {
        // A low beam: dark above its middle, brightest just below that, and wide.
        vec3 axis = lamp.direction.xyz;
        vec3 side = normalize(cross(axis, vec3(0.0, 1.0, 0.0)));
        vec3 above = cross(side, axis);
        vec2 angle = vec2(dot(-to_lamp, side), dot(-to_lamp, above)) / max(cosine, 1e-3);
        // Real ones send little of it steeply down, or the road before the bumper would outshine all else.
        float down = min(angle.y, 0.0);
        float beam = 0.7 * exp(-angle.x * angle.x * 12.0) / (1.0 + down * down * 1100.0)
            + 0.3 * exp(-angle.x * angle.x * 2.0) / (1.0 + down * down * 200.0);
        strength *= cosine > 0.0 ? beam * (0.015 + 0.985 * smoothstep(0.012, -0.012, angle.y)) : 0.0;
    }
    return lamp.color.rgb * strength;
}

// What a surface sends to the eye of the light of all lamps. `outdoors` is 0 below a roof, and `parts` are those of
// `even_parts` for the surface and its coat.
void add_lamps(inout Shine result, Surface s, float outdoors, float occlusion, vec3 rest, float coat_passes) {
    uvec2 tile = uvec2(gl_FragCoord.xy / vec2(frame.size) * vec2(LAMP_CELLS.xy));
    float depth = frame.near / gl_FragCoord.z;
    uint slice = depth < 1.0 ? 0 : min(1 + uint(log2(depth) * LAMP_SLICES), LAMP_CELLS.z - 1);
    uint first = ((slice * LAMP_CELLS.y + min(tile.y, LAMP_CELLS.y - 1)) * LAMP_CELLS.x
        + min(tile.x, LAMP_CELLS.x - 1)) * LAMP_WORDS;
    float turn = pixel_pattern(gl_FragCoord.xy);
    for (uint word = 0; word * 32 < frame.lamp_count; word++) {
        uint bits = frame.lamp_cells.at[first + word];
        while (bits != 0) {
            uint number = word * 32 + findLSB(bits);
            bits &= bits - 1;
            Lamp lamp = frame.lamps.at[number];
            vec3 way = lamp.position.xyz - position;
            float far = length(way);
            vec3 to_lamp = way / max(far, 1e-4);
            vec3 light = lamp_light(lamp, to_lamp, far);
            if (max(max(light.r, light.g), light.b) * frame.exposure < 1e-4) {
                continue;
            }
            light *= lamp.more.x != 0.0 ? 1.0 : outdoors;
            float facing = dot(s.n, to_lamp);
            float from_front = max(facing, 0.0) * (1.0 - s.translucency) + max(-facing, 0.0) * s.translucency;
            if (s.leaves) {
                from_front = 0.5;
            }
            from_front = mix(from_front, light_on_grass(s.to_eye, to_lamp, s.translucency), s.grass);
            float lit = 1.0;
            if (number < frame.shadowed_lamps && (from_front > 0.0 || s.coat > 0.0)) {
                lit = lamp_shadow(number, s.coat_normal, turn);
            }
            // The ground sends some of it back, so nothing is fully black.
            float around = 0.05 * occlusion;
            result.matt += s.color * rest * coat_passes / PI * light * (from_front * lit + around);
            vec3 mirrored = sun_highlight(s.n, s.to_eye, to_lamp, s.reflectance, s.roughness) * coat_passes;
            if (s.coat > 0.0) {
                mirrored += s.coat * sun_highlight(s.coat_normal, s.to_eye, to_lamp, vec3(s.coat_reflectance),
                    max(s.coat_roughness, 0.09));
            }
            // Leaves shade each other, which no shadow map of most lamps knows. Else trees would look frosted.
            float open = s.leaves || s.translucency > 0.0 ? 0.15 : s.free;
            result.mirrored += mirrored * light * lit * open;
        }
    }
}

Shine shine(Surface s, vec3 to_sun, vec3 sun, float occlusion, float outdoors, Arriving light) {
    float nv = clamp(dot(s.n, s.to_eye), 0.0, 1.0);
    vec3 once, often, rest;
    even_parts(s.reflectance, nv, s.roughness, once, often, rest);
    vec3 matt_part = rest;
    float coat_passes = 1.0;

    // Light that was reflected once by the surroundings brightens the dark parts, in their colour.
    vec3 open = max(vec3(occlusion), pow(vec3(occlusion), 1.0 / (1.0 + 0.8 * s.color)));
    open = max(open, vec3((glow_and_flags.y & INSIDE) != 0 ? 0.7 : 0.0));
    vec3 around = ambient_light(light, s.n);
    if (s.translucency > 0.0) {
        around = mix(around, ambient_light(light, -s.n), s.translucency);
    }
    float facing = dot(s.n, to_sun);
    float from_front = max(facing, 0.0) * (1.0 - s.translucency)
        + max(-facing, 0.0) * s.translucency;
    if (s.leaves) {
        // The averages over all directions, whichever way the picture itself is turned.
        around = mix(0.5 * (ambient_light(light, vec3(0.0, 1.0, 0.0)) + ambient_light(light, vec3(0.0, -1.0, 0.0))),
            ambient_light(light, vec3(0.0, 1.0, 0.0)), 0.5);
        from_front = 0.5;
    }
    from_front = mix(from_front, light_on_grass(s.to_eye, to_sun, s.translucency), s.grass);
    around *= open;
    vec3 mirror = reflect(-s.to_eye, s.n);
    vec3 seen = mirrored_light(mirror, s.roughness, light)
        * mirror_occlusion(nv, occlusion, s.roughness);

    Shine result;
    result.matt = s.color * rest * (around + from_front / PI * sun);
    result.mirrored = once * seen + often * around
        + sun_highlight(s.n, s.to_eye, to_sun, s.reflectance, s.roughness) * sun;
    result.mirrored *= s.free;

    if (s.coat > 0.0) {
        nv = clamp(dot(s.coat_normal, s.to_eye), 0.0, 1.0);
        even_parts(vec3(s.coat_reflectance), nv, s.coat_roughness, once, often, rest);
        float passes = 1.0 - s.coat * (once + often).x;
        mirror = reflect(-s.to_eye, s.coat_normal);
        seen = mirrored_light(mirror, s.coat_roughness, light)
            * mirror_occlusion(nv, occlusion, s.coat_roughness);
        vec3 coat = (once + often) * seen + sun_highlight(s.coat_normal, s.to_eye, to_sun,
            vec3(s.coat_reflectance), s.coat_roughness) * sun;
        result.matt *= passes;
        result.mirrored = result.mirrored * passes + s.coat * coat;
        coat_passes = passes;
    }
    if (frame.lamp_count > 0) {
        add_lamps(result, s, outdoors, occlusion, matt_part, coat_passes);
    }
    return result;
}

float random_at(vec2 cell) {
    vec3 p = fract(vec3(cell.xyx) * 0.1031);
    p += dot(p, p.yzx + 33.33);
    return fract((p.x + p.y) * p.z);
}

// From 0 to 1, smooth between points that are 1 apart.
float noise(vec2 at) {
    vec2 cell = floor(at);
    vec2 part = at - cell;
    part = part * part * (3.0 - 2.0 * part);
    return mix(mix(random_at(cell), random_at(cell + vec2(1.0, 0.0)), part.x),
        mix(random_at(cell + vec2(0.0, 1.0)), random_at(cell + vec2(1.0, 1.0)), part.x), part.y);
}

// Puts water on a surface that soaks it up, as far as rain gets there. First it gets darker, then a film covers it, and
// in the end water stands where the ground is low. After S. Lagarde, "Water drop 3a" (2013).
void make_wet(inout Surface s, float porosity, Arriving light) {
    const vec3 UP = vec3(0.0, 1.0, 0.0);
    // Below roofs it stays dry.
    float rain = smoothstep(0.25, 0.6, part_of_sky(light.open, UP));
    float level = max(s.coat_normal.y, 0.0);
    rain *= 0.3 + 0.7 * level;
    if (rain <= 0.0) {
        return;
    }
    vec2 at = position.xz;
    // Low places. The files say nothing about dents, so these are invented, but always the same.
    float low = 0.55 * noise(at * 0.15) + 0.3 * noise(at * 0.41 + 17.0) + 0.15 * noise(at * 1.3 + 5.0);
    float wet = frame.wetness;
    // Low places are the last to dry.
    float damp = smoothstep(0.0, 0.35, wet * 1.35 - 0.35 * (1.0 - low)) * rain;
    float puddle = smoothstep(0.0, 0.09, low + 0.36 * wet - 0.93) * step(0.5, wet)
        * smoothstep(0.985, 0.997, level) * smoothstep(0.3, 0.7, rain);
    float soaked = damp * porosity;
    // Light bounces below the water, and each time some of it is lost. That makes colours stronger too.
    s.color = pow(s.color, vec3(1.0 + 0.25 * soaked)) * (1.0 - 0.45 * soaked);
    s.reflectance *= 1.0 - damp;
    // Stones stand out of it.
    float grain = clamp(1.0 - dot(s.n, s.coat_normal), 0.0, 0.2);
    float film = damp * smoothstep(0.1, 0.9, wet) * smoothstep(0.3, 0.9, level) * (0.85 - 2.5 * grain);
    s.coat = mix(film, 1.0, puddle) * smoothstep(0.35, 0.7, porosity);
    s.coat_reflectance = 0.02;
    // The film follows the stones below it, and gets flatter the more water there is.
    s.coat_roughness = mix(mix(0.45, 0.27, wet) + grain, 0.02, puddle);
    s.coat_normal = normalize(mix(mix(s.n, s.coat_normal, 0.3 + 0.4 * wet), UP, puddle));
    s.n = normalize(mix(s.n, s.coat_normal, puddle));
}

// Small bumps that a pixel cannot show make a surface rougher. Else they would sparkle.
float widened(float roughness, vec3 n) {
    vec3 dx = dFdx(n);
    vec3 dy = dFdy(n);
    float spread = min(0.5 * (dot(dx, dx) + dot(dy, dy)), 0.18);
    float a = roughness * roughness;
    return sqrt(sqrt(min(a * a + spread, 1.0)));
}

// What the car's mirror at this place shows, if it has a picture.
bool mirror_light(out vec3 light) {
    vec3 at = transform_point(frame.to_car, position);
    for (uint i = 0; i < frame.mirror_count; i++) {
        Mirror mirror = frame.mirrors[i];
        vec3 from_middle = at - mirror.middle.xyz;
        if (dot(from_middle, from_middle) > mirror.middle.w * mirror.middle.w) {
            continue;
        }
        // The picture shows things at this distance in the right place. mirrors.rs has the same.
        const float FAR = 20.0;
        vec3 way = normalize(at - transform_point(frame.to_car, frame.eye.xyz));
        vec3 n = mirror.normal.xyz;
        n = normalize(n + (from_middle - n * dot(from_middle, n)) * mirror.normal.w);
        vec4 place = mirror.matrix * vec4(at + reflect(way, n) * FAR, 1.0);
        if (place.w <= 0.0) {
            return false;
        }
        vec2 uv = place.xy / place.w * 0.5 + 0.5;
        // The picture has more pixels than the mirror on the screen.
        vec2 dx = dFdx(uv) * 0.25;
        vec2 dy = dFdy(uv) * 0.25;
        // At the edge of the glass, neighbours may have no place in the picture. Also catches what is no number.
        if (!(dot(dx, dx) + dot(dy, dy) < 0.01)) {
            dx = vec2(0.0);
            dy = vec2(0.0);
        }
        // The filter must not touch what is not drawn, not even with a weight of 0.
        vec2 border = 1.0 / vec2(textureSize(mirror_pictures[nonuniformEXT(i)], 0));
        vec3 sum = vec3(0.0);
        for (int sample_number = 0; sample_number < 4; sample_number++) {
            vec2 to = vec2((sample_number & 1) * 2 - 1, (sample_number & 2) - 1);
            vec2 there = clamp((uv + dx * to.x + dy * to.y) * mirror.part.xy, border, mirror.part.xy - border);
            sum += textureLod(mirror_pictures[nonuniformEXT(i)], there, 0.0).rgb;
        }
        light = sum / 4.0;
        return true;
    }
    return false;
}

// How much brighter the inside of a car is drawn for somebody who sits in it. `light` is what the surface sends to the
// eye, and `open` the part of its surroundings that it sees past the rest of the car. A cabin is many times darker than
// a road in the sun, and a picture that is right for the road shows it black, as does a path tracer. But eyes adapt to
// each of the two while they look at it. What is bright in there, as in a patch of sun, stays as it is. At night, there
// is little to adapt to. They adapt to the colour too: what the blue sky lights in there does not look as blue as it is.
vec3 adapted_to_cabin(vec3 light, float open, Arriving arriving) {
    const float MOST = 5.0;
    // Half of that is left for a light like this, with 1 for white.
    const float HALF = 0.04;
    if (!has_live_cube) {
        return vec3(1.0);
    }
    vec3 eye = abs(transform_point(frame.blockers[0].to_box, frame.eye.xyz));
    vec3 room = frame.blockers[0].half_size.xyz - eye;
    // Slowly, as a camera may fly in and out.
    float inside = smoothstep(0.0, 0.2, min(room.x, min(room.y, room.z))) * (1.0 - smoothstep(0.6, 0.95, open));
    float level = dot(light, BRIGHTNESS) * frame.exposure;
    float part = frame.sun.w * inside * HALF / (HALF + level);
    vec3 usual = ambient_light(arriving, vec3(0.0, 1.0, 0.0)) + ambient_light(arriving, vec3(0.0, -1.0, 0.0));
    vec3 balance = dot(usual, BRIGHTNESS) / max(usual, vec3(1e-6));
    return (1.0 + (MOST - 1.0) * part) * mix(vec3(1.0), balance, 0.7 * part);
}


void main() {
    Material material = frame.materials.at[material_and_lenses & MATERIAL_MASK];
    if (PLANT) {
        // Lets the compiler drop what plants do not have.
        material.flags = FOLIAGE;
        material.coat = 0.0;
        material.metallic = 0.0;
    }
    if ((material.flags & MIRROR) != 0) {
        vec3 light;
        if (mirror_light(light)) {
            // What silver behind glass leaves of the light.
            result = vec4(light * 0.88, 1.0);
#ifdef WATER
            water = vec4(0.0);
#endif
            return;
        }
    }
#ifdef IMPOSTOR
    Seen seen = look_at_pictures(material, true);
    // Fits what the leaves themselves get.
    sun_on_plant = max(seen.sun - 0.1, 0.0);
    if (seen.alpha <= (MULTISAMPLED ? 0.0 : 0.4999)) {
        discard;
    }
    vec4 color = vec4(seen.color, 1.0);
    // Its maps are not what these usually are.
    material.flags &= ~(NORMAL_MAP | SHINE_MAP);
    position = position_on_picture + towards * seen.depth;
    vec3 out_of_crown = normalize(position - middle);
    vertex_normal = seen.normal + CROWN_SHAPE * out_of_crown;
    vertex_tangent = out_of_crown * 2.5;
    tint = vec4(tint_of_plant.rgb, 1.0 - seen.shade);
#else
    vec4 color = sample_map(material.maps[0], uv);
#endif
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
        vec2 dx = dFdx(at) * finer();
        vec2 dy = dFdy(at) * finer();
        vec4 sum = vec4(0.0);
        for (int i = 0; i < 4; i++) {
            // In most places, only one or two of them show.
            if (mask[i] > 0.002) {
                vec2 scale = material.layer_scales[i];
                sum += sample_with_gradients(material.maps[4 + i], at * scale, dx * scale, dy * scale) * mask[i];
            }
        }
        color *= sum;
    }

    bool glass = (material.flags & GLASS) != 0;
    // Most of the marks on the road is empty.
    if (!OPAQUE && !glass && color.a < 0.004) {
        discard;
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
    float gloss = GLOSS_IN_ALPHA && !detail ? min(color.a * material.gloss, 1.0) : 1.0;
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
#ifndef IMPOSTOR
    // In pictures of plants, each texel is another leaf, but none of them is bent.
    s.roughness = widened(s.roughness, s.n);
#endif
    s.coat = coat;
    s.coat_roughness = widened(material.coat_roughness, s.coat_normal);
    s.coat_reflectance = 0.04;
    s.translucency = material.translucency;
    s.leaves = material.leaves > 0.0;
    // Only leaves know a way out of a crown.
    bool blade = (material.flags & FOLIAGE) != 0 && dot(vertex_tangent, vertex_tangent) < 1e-6;
    s.grass = blade ? 1.0 - smoothstep(0.3, 1.0, distance(position, frame.eye.xyz) / frame.grass_reach) : 0.0;
    // Blades stand in the way of what others mirror. Fits pictures from a path tracer with a low sun behind the grass.
    s.free = blade ? 0.06 : 1.0;

    float highest = max(max(color.r, color.g), color.b);
    float lowest = min(min(color.r, color.g), color.b);
    float strong = (highest - lowest) / max(highest, 1e-3);
    float metallic = material.metallic * (1.0 - smoothstep(0.45, 0.75, strong));
    color.rgb = clamp(color.rgb * material.albedo * mix(1.0, material.metal_gain, metallic), 0.0, 1.0);
    color.rgb = clamp(color.rgb * tint.rgb, 0.0, 1.0);
    if ((material.flags & (FOLIAGE | LAYERS)) != 0) {
        color.rgb = natural(color.rgb);
    }
    s.color = color.rgb * (1.0 - metallic);
    s.reflectance = mix(vec3(material.reflectance * mix(0.4, 1.0, reflects)), color.rgb, metallic);

    has_live_cube = frame.live.w != 0.0
        && belongs_to(transform_point(frame.blockers[0].to_box, position), frame.blockers[0].half_size.xyz);
    vec3 to_sun = frame.sun_direction.xyz;
    // Off the surface, as the points below it know nothing. Leaves know themselves how deep in the crown they are,
    // so they take what arrives outside of it.
    vec3 surface_normal = s.coat_normal;
    vec3 outside = (material.flags & FOLIAGE) != 0 ? vertex_tangent : vec3(0.0);
    Arriving arriving = arriving_light(position + surface_normal * 0.5 + outside);
    if (frame.wetness > 0.0 && material.porosity > 0.0) {
        make_wet(s, material.porosity, arriving);
    }
    float facing = dot(s.n, to_sun);
    // Clear glass shows no shadow, apart from where it mirrors the sun.
    bool shows_shadow = !glass || color.a > 0.02 || dot(s.n, normalize(s.to_eye + to_sun)) > 0.98;
    float lit = !shows_shadow ? 1.0 : facing > 0.0 || s.translucency > 0.0 || s.leaves
        // A plant's crossed pictures would shade each other as whole planes.
        ? sunlight(position + to_sun * material.leaves, surface_normal, abs(facing)) : 0.0;
    float occlusion = 1.0;
    if (HAS_OCCLUSION && frame.has_occlusion != 0) {
        vec2 near = texelFetch(occlusion_map, ivec2(gl_FragCoord.xy), 0).rg;
        occlusion = near.r;
        // Leaves let some light through, and so many small things are wrong too often.
        lit *= mix(1.0, near.g, (material.flags & FOLIAGE) != 0 ? 0.3 : 1.0);
    }
    if ((material.flags & FOLIAGE) != 0) {
        // Leaves are not walls: light comes through between them.
        occlusion = mix(1.0, occlusion, 0.5);
    }
    // Both know the same corners of solid things.
    occlusion = (material.flags & FOLIAGE) != 0 ? occlusion * tint.a : min(occlusion, tint.a);
#ifdef IMPOSTOR
    // The dark gaps between leaves, which the pass for occlusion finds if they are there.
    occlusion *= mix(0.55, 1.05, seen.sky);
    // Far from the road, nothing was baked, but it is dark between the trees of a forest, the more so the lower.
    float low = clamp(0.5 - 0.6 * (position.y - middle.y) / mixed.z, 0.0, 1.0);
    occlusion *= 1.0 - 0.75 * mixed.w * low * smoothstep(0.3, 0.5, arriving.open.x);
#endif
    // Also for blended surfaces, as marks on the road are in the shade of a car like the road itself.
    occlusion = min(occlusion, past_blockers(position, surface_normal));
    // Few lamps throw shadows. What the others must not reach is inside of things, or below a roof.
    float outdoors = smoothstep(0.05, 0.4, part_of_sky(arriving.open, vec3(0.0, 1.0, 0.0)));
    outdoors *= (material.flags & FOLIAGE) != 0 ? 1.0 : clamp(tint.a * 1.6 - 0.1, 0.0, 1.0);
    Shine light = shine(s, to_sun, frame.sun.rgb * lit, occlusion, outdoors, arriving);
    vec3 shines = color.rgb * (material.emissive * frame.lenses[LENSES]
        + unpacked(glow_and_flags.x) * (NOON_EXPOSURE / frame.exposure));
    for (uint i = 0; i < LENSES; i++) {
        bool shining = (material.flags & (LENS << i)) != 0 && (material_and_lenses >> MATERIAL_BITS + i & 1) != 0;
        // The pictures of many cars show white bulbs or a clear glass here, and the red is in the game's lamp.
        vec3 lamp = (RED_LENSES >> i & 1) != 0 ? RED * max(max(color.r, color.g), color.b) : color.rgb;
        shines += shining ? lamp * frame.lenses[i] : vec3(0.0);
    }
    light.matt += shines;

    // Blended surfaces add their light to what is behind them. Glass always mirrors fully.
    float alpha = OPAQUE ? 1.0 : color.a;
    if (!OPAQUE && !glass && has_live_cube) {
        // In AC, banners on the windscreen let a sixth of what is behind them through, but nothing there is brighter than
        // white. Of our lamps and sky, that would outshine the banner. Real foil lets nothing through.
        alpha = 1.0 - (1.0 - alpha) * smoothstep(0.2, 0.5, 1.0 - alpha);
    }
    vec3 sum = light.matt * alpha + light.mirrored * (glass ? 1.0 : alpha);
    if (glass) {
        // What is mirrored does not come through.
        vec3 once, often, rest;
        even_parts(s.reflectance, clamp(dot(s.n, s.to_eye), 0.0, 1.0), s.roughness, once, often, rest);
        alpha = 1.0 - (1.0 - alpha) * rest.g;
    }
    if (!glass) {
        // Dust on a window is not part of the cabin.
        sum *= mix(vec3(1.0), adapted_to_cabin(sum, tint.a, arriving), alpha);
    }
    // Haze covers what is behind the surface too, but that has its own.
    vec3 added = through_haze(vec3(0.0), position);
    sum = through_haze(sum, position) - added * (1.0 - alpha);
    result = vec4(min(max(sum, vec3(0.0)), vec3(60000.0)), alpha);
#ifdef WATER
    water = vec4(0.0);
    if (frame.wetness > 0.0 && material.porosity > 0.0) {
        float nv = clamp(dot(s.coat_normal, s.to_eye), 0.0, 1.0);
        float strength = s.coat * mirror_occlusion(nv, occlusion, s.coat_roughness);
        water = vec4(s.coat_normal.xz * 0.5 + 0.5, 1.0, s.coat_roughness) * strength;
    }
#endif
}
