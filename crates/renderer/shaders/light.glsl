// Light from the sky and the surroundings, and how surfaces reflect it. Needs scene.glsl.

const float PI = 3.14159265;

// See atmosphere.rs: directions from the sun to the opposite side, and upwards.
layout(set = 3, binding = 0) uniform sampler2D sky_table;
// For the cosine of the view's angle and the roughness: how much a surface with full and with no
// reflectance reflects of an even light. Adds up as `reflectance * x + y`.
layout(set = 3, binding = 1) uniform sampler2D reflected_part;
// What comes from all directions, less sharp in each level. First the sky, then the probes.
layout(set = 3, binding = 2) uniform samplerCube surroundings[];

// How open places are, and the light in three colours. See volume.rs.
layout(set = 3, binding = 4) uniform sampler3D light_volume[4];

// What the first of the blockers has around it, as it is now.
layout(set = 3, binding = 5) uniform samplerCube live_surroundings;

const float LAST_LEVEL = 5.0;

// Without the sun's disc.
vec3 sky_light(vec3 direction) {
    float up = sqrt(asin(clamp(direction.y, 0.0, 1.0)) / (PI / 2.0));
    vec2 flat_direction = direction.xz;
    float level = length(flat_direction) * length(frame.sun_direction.xz);
    float cosine = level > 1e-6 ? dot(flat_direction, frame.sun_direction.xz) / level : 1.0;
    vec2 size = textureSize(sky_table, 0);
    vec2 at = vec2(acos(clamp(cosine, -1.0, 1.0)) / PI, up) * (size - 1.0) / size + 0.5 / size;
    vec3 sky = textureLod(sky_table, at, 0.0).rgb;
    return mix(sky, frame.ground.rgb, smoothstep(0.0, 0.12, -direction.y));
}

// The light that arrives at a place, apart from that of the sun. Each part is `x + yzw * normal`: how much of the
// sky a surface sees, and the light of the things around it.
struct Arriving {
    vec4 open;
    vec4 red;
    vec4 green;
    vec4 blue;
};

const vec4 OPEN_FIELD = vec4(0.5, 0.0, 0.5, 0.0);

// Where a place in a brick, from 0 to 1, is in one of the light volume's textures. Matches `Atlas` in volume.rs.
vec3 in_atlas(uint brick, ivec3 size, uint edge, vec3 part) {
    uint row = uint(size.x) / edge;
    uvec3 at = uvec3(brick % row, brick / row % row, brick / (row * row));
    return (vec3(at * edge) + 0.5 + part * float(edge - 1u)) / vec3(size);
}

Arriving arriving_light(vec3 place) {
    vec3 at = (place - frame.volume_corner.xyz) / vec3(8.0, 4.0, 8.0);
    uvec3 cells = frame.volume_cells.xyz;
    if (frame.volume_cells.w != 0 && all(greaterThanEqual(at, vec3(0.0))) && all(lessThan(at, vec3(cells)))) {
        uvec3 cell = uvec3(at);
        // The lowest brick of the column, and which cells have one. See `Grid` in volume.rs.
        uvec2 column = frame.columns.at[cell.z * cells.x + cell.x];
        // Too large below the lowest one, as there are no negative numbers.
        uint up = cell.y - (column.y & 0xffffu);
        if (up < column.y >> 16) {
            uint brick = column.x + up;
            vec3 part = at - vec3(cell);
            vec3 texel = in_atlas(brick, textureSize(light_volume[0], 0), 5u, part);
            vec4 open = textureLod(light_volume[0], texel, 0.0);
            open.yzw = (open.yzw * 255.0 - 128.0) / 254.0;
            texel = in_atlas(brick, textureSize(light_volume[1], 0), 3u, part);
            return Arriving(open, textureLod(light_volume[1], texel, 0.0),
                textureLod(light_volume[2], texel, 0.0), textureLod(light_volume[3], texel, 0.0));
        }
    }
    vec3 value = frame.land[0].rgb;
    vec3 up = frame.land[1].rgb;
    return Arriving(OPEN_FIELD, vec4(value.r, 0.0, up.r, 0.0), vec4(value.g, 0.0, up.g, 0.0),
        vec4(value.b, 0.0, up.b, 0.0));
}

// The part of the open sky that a surface sees, compared with one on an open field.
float part_of_sky(vec4 open, vec3 n) {
    return clamp(dot(open, vec4(1.0, n)) / max(0.5 + 0.5 * n.y, 0.02), 0.0, 1.0);
}

// What a white matt surface reflects of the light of an open sky.
vec3 light_from_above(vec3 n) {
    vec3 sum = frame.above[0].rgb
        + frame.above[1].rgb * n.y
        + frame.above[2].rgb * n.z
        + frame.above[3].rgb * n.x
        + frame.above[4].rgb * (n.x * n.y)
        + frame.above[5].rgb * (n.y * n.z)
        + frame.above[6].rgb * (3.0 * n.z * n.z - 1.0)
        + frame.above[7].rgb * (n.x * n.z)
        + frame.above[8].rgb * (n.x * n.x - n.y * n.y);
    return max(sum, vec3(0.0));
}

