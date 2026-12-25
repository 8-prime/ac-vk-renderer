// Turns linear light into the picture. output.frag and output_ms.frag
// say how to read the samples of a pixel.
#extension GL_EXT_samplerless_texture_functions : require
#include "scene.glsl"

layout(constant_id = 0) const bool SHOW_NORMALS = false;

layout(set = 1, binding = 3) uniform texture2D normals;

layout(location = 0) out vec4 result;

vec3 light_at(ivec2 at, int number);
int sample_count();

// The curve of H. Uchimura, "HDR Theory and Practice" (2017), made for Gran Turismo Sport: a soft
// start in the shadows, middle tones as they are, and highlights that come close to white slowly.
vec3 tone_map(vec3 x) {
    const float WHITE = 1.0;
    const float CONTRAST = 1.0;
    // Where the straight part starts, and how long it is.
    const float START = 0.22;
    const float LENGTH = 0.4;
    const float BLACK = 1.33;
    const float L = (WHITE - START) * LENGTH / CONTRAST;
    const float END = START + CONTRAST * L;
    const float SPEED = CONTRAST * WHITE / (WHITE - END);
    vec3 toe = START * pow(x / START, vec3(BLACK));
    vec3 line = START + CONTRAST * (x - START);
    vec3 shoulder = WHITE - (WHITE - END) * exp(-SPEED * (x - START - L) / WHITE);
    vec3 above_toe = smoothstep(0.0, START, x);
    vec3 in_shoulder = step(START + L, x);
    return mix(toe, mix(line, shoulder, in_shoulder), above_toe);
}

vec3 to_srgb(vec3 light) {
    return mix(1.055 * pow(light, vec3(1.0 / 2.4)) - 0.055, light * 12.92,
        lessThanEqual(light, vec3(0.0031308)));
}

void main() {
    ivec2 at = ivec2(gl_FragCoord.xy);
    if (SHOW_NORMALS) {
        result = texelFetch(normals, at, 0);
        return;
    }
    // Averaged after the curve. Else one bright sample would decide alone, and the edges of things
    // before the sky would not be smooth.
    vec3 sum = vec3(0.0);
    for (int i = 0; i < sample_count(); i++) {
        sum += tone_map(max(light_at(at, i) * frame.exposure, vec3(0.0)));
    }
    vec3 color = to_srgb(clamp(sum / float(sample_count()), 0.0, 1.0));
    // A pattern of less than one step hides the bands of slow gradients, as in the sky.
    float noise = fract(52.9829189 * fract(dot(vec2(at), vec2(0.06711056, 0.00583715))));
    result = vec4(color + (noise - 0.5) / 255.0, 1.0);
}
