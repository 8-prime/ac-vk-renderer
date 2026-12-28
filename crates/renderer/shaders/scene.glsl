// The scene's buffers. The layouts match storage.rs, frame.rs and culling.rs.

#extension GL_EXT_buffer_reference : require
#extension GL_EXT_nonuniform_qualifier : require

const uint MAX_LODS = 8;
const uint MAX_CASCADES = 4;
// Objects are culled in blocks of this size.
const uint BLOCK = 64;
// Opaque, alpha test, foliage, impostors, blend.
const uint BUCKETS = 5;
const uint NO_MESH = ~0u;
const uint MAX_PROBES = 63;
const uint PROBE_GRID = 32;
const uint MAX_BLOCKERS = 4;
const uint MAX_MIRRORS = 4;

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
    // What it consists of. The rest is for foliage only, see `Foliage` in scene.rs.
    uint kind;
    // The first of its leaves or seeds.
    uint first;
    // 1 if the leaves have no seeds.
    uint seeds;
    // Leaves or blades of each seed.
    uint items;
    vec3 tint;
    float size;
    vec2 pictures;
    float width;
    // Not 0 if impostors take over far away, see `Foliage` in scene.rs.
    float stand_in;
    Lod lods[MAX_LODS];
};

const uint TRIANGLES = 0;
const uint LEAVES = 1;
const uint TREES = 2;
const uint GRASS = 3;
const uint IMPOSTORS = 4;

struct Leaf {
    vec3 position;
    uint picture;
    vec3 along;
    uint sway;
    vec3 up;
    float fold;
};

struct Seed {
    vec3 position;
    float height;
    vec3 normal;
    float turned;
    vec2 uv;
    uint source;
    uint unused;
};

struct Material {
    // A factor for the colour.
    float albedo;
    // From 0 to 1. Strongly coloured parts of a metal are taken to be painted.
    float metallic;
    // Another factor for the colour where it is metal.
    float metal_gain;
    float roughness;
    // What a surface that is no metal reflects, seen from the front.
    float reflectance;
    // Clear lacquer over the surface: how much of it there is, and its roughness.
    float coat;
    float coat_roughness;
    // The part of the light that comes through a leaf.
    float translucency;
    // Not 0 for a picture of many small leaves that point in all directions: the plant's size.
    float leaves;
    float emissive;
    float alpha_ref;
    float detail_scale;
    uint flags;
    // How much water it soaks up, from 0 to 1. 0 for things that rain does not change.
    float porosity;
    // A factor for the gloss in the alpha channel.
    float gloss;
    uint unused;
    vec2 layer_scales[4];
    vec2 detail_normal_scale;
    // Diffuse, normal, detail, layer mask, the four layers, gloss and reflection, detail normal.
    uint maps[10];
};

const uint NORMAL_MAP = 1;
const uint DETAIL_MAP = 2;
const uint LAYERS = 4;
const uint LAYERS_FROM_TOP = 8;
const uint SHINE_MAP = 16;
const uint DETAIL_NORMAL_MAP = 32;
// Reflects as if it was solid, however clear it is.
const uint GLASS = 64;
// Leaves and grass, whose colour the vertex shader has changed.
const uint FOLIAGE = 128;
// May have a picture of its own, see `Mirror`.
const uint MIRROR = 256;
// The first of one flag for each kind of lamp's glass.
const uint LENS = 512;
const uint LENSES = 5;
// One bit for each kind of lens that is always red: `TailLight` and `BrakeLight`.
const uint RED_LENSES = 6;
// Almost pure, or else it turns pink where it is very bright.
const vec3 RED = vec3(1.0, 0.005, 0.002);

// A mesh of a model in the world.
struct Object {
    uint transform;
    uint mesh;
    // See the constants below.
    uint flags;
    // The light that it gives off, for `unpacked`.
    uint glow;
};

// Three numbers with 9 bits each and the exponent that they share.
vec3 unpacked(uint glow) {
    uvec3 parts = uvec3(glow, glow >> 9, glow >> 18) & 511;
    return vec3(parts) * exp2(float(glow >> 27) - 24.0);
}

// It is not seen, but throws shadows.
const uint HIDDEN = 1;
// The first of one flag for each kind of lamp's glass: whether it shines.
const uint LENS_ON = 2;
// It is in the shade of a car, but somebody has to read it.
const uint INSIDE = 64;

