// The world's normal, and with MOTION also how things move in the picture.
#include "scene.glsl"
#include "sample.glsl"

layout(constant_id = 0) const bool ALPHA_TEST = false;
layout(constant_id = 1) const bool MULTISAMPLED = false;

#ifdef IMPOSTOR
#include "impostor.glsl"
#else
layout(location = 1) in vec3 normal;
layout(location = 2) in vec2 uv;
#endif
layout(location = 4) flat in uint material_and_lenses;

// The world's normal, moved to 0 to 1. Alpha is the coverage.
layout(location = 0) out vec4 result;

#ifdef MOTION
layout(location = 6) in vec3 now;
layout(location = 7) in vec3 before;

// Since the last frame, as a part of the picture's size, and the depth.
layout(location = 1) out vec4 motion;
#endif

void main() {
    float covered = 1.0;
    if (ALPHA_TEST) {
        Materials materials = frame.materials;
        uint material = material_and_lenses & MATERIAL_MASK;
#ifdef IMPOSTOR
        covered = look_at_pictures(materials.at[material], false).alpha;
        covered = MULTISAMPLED ? covered : step(0.5, covered);
#else
        float alpha = sample_map(materials.at[material].maps[0], uv).a;
        covered = coverage(alpha, materials.at[material].alpha_ref, MULTISAMPLED);
#endif
        if (covered <= 0.0) {
            discard;
        }
    }
#ifdef MOTION
    motion = vec4((now.xy / now.z - before.xy / before.z) * 0.5, gl_FragCoord.z, 1.0);
#endif
#ifdef IMPOSTOR
    vec3 normal = towards;
#endif
    result = vec4(normalize(normal) * 0.5 + 0.5, covered);
}
