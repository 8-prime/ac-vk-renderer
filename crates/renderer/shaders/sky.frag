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

void main() {
    vec2 at = gl_FragCoord.xy / vec2(frame.size) * 2.0 - 1.0;
    vec3 direction = normalize(frame.forward.xyz + frame.right.xyz * at.x - frame.up.xyz * at.y);
    vec3 light = sky_light(direction);
    // The sun's disc has a radius of 0.267 degrees.
    const float EDGE = 0.99998914;
    const float SOLID_ANGLE = 6.82e-5;
    float cosine = dot(direction, frame.sun_direction.xyz);
    float soft = max(fwidth(cosine), 1e-7);
    light += frame.sun_direction.w * frame.sun.rgb / SOLID_ANGLE
        * smoothstep(EDGE - soft, EDGE + soft, cosine);
    if (frame.stars > 0.0) {
        light += stars(direction);
    }
    result = vec4(min(light, vec3(60000.0)), 1.0);
}
