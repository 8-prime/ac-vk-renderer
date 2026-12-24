// Shared by the scene shaders. The layouts match `FrameData` and `Constants` in renderer.rs.

layout(set = 0, binding = 0) uniform Frame {
    mat4 view_projection;
    // World to shadow map: xy in texture coordinates, z as depth.
    mat4 shadow;
    vec4 eye;
    vec4 sun_direction;
    vec4 sun;
    vec4 sky;
    vec4 ground;
    // World size of one shadow map texel.
    vec4 shadow_texel;
};

layout(push_constant) uniform Constants {
    mat4 model;
    float ambient;
    float diffuse;
    float specular;
    float shininess;
    float emissive;
    float alpha_ref;
    float detail_scale;
    uint flags;
    vec2 layer_scales[4];
};

const uint NORMAL_MAP = 1;
const uint DETAIL_MAP = 2;
const uint LAYERS = 4;
const uint LAYERS_FROM_TOP = 8;
