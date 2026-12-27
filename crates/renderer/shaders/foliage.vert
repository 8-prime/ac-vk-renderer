#version 460
#extension GL_GOOGLE_include_directive : require
#include "scene.glsl"
#include "foliage.glsl"

// Makes leaves and blades of grass out of nothing but their number. See `Foliage` in scene.rs, and
// `Pattern` in storage.rs for the order of the corners.

layout(set = 0, binding = 0) uniform sampler2D textures[];

// Whether the pass draws colours, and not depth alone.
layout(constant_id = 3) const bool COLORED = false;

layout(location = 0) out vec3 out_position;
layout(location = 1) out vec3 out_normal;
layout(location = 2) out vec2 out_uv;
// For leaves, a way out of the crown.
layout(location = 3) out vec3 out_tangent;
layout(location = 4) flat out uint out_material;
// A factor for the colour, and how much of the surroundings the plant itself leaves open.
layout(location = 5) out vec4 out_tint;

// Where the point is in the picture, and where it was in the last frame. x, y and w of the clip space.
layout(location = 6) out vec3 out_now;
layout(location = 7) out vec3 out_before;
layout(location = 8) flat out uvec2 out_glow;

invariant gl_Position;

const uint LEAF_CORNERS = 6;
const uint BLADE_CORNERS = 7;

// Sidewards, and from the stem to the tip.
const vec2 LEAF[LEAF_CORNERS] = vec2[](
    vec2(0.0, 0.0), vec2(-1.0, 0.36), vec2(1.0, 0.36), vec2(-0.72, 0.72), vec2(0.72, 0.72), vec2(0.0, 1.0));

struct Point {
    vec3 position;
    vec3 normal;
    vec2 uv;
    float shade;
};

// A corner of a leaf in the plant's own space.
Point leaf_corner(Mesh mesh, Leaf leaf, uint corner, float growth, uint number, vec2 root) {
    vec4 sway = unpackUnorm4x8(leaf.sway);
    vec2 shape = LEAF[corner];
    float reach = length(leaf.along);
    vec3 along = leaf.along / max(reach, 1e-6);
    vec3 up = leaf.up;
    float speed = length(wind.xz);
    if (speed > 1e-3) {
        // Leaves turn around their stems.
        float turn = min(0.05 * speed, 0.4)
            * sin((5.0 + 4.0 * random(number)) * wind.w + 6.28 * random(number + 7u) + root.x);
        vec3 side = cross(along, up);
        up = normalize(up + side * turn);
        along = normalize(along - up * dot(along, up) + up * turn * 0.4);
    }
    vec3 side = cross(along, up);
    reach *= growth;
    float half_width = 0.5 * mesh.width * reach;
    Point point;
    point.position = leaf.position + along * (shape.y * reach)
        + side * (shape.x * half_width) + up * (abs(shape.x) * leaf.fold * half_width);
    point.normal = up;
    // The picture's tip is at its upper side. Its leaf does not fill it.
    vec2 cell = vec2(leaf.picture % uint(mesh.pictures.x), leaf.picture / uint(mesh.pictures.x));
    point.uv = (cell + vec2(0.5 + 0.36 * shape.x, 0.92 - 0.84 * shape.y)) / mesh.pictures;
    point.shade = sway.z;
    return point;
}

// The colour of the ground as in scene.frag, without its fine structure.
vec3 ground_color(Material material, vec2 uv, vec3 place) {
    const float LEVEL = 5.0;
    vec4 color = textureLod(textures[nonuniformEXT(material.maps[0])], uv, 1.0);
    if ((material.flags & DETAIL_MAP) != 0) {
        vec2 at = uv * material.detail_scale;
        vec3 paint = textureLod(textures[nonuniformEXT(material.maps[2])], at, LEVEL).rgb;
        color.rgb *= mix(paint, vec3(1.0), color.a);
    }
    if ((material.flags & LAYERS) != 0) {
        vec2 at = (material.flags & LAYERS_FROM_TOP) != 0 ? place.xz : uv;
        vec4 mask = textureLod(textures[nonuniformEXT(material.maps[3])], uv, 1.0);
        vec3 sum = vec3(0.0);
        for (int i = 0; i < 4; i++) {
            vec2 tile = at * material.layer_scales[i];
            sum += textureLod(textures[nonuniformEXT(material.maps[4 + i])], tile, LEVEL).rgb * mask[i];
        }
        color.rgb *= sum;
    }
    return color.rgb * material.albedo;
}

