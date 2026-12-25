// The scene's buffers. The layouts match storage.rs, frame.rs and culling.rs.

#extension GL_EXT_buffer_reference : require
#extension GL_EXT_nonuniform_qualifier : require

const uint MAX_LODS = 8;
const uint MAX_CASCADES = 4;
// Objects are culled in blocks of this size.
const uint BLOCK = 64;
// Opaque, alpha test, blend.
const uint BUCKETS = 3;
const uint NO_MESH = ~0u;

struct Lod {
    uint first_index;
    uint index_count;
    // In the mesh's units.
    float error;
};

struct Mesh {
    vec3 center;
    int first_vertex;
    vec3 half_size;
    uint material;
    // The camera distances from which and up to which the mesh is drawn.
    vec2 distances;
    uint lod_count;
    uint casts_shadows;
    Lod lods[MAX_LODS];
};

struct Material {
    float ambient;
    float diffuse;
    float specular;
    float shininess;
    float emissive;
    float alpha_ref;
    float detail_scale;
    uint flags;
    vec2 layer_scales[4];
    // Diffuse, normal, detail, layer mask, and the four layers.
    uint maps[8];
};

const uint NORMAL_MAP = 1;
const uint DETAIL_MAP = 2;
const uint LAYERS = 4;
const uint LAYERS_FROM_TOP = 8;

// A mesh of a model in the world.
struct Object {
    uint transform;
    uint mesh;
};

// The rows of a matrix without the last one.
struct Transform {
    vec4 rows[3];
};

struct Block {
    uint draws;
    uint triangles;
    // Not drawn: outside of the view or of the mesh's distances, and hidden behind others.
    uint outside;
    uint hidden;
    // Where the block's draws start in the list of all draws.
    uint first;
};

// The number of draws is used as the count of an indirect draw.
struct Total {
    uint draws;
    uint triangles;
    uint outside;
    uint hidden;
};

struct Draw {
    uint index_count;
    uint instance_count;
    uint first_index;
    int first_vertex;
    uint object;
};

struct View {
    mat4 matrix;
    // Pixels for one metre, at a distance of one metre if it is a perspective view.
    float scale;
    uint perspective;
    // World size of a pixel. For shadows only.
    float texel;
    uint unused;
};

layout(buffer_reference, std430) readonly buffer Meshes { Mesh at[]; };
layout(buffer_reference, std430) readonly buffer Materials { Material at[]; };
layout(buffer_reference, std430) readonly buffer Objects { Object at[]; };
layout(buffer_reference, std430) readonly buffer Transforms { Transform at[]; };
// For each selection and object: 0, or the level of detail plus 1.
layout(buffer_reference, std430) buffer Selected { uint at[]; };
layout(buffer_reference, std430) buffer Blocks { Block at[]; };
layout(buffer_reference, std430) buffer Totals { Total at[]; };
layout(buffer_reference, std430) buffer Draws { Draw at[]; };

layout(buffer_reference, std430) readonly buffer Frame {
    // The camera, then the shadow cascades.
    View views[1 + MAX_CASCADES];
    // The camera's matrix when the depth pyramid was made.
    mat4 pyramid_matrix;
    vec4 eye;
    vec4 sun_direction;
    vec4 sun;
    vec4 sky;
    vec4 ground;
    Meshes meshes;
    Materials materials;
    Objects objects;
    Transforms transforms;
    Selected selected;
    Blocks blocks;
    Totals totals;
    Draws draws;
    // The first block of each bucket, and the number of all blocks.
    uint first_block[BUCKETS + 1];
    // Of the picture, in pixels.
    uvec2 size;
    // 0 if there is no pyramid of an earlier frame.
    uint has_pyramid;
    uint cascades;
    // In pixels.
    float lod_error;
    uint unused[3];
};

layout(push_constant) uniform Constants {
    Frame frame;
    // An index in `views` when drawing, or the first selection to work on when culling.
    uint view;
};

vec3 transform_point(Transform t, vec3 p) {
    vec4 at = vec4(p, 1.0);
    return vec3(dot(t.rows[0], at), dot(t.rows[1], at), dot(t.rows[2], at));
}

vec3 transform_vector(Transform t, vec3 v) {
    return vec3(dot(t.rows[0].xyz, v), dot(t.rows[1].xyz, v), dot(t.rows[2].xyz, v));
}