// What a white matt surface reflects of the light from all sides, without the sun.
vec3 ambient_light(Arriving light, vec3 n) {
    vec4 way = vec4(1.0, n);
    vec3 around = vec3(dot(light.red, way), dot(light.green, way), dot(light.blue, way));
    return light_from_above(n) * part_of_sky(light.open, n) + max(around, vec3(0.0));
}

const vec3 BRIGHTNESS = vec3(0.2126, 0.7152, 0.0722);

// The light that a rough mirror at a place shows from a direction. `light` is what arrives there. Places
// where less light arrives than where the reflection was captured mirror less of it too.
vec3 reflected_light(vec3 place, vec3 direction, float roughness, Arriving light) {
    // From here on, probes are too far away to be of use.
    const float FAR = 120.0;
    float level = roughness * LAST_LEVEL;
    float above = dot(light_from_above(direction), BRIGHTNESS);
    vec4 way = vec4(1.0, direction);
    float here = dot(ambient_light(light, direction), BRIGHTNESS);
    float open_field = above * part_of_sky(OPEN_FIELD, direction)
        + max(dot(frame.land[0].rgb + frame.land[1].rgb * direction.y, BRIGHTNESS), 0.0);
    vec3 sky = textureLod(surroundings[0], direction, level).rgb * min(here / max(open_field, 1e-6), 1.0);
    if (frame.probe_grid.w == 0.0) {
        return sky;
    }
    vec2 at = (place.xz - frame.probe_grid.xy) * frame.probe_grid.z;
    uvec2 cell = uvec2(clamp(at, vec2(0.0), vec2(PROBE_GRID - 1)));
    uint closest = frame.probe_cells[cell.y * PROBE_GRID + cell.x];
    float far[4];
    // The last of the four only limits the reach of the others, so that none ends suddenly.
    float reach = 0.0;
    for (uint i = 0; i < 4; i++) {
        uint probe = (closest >> (8 * i)) & 255u;
        far[i] = probe == 255u ? FAR : min(distance(place, frame.probes[probe].xyz), FAR);
        reach = max(reach, far[i]);
    }
    vec4 sum = vec4(0.0);
    float nearest = FAR;
    for (uint i = 0; i < 4; i++) {
        float weight = 1.0 - far[i] * far[i] / (reach * reach);
        weight *= weight;
        nearest = min(nearest, far[i]);
        if (far[i] < FAR && weight > 0.0) {
            uint probe = (closest >> (8 * i)) & 255u;
            vec3 seen = textureLod(surroundings[nonuniformEXT(1 + probe)], direction, level).rgb;
            float there = above * part_of_sky(frame.probe_open[probe], direction)
                + max(dot(frame.probe_light[probe], way), 0.0);
            sum += vec4(seen * clamp(here / max(there, 1e-6), 0.0, 1.5), 1.0) * weight;
        }
    }
    if (sum.a < 1e-4) {
        return sky;
    }
    return mix(sum.rgb / sum.a, sky, smoothstep(0.5 * FAR, FAR, nearest));
}

// What haze and air leave of the light from a place, and what they add to it.
vec3 through_haze(vec3 light, vec3 place) {
    vec3 way = place - frame.eye.xyz;
    float far = length(way);
    vec3 direction = way / max(far, 1e-4);
    // Haze thins out with the height, which has an exact sum along the way.
    float climb = way.y * frame.haze.w;
    float part = abs(climb) < 1e-3 ? 1.0 - 0.5 * climb : (1.0 - exp(-climb)) / climb;
    vec3 left = exp(-frame.haze.rgb * far * part);
    // Far away, everything takes the colour of the horizon in that direction.
    direction.y = clamp(direction.y, 0.02, 1.0);
    return light * left + sky_light(normalize(direction)) * (1.0 - left);
}

// The highlight of the sun, for a surface whose `reflectance` is that from the front.
vec3 sun_highlight(vec3 n, vec3 to_eye, vec3 to_sun, vec3 reflectance, float roughness) {
    vec3 halfway = normalize(to_eye + to_sun);
    float nl = max(dot(n, to_sun), 0.0);
    float nv = max(dot(n, to_eye), 1e-3);
    float nh = max(dot(n, halfway), 0.0);
    // The sun is not a point, so even a mirror shows a disc.
    float a = max(roughness * roughness, 0.004);
    float a2 = a * a;
    float d = nh * nh * (a2 - 1.0) + 1.0;
    float spread = a2 / (PI * d * d);
    float seen = 0.5 / max(nl * sqrt(nv * nv * (1.0 - a2) + a2)
        + nv * sqrt(nl * nl * (1.0 - a2) + a2), 1e-5);
    vec3 fresnel = reflectance
        + (clamp(reflectance * 50.0, 0.0, 1.0) - reflectance) * pow(1.0 - max(dot(to_eye, halfway), 0.0), 5.0);
    return fresnel * min(spread * seen, 1e4) * nl;
}
