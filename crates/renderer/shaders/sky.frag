#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "light.glsl"

layout(location = 0) out vec4 result;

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
    result = vec4(min(light, vec3(60000.0)), 1.0);
}