// Sets all outputs that do not depend on the last frame. Returns false if nothing is to be drawn.
bool make(out vec3 world) {
    Object object = frame.objects.at[gl_InstanceIndex];
    Transform to_world = frame.transforms.at[object.transform];
    Mesh mesh = frame.meshes.at[object.mesh];
    vec3 eye = frame.eye.xyz;
    out_material = mesh.material | object.flags / LENS_ON << MATERIAL_BITS;
    out_tangent = vec3(0.0);
    out_glow = uvec2(0);
    world = vec3(0.0);

    if (mesh.kind == GRASS) {
        uint item = gl_VertexIndex / BLADE_CORNERS;
        uint corner = gl_VertexIndex % BLADE_CORNERS;
        Seed seed = frame.seeds.at[mesh.first + item % mesh.seeds];
        uint blade = item / mesh.seeds;
        uint number = (mesh.first + item % mesh.seeds) * 256u + blade;
        vec3 place = transform_point(to_world, seed.position);

        // Around the seed, on the slope of the ground.
        float angle = 6.2831853 * random(number);
        float far = seed.turned * sqrt(random(number + 0x10000000u));
        vec3 root = place + vec3(cos(angle) * far, 0.0, sin(angle) * far);
        root.y -= dot((root - place).xz, seed.normal.xz) / max(seed.normal.y, 0.5);

        far = distance(place, eye);
        float pixels = mesh.size * pixels_per_metre(far, view);
        float share = share_of_blades(pixels, far);
        float rank = (float(blade) + 0.5) / float(mesh.items);
        float grown = growth(rank, share) * max(0.3 * frame.leaf_size / pixels, 1.0);
        float fade = 1.0 - smoothstep(0.55, 1.0, far / frame.grass_reach);
        float height = seed.height * mix(0.45, 1.0, random(number + 0x20000000u)) * fade;
        if (grown <= 0.0 || height <= 0.0) {
            gl_Position = vec4(0.0);
            out_position = place;
            out_normal = vec3(0.0, 1.0, 0.0);
            out_uv = vec2(0.0);
            out_tint = vec4(1.0);
            return false;
        }

        // Up the blade: 0, 0.4, 0.75 and 1.
        float up = corner < 2 ? 0.0 : corner < 4 ? 0.4 : corner < 6 ? 0.75 : 1.0;
        float side = corner == 6 ? 0.0 : (corner & 1u) == 0 ? -1.0 : 1.0;
        float turned = 6.2831853 * random(number + 0x30000000u);
        vec3 across = vec3(cos(turned), 0.0, sin(turned));
        // Seen from the side, a blade would be too thin for a pixel.
        vec3 to_eye = eye - root;
        vec3 facing = normalize(vec3(to_eye.z, 0.0, -to_eye.x) + vec3(1e-4, 0.0, 0.0));
        across = normalize(mix(across, dot(across, facing) < 0.0 ? -facing : facing,
            smoothstep(4.0, 25.0, far) * 0.8));
        float leaning = 6.2831853 * random(number + 0x40000000u);
        vec2 lean = vec2(cos(leaning), sin(leaning)) * mix(0.15, 0.9, random(number + 0x50000000u));
        float speed = length(wind.xz);
        if (speed > 1e-3) {
            vec2 way = wind.xz / speed;
            float wave = sin(2.2 * wind.w - 0.9 * dot(root.xz, way) + 1.5 * random(number + 3u));
            lean += way * min(speed * 0.05, 0.6) * (0.6 + 0.6 * wave);
        }
        vec3 tip = vec3(lean.x, 0.0, lean.y) * height;
        world = root + vec3(0.0, height * up * (1.0 - 0.25 * up * dot(lean, lean)), 0.0) + tip * up * up
            + across * (side * 0.5 * mesh.size * grown * (1.0 - 0.45 * up));
        out_normal = normalize(seed.normal * 1.2 + across.zyx * vec3(0.35, 0.0, -0.35) * side
            + vec3(lean.x, 0.0, lean.y) * 0.35);
        out_uv = vec2(0.0);
        if (!COLORED) {
            out_tint = vec4(1.0);
            out_position = world;
            return true;
        }
        // Dark between the blades, so that the mean stays the ground's own colour.
        float bright = mix(mix(0.55, 1.6, up), 1.0, smoothstep(0.3, 1.0, far / frame.grass_reach));
        bright *= mix(0.75, 1.25, random(number + 0x60000000u));
        vec3 hue = mix(vec3(0.9, 1.05, 0.8), vec3(1.2, 1.05, 0.85), pow(random(number + 0x70000000u), 3.0));
        Material ground = frame.materials.at[seed.source];
        out_tint = vec4(ground_color(ground, seed.uv, place) * bright * mesh.tint
            * mix(hue, vec3(1.0), 1.0 - fade), mix(0.55, 1.0, up));
    } else {
        uint item = gl_VertexIndex / LEAF_CORNERS;
        uint corner = gl_VertexIndex % LEAF_CORNERS;
        vec3 root;
        vec3 center;
        Point point;
        Leaf leaf;
        if (mesh.kind == TREES) {
            Seed seed = frame.seeds.at[mesh.first + item % mesh.seeds];
            uint number = item / mesh.seeds;
            leaf = frame.leaves.at[seed.source + number];
            root = transform_point(to_world, seed.position);
            float size = mesh.size * seed.height;
            float share = share_of_leaves(size * pixels_per_metre(distance(root, eye), view), float(mesh.items));
            float rank = (float(number) + 0.5) / float(mesh.items);
            point = leaf_corner(mesh, leaf, corner, growth_of_leaf(rank, share), number, root.xz);
            float c = cos(seed.turned);
            float s = sin(seed.turned);
            mat3 turn = mat3(c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c);
            // The middle of the crown.
            center = root + vec3(0.0, 0.55 * seed.normal.y * seed.height, 0.0);
            world = root + turn * point.position * seed.height;
            out_normal = turn * point.normal;
        } else {
            leaf = frame.leaves.at[mesh.first + item];
            root = transform_point(to_world, vec3(0.0));
            center = transform_point(to_world, mesh.center);
            float size = mesh.size * scale_of(to_world);
            float share = share_of_leaves(size * pixels_per_metre(distance(center, eye), view), float(mesh.items));
            float rank = (float(item) + 0.5) / float(mesh.items);
            point = leaf_corner(mesh, leaf, corner, growth_of_leaf(rank, share), item, root.xz);
            world = transform_point(to_world, point.position);
            out_normal = transform_vector(to_world, point.normal);
        }
        vec4 sway = unpackUnorm4x8(leaf.sway);
        world = swayed(world, root.xz, sway.x, sway.y);
        // The side that is seen. The crown's own shape shows in the light as well.
        out_normal = normalize(out_normal);
        out_normal = dot(out_normal, eye - world) < 0.0 ? -out_normal : out_normal;
        // More so for the large leaves that stand for many.
        float crown = mix(0.7, 2.5, smoothstep(30.0, 200.0, distance(root, eye)));
        vec3 outside = normalize(world - center);
        out_normal = normalize(out_normal + crown * outside);
        out_tangent = outside * 2.5;
        out_uv = point.uv;
        uint tree = floatBitsToUint(root.x) ^ (floatBitsToUint(root.z) >> 3);
        float warm = random(tree) - 0.5;
        float bright = (0.85 + 0.3 * random(tree + 1u)) * (0.8 + 0.4 * random(item + 5u));
        out_tint = vec4(mesh.tint * bright * (1.0 + warm * vec3(0.35, 0.0, -0.2)), 1.0 - point.shade);
    }
    out_position = world;
    return true;
}

void main() {
    vec3 world;
    out_now = vec3(0.0, 0.0, 1.0);
    out_before = out_now;
    if (frame.temporal != 0) {
        wind = frame.wind_before;
        if (make(world)) {
            out_before = (frame.motion_matrices[1] * vec4(world, 1.0)).xyw;
        }
    }
    wind = frame.wind;
    if (make(world)) {
        out_now = (frame.motion_matrices[0] * vec4(world, 1.0)).xyw;
        gl_Position = frame.views[view].matrix * vec4(world, 1.0);
    }
}
