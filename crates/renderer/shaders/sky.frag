#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "light.glsl"

layout(location = 0) out vec4 result;

float random_at(vec3 cell) {
    cell = fract(cell * 0.1031);
    cell += dot(cell, cell.zyx + 31.32);
    return fract((cell.x + cell.y) * cell.z);
}

// Some points on the inside of a cube, at the same places in each frame.
vec3 stars(vec3 direction) {
    const float CELLS = 90.0;
    vec3 size = abs(direction);
    float side = size.x > size.y && size.x > size.z ? 0.0 : size.y > size.z ? 1.0 : 2.0;
    vec3 face = side == 0.0 ? direction.yzx : side == 1.0 ? direction.zxy : direction;
    vec2 at = face.xy / abs(face.z) * CELLS;
    vec3 cell = vec3(floor(at), side * 2.0 + step(0.0, face.z));
    if (random_at(cell) > 0.12) {
        return vec3(0.0);
    }
    vec2 place = 0.2 + 0.6 * vec2(random_at(cell + 7.7), random_at(cell + 13.3));
    // Most stars are faint. The magnitudes that people see are about 6.
    float strength = pow(random_at(cell + 21.1), 6.0) + 0.02;
    float warm = random_at(cell + 31.7);
    // About a pixel wide, whatever the size of the picture.
    float pixel = 2.0 * length(frame.up.xyz) / float(frame.size.y) * CELLS;
    vec2 off = (at - floor(at) - place) / max(pixel, 0.02);
    // Haze hides those that are low.
    float clear = smoothstep(0.02, 0.4, direction.y);
    return mix(vec3(0.7, 0.85, 1.2), vec3(1.2, 1.0, 0.8), warm) * strength * clear * frame.stars * exp(-1.5 * dot(off, off));
}

float noise(vec2 at) {
    vec2 cell = floor(at);
    vec2 part = at - cell;
    part = part * part * (3.0 - 2.0 * part);
    float low = mix(random_at(vec3(cell, 3.0)), random_at(vec3(cell + vec2(1.0, 0.0), 3.0)), part.x);
    float high = mix(random_at(vec3(cell + vec2(0.0, 1.0), 3.0)), random_at(vec3(cell + vec2(1.0), 3.0)), part.x);
    return mix(low, high, part.y);
}

// Large bumps with smaller ones on them, from 0 to 1.
float bumps(vec2 at, int count) {
    const mat2 TURN = mat2(0.8, 0.6, -0.6, 0.8);
    float sum = 0.0;
    float all = 0.0;
    float strength = 1.0;
    for (int i = 0; i < count; i++) {
        sum += noise(at) * strength;
        all += strength;
        strength *= 0.55;
        at = TURN * at * 2.07 + 17.3;
    }
    return sum / all;
}

// Single clouds in place of the thin layer that the table of the sky has. w is what they leave of what is behind them.
vec4 clouds(vec3 direction, vec3 even) {
    float cover = frame.clouds.w;
    // They are on a layer that bends down to the horizon, and move with the wind there.
    vec2 at = direction.xz / (direction.y + 0.12) * 1.6 + frame.wind.xz * frame.wind.w * 1.5e-3;
    float height = bumps(at, 6);
    float edge = mix(0.68, 0.24, cover);
    float dense = smoothstep(edge, edge + 0.16, height);
    // Less light gets through where there is more cloud on the way to the sun.
    float above = bumps(at + frame.sun_direction.xz * 0.12, 4) - edge;
    float shade = mix(1.25, 0.6, smoothstep(-0.05, 0.3, above));
    // A thin edge in front of the sun is bright.
    float towards = max(dot(direction, frame.sun_direction.xyz), 0.0);
    shade += 1.5 * (1.0 - cover) * pow(towards, 24.0) * (1.0 - dense);
    vec3 cloud = frame.clouds.rgb * mix(shade, 1.0, 0.3 * cover);
    // What the sky would be without them.
    float share = min(cover, 0.9);
    vec3 behind = max(even - frame.clouds.rgb * share, vec3(0.0)) / (1.0 - share);
    // Through the gaps of an overcast sky, more clouds are seen.
    float full = smoothstep(0.6, 0.9, cover);
    behind = mix(behind, even, full);
    cloud *= mix(1.0, 0.72 + 0.5 * bumps(at * 0.7 + 5.0, 3), full);
    // In the haze at the horizon, they cannot be told apart.
    float clear = smoothstep(0.0, 0.16, direction.y);
    return vec4(mix(even, mix(behind, cloud, dense), clear), 1.0 - dense * clear);
}

void main() {
    vec2 at = gl_FragCoord.xy / vec2(frame.size) * 2.0 - 1.0;
    vec3 direction = normalize(frame.forward.xyz + frame.right.xyz * at.x - frame.up.xyz * at.y);
    vec3 light = sky_light(direction);
    float open = 1.0;
    if (frame.clouds.w > 0.0 && direction.y > 0.0) {
        vec4 seen = clouds(direction, light);
        light = seen.rgb;
        open = seen.w * seen.w;
    }
    // The sun's disc has a radius of 0.267 degrees.
    const float EDGE = 0.99998914;
    const float SOLID_ANGLE = 6.82e-5;
    float cosine = dot(direction, frame.sun_direction.xyz);
    float soft = max(fwidth(cosine), 1e-7);
    light += open * frame.sun_direction.w * frame.sun.rgb / SOLID_ANGLE
        * smoothstep(EDGE - soft, EDGE + soft, cosine);
    if (frame.stars > 0.0) {
        light += open * stars(direction);
    }
    result = vec4(min(light, vec3(60000.0)), 1.0);
}