// The vertex shaders pass a material on together with the flags for the lamps' glass, above so many bits.
const uint MATERIAL_BITS = 27;
const uint MATERIAL_MASK = (1 << MATERIAL_BITS) - 1;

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

// A box around a thing that moves.
struct Blocker {
    // From the world to the box's middle.
    Transform to_box;
    // w is 0 if there is none.
    vec4 half_size;
};

// A mirror of a car, in the car's space.
struct Mirror {
    // To the clip space of its picture.
    mat4 matrix;
    // w is the radius around everything of it.
    vec4 middle;
    // Which way it faces, as the driver has adjusted it. w is 1 / the radius if it is a piece of a ball, or 0.
    vec4 normal;
    // How much of its picture is drawn, from the first pixel on.
    vec4 part;
};

struct View {
    mat4 matrix;
    // Pixels for one metre, at a distance of one metre if it is a perspective view.
    float scale;
    // 0, 1, or 2 for a shadow map that is not drawn in this frame.
    uint perspective;
    // World size of a pixel, and how many metres the depth goes from 0 to 1. For shadows only.
    float texel;
    float reach;
};

// See `Lamp` in scene.rs.
struct Lamp {
    // w is its reach.
    vec4 position;
    // w is the cosine of the angle from which on it is dark, or 2 for a car's low beam.
    vec4 direction;
    // w is the cosine of the angle up to which it is bright.
    vec4 color;
    // x is 1 if it shines below a roof.
    vec4 more;
};

// The view is divided into cells: tiles of the picture, and slices of growing depth.
const uvec3 LAMP_CELLS = uvec3(16, 9, 24);
// Each cell has a bit for each lamp.
const uint LAMP_WORDS = 8;
// Slices for each doubling of the depth. The first one reaches up to 1 m.
const float LAMP_SLICES = 2.5;

layout(buffer_reference, std430) readonly buffer Lamps { Lamp at[]; };
layout(buffer_reference, std430) buffer LampCells { uint at[]; };
layout(buffer_reference, std430) readonly buffer Meshes { Mesh at[]; };
layout(buffer_reference, std430) readonly buffer Materials { Material at[]; };
layout(buffer_reference, std430) readonly buffer Leaves { Leaf at[]; };
layout(buffer_reference, std430) readonly buffer Seeds { Seed at[]; };
layout(buffer_reference, std430) readonly buffer Objects { Object at[]; };
layout(buffer_reference, std430) readonly buffer Transforms { Transform at[]; };
// For each selection and object: 0, or the level of detail plus 1.
layout(buffer_reference, std430) buffer Selected { uint at[]; };
layout(buffer_reference, std430) buffer Blocks { Block at[]; };
layout(buffer_reference, std430) buffer Totals { Total at[]; };
layout(buffer_reference, std430) buffer Draws { Draw at[]; };
layout(buffer_reference, std430) readonly buffer Columns { uvec2 at[]; };

