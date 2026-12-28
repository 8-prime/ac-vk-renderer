// Pictures of whole plants. See `Impostor` in scene.rs for how they are arranged.

const uint GRID = 6;
const uint AROUND = 12;
const float RISES[3] = float[](0.0698132, 0.5585054, 1.0821041);
const float MARGIN = 1.0 / 32.0;

// From the vertex to the fragment shader.
#ifdef VERTEX
#define PASSED out
#else
#define PASSED in
#endif
// The point's place in each of the two pictures that are the closest to how the plant is seen, from 0 to 1.
layout(location = 9) PASSED vec4 places;
// How these move for each step towards the eye, as long as the radius below.
layout(location = 10) flat PASSED vec4 slopes;
// Which pictures.
layout(location = 11) flat PASSED uvec2 pictures;
// How much the second picture counts, how much there is to be seen of them at all, the radius of the plant in metres and how
// much others around it take of the light from the sides.
layout(location = 12) flat PASSED vec4 mixed;
// The middle of the plant, and towards the eye, or the light in a shadow map.
layout(location = 13) flat PASSED vec3 middle;
layout(location = 14) flat PASSED vec3 towards;
// How much each of the directions in the third texture says about the sun's.
layout(location = 15) flat PASSED vec4 sun_from;

#ifndef VERTEX
struct Seen {
    // How much of the pixel is covered.
    float alpha;
    vec3 color;
    // Unlike the other normals, not yet with the shape of the crown.
    vec3 normal;
    float shade;
    // How far in front of the picture's plane the point is, in metres.
    float depth;
    // The part of the sunlight that the rest of the plant lets through.
    float sun;
    // The same for the light of the sky.
    float sky;
};

vec2 in_picture(uint number, vec2 place) {
    vec2 at = clamp(place * (1.0 - 2.0 * MARGIN) + MARGIN, vec2(0.002), vec2(0.998));
    return (vec2(number % GRID, number / GRID) + at) / float(GRID);
}

// What the pictures show at the point. With `whole`, all of it, or else the alpha alone.
Seen look_at_pictures(Material material, bool whole) {
    Seen seen = Seen(0.0, vec3(0.0), vec3(0.0), 0.0, 0.0, 0.0, 0.0);
    float weights[2] = float[](1.0 - mixed.x, mixed.x);
    for (int i = 0; i < 2; i++) {
        vec2 place = i == 0 ? places.xy : places.zw;
        vec2 slope = i == 0 ? slopes.xy : slopes.zw;
        vec2 dx = dFdx(place) * (1.0 - 2.0 * MARGIN) / float(GRID);
        vec2 dy = dFdy(place) * (1.0 - 2.0 * MARGIN) / float(GRID);
        if (weights[i] <= 0.0) {
            continue;
        }
        // Where the ray from the eye meets the plant, whose surface is not in the plane of the picture. One step is enough, as
        // the picture was taken from almost the same side.
        float depth = textureGrad(textures[nonuniformEXT(material.maps[1])], in_picture(pictures[i], place), dx, dy).a;
        vec2 at = in_picture(pictures[i], place + slope * (depth * 2.0 - 1.0));
        vec4 color = textureGrad(textures[nonuniformEXT(material.maps[0])], at, dx, dy);
        float weight = weights[i] * color.a;
        seen.alpha += weight;
        if (whole) {
            vec4 shape = textureGrad(textures[nonuniformEXT(material.maps[1])], at, dx, dy);
            seen.color += color.rgb * weight;
            seen.normal.xy += (shape.xy * 2.0 - 1.0) * weight;
            seen.shade += shape.z * weight;
            seen.depth += (shape.w * 2.0 - 1.0) * weight;
            vec4 open = textureGrad(textures[nonuniformEXT(material.maps[8])], at, dx, dy);
            seen.sun += clamp(dot(open, sun_from), 0.0, 1.0) * weight;
            seen.sky += dot(open, vec4(0.25)) * weight;
        }
    }
    if (whole && seen.alpha > 0.0) {
        float all = 1.0 / seen.alpha;
        seen.color *= all;
        seen.shade *= all;
        seen.sun *= all;
        seen.sky *= all;
        seen.depth *= all * mixed.z;
        vec2 flat_normal = seen.normal.xy * all;
        vec3 right = normalize(cross(vec3(0.0, 1.0, 0.0), towards));
        seen.normal = right * flat_normal.x + cross(towards, right) * flat_normal.y
            + towards * sqrt(max(1.0 - dot(flat_normal, flat_normal), 0.05));
    }
    // Leaves have sharp edges as long as the picture is large enough to show them. Small ones only cover a part of a pixel.
    // While the picture appears, its dense parts do so first, which are behind the leaves that are still there. If all of it did
    // so evenly, one would see a pattern of dots around the crown.
    float least = mix(1.32, 0.5, mixed.y);
    seen.alpha = clamp((seen.alpha - least) * 1.6 + 0.5, 0.0, 1.0);
    return seen;
}

#endif
