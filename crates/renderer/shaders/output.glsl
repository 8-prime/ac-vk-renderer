// Turns linear light into the picture. output.frag and output_ms.frag
// say how to read the samples of a pixel.
#extension GL_EXT_samplerless_texture_functions : require
#include "scene.glsl"
#include "tone.glsl"

layout(constant_id = 0) const bool SHOW_NORMALS = false;

layout(set = 1, binding = 3) uniform texture2D normals;

#include "glow.glsl"

layout(location = 0) out vec4 result;

vec3 light_at(ivec2 at, int number);
int sample_count();

void main() {
    ivec2 at = ivec2(gl_FragCoord.xy);
    if (SHOW_NORMALS) {
        result = texelFetch(normals, at, 0);
        return;
    }
    // Averaged after the curve. Else one bright sample would decide alone, and the edges of things
    // before the sky would not be smooth.
    vec3 glow = glow_at(vec2(at));
    vec3 sum = vec3(0.0);
    for (int i = 0; i < sample_count(); i++) {
        sum += tone_map(max(mix(light_at(at, i), glow, frame.glow) * frame.exposure, vec3(0.0)));
    }
    result = for_screen(sum / float(sample_count()), vec2(at));
}