layout(buffer_reference, std430) readonly buffer Frame {
    // The camera, then the shadow cascades.
    View views[1 + MAX_CASCADES];
    // The camera's matrix when the depth pyramid was made.
    mat4 pyramid_matrix;
    // The camera's matrix, and that of the last frame, without the shift that each frame has.
    mat4 motion_matrices[2];
    vec4 eye;
    // From the eye to the middle of the picture, and from there to its right and upper edge.
    vec4 forward;
    vec4 right;
    vec4 up;
    // w is 0 if the sun's disc is not to be seen.
    vec4 sun_direction;
    // The light of the sun on a surface that faces it. Its strength outside of the atmosphere is 4. w is how much eyes
    // adapt to the inside of a car.
    vec4 sun;
    // The light of an open sky on white matt surfaces, as spherical harmonics.
    vec4 above[9];
    // That of the land, on an open field: a value, and what is added for a normal that points up.
    vec4 land[2];
    vec4 ground;
    // The loss of light in haze per metre, and 1 / the height over which haze thins out.
    vec4 haze;
    // The light of a cloud, and the part of the sky that they cover.
    vec4 clouds;
    // Its velocity, and the time in w.
    vec4 wind;
    vec4 wind_before;
    // x: how many transforms further on those of the last frame are.
    uvec4 transforms_before;
    // See volume.rs. The last number of `volume_cells` is 0 if there is none.
    vec4 volume_corner;
    uvec4 volume_cells;
    // Where the cube around the first of the blockers was captured. w is 0 if there is none.
    vec4 live;
    // From the world to the space of the car that has the mirrors.
    Transform to_car;
    Mirror mirrors[MAX_MIRRORS];
    Blocker blockers[MAX_BLOCKERS];
    Meshes meshes;
    Materials materials;
    Leaves leaves;
    Seeds seeds;
    Objects objects;
    Transforms transforms;
    Selected selected;
    Blocks blocks;
    Totals totals;
    Draws draws;
    Columns columns;
    Lamps lamps;
    LampCells lamp_cells;
    uvec2 unused;
    // The first block of each bucket, and the number of all blocks.
    uint first_block[BUCKETS + 1];
    // 0 if there is no pyramid of an earlier frame.
    uint has_pyramid;
    uint cascades;
    // Of the picture, in pixels.
    uvec2 size;
    uint has_occlusion;
    // In pixels, as the next one. No leaf is drawn smaller than that.
    float leaf_size;
    float lod_error;
    // In metres.
    float grass_reach;
    float exposure;
    float near;
    // 1 if pictures are blended over time, and if there is an earlier one.
    uint temporal;
    uint has_history;
    // Another number from 0 to 1 in each frame, or always 0.
    float turn;
    uint mirror_count;
    // From 0 to 1: dry, damp, puddles everywhere.
    float wetness;
    uint lamp_count;
    // How bright stars are.
    float stars;
    // The part of the light that spreads around bright things.
    float glow;
    // How many of the first lamps throw shadows, in the place of the sun's shadow maps.
    uint shadowed_lamps;
    // How much each kind of lamp's glass shines, and then the factor for things that always shine.
    float lenses[8];
    // So that the next ones start where they must.
    // Plants smaller than so many pixels are drawn as pictures of them.
    float plant_size;
    uint unused_too[2];
    // The places where reflections were captured. Without those that are not ready.
    vec4 probes[MAX_PROBES];
    // How much of the sky they see, and how bright the things around them are.
    vec4 probe_open[MAX_PROBES];
    vec4 probe_light[MAX_PROBES];
    // For each cell of a grid over the ground: the closest probes, a byte each, 255 for none.
    uint probe_cells[PROBE_GRID * PROBE_GRID];
    // The corner of the grid, 1 / the size of a cell, and whether there are any probes.
    vec4 probe_grid;
};

// The colour of the ground and of plants without what no real plant has. AC multiplies several green pictures, so that
// almost no blue is left, and in the light of lamps such grass glows like neon. Real leaves and grass reflect about a
// third as much blue as green. The brightness stays the same.
vec3 natural(vec3 color) {
    const float LEAST = 0.3;
    float high = max(max(color.r, color.g), color.b);
    float low = min(min(color.r, color.g), color.b);
    if (low >= LEAST * high) {
        return color;
    }
    float light = dot(color, vec3(0.2126, 0.7152, 0.0722));
    // Towards grey, just so far that the weakest part is no less than that.
    return mix(color, vec3(light), (LEAST * high - low) / max(light - low + LEAST * (high - light), 1e-6));
}

// Some shaders have their own.
#ifndef OWN_CONSTANTS
layout(push_constant) uniform Constants {
    Frame frame;
    // An index in `views` when drawing, or the first selection to work on when culling.
    uint view;
};
#endif

vec3 transform_point(Transform t, vec3 p) {
    vec4 at = vec4(p, 1.0);
    return vec3(dot(t.rows[0], at), dot(t.rows[1], at), dot(t.rows[2], at));
}

vec3 transform_vector(Transform t, vec3 v) {
    return vec3(dot(t.rows[0].xyz, v), dot(t.rows[1].xyz, v), dot(t.rows[2].xyz, v));
}

// A number from 0 to 1 that differs between neighbours, and from frame to frame if they are blended.
#ifndef OWN_CONSTANTS
float pixel_pattern(vec2 pixel) {
    float number = fract(52.9829189 * fract(dot(pixel, vec2(0.06711056, 0.00583715))));
    return frame.temporal != 0 ? fract(number + frame.turn) : number;
}
#endif
