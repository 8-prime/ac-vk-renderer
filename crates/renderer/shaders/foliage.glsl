// How many leaves and blades are drawn, and how the wind moves them. Needs scene.glsl.
//
// Far away, a part of the leaves is drawn and each is larger, so that together they still cover the
// same area. The part follows from the distance alone. A leaf shrinks to nothing before it is left out,
// so nothing pops up.

// Far away, plants have at least so many leaves.
const float FEWEST = 32.0;
// The part of the drawn leaves that are about to vanish.
const float VANISHING = 0.15;

// The size of one metre in pixels, `far` metres from the eye. For shadows, not more than the map has, and
// only half of it, as nobody sees the single leaves of a shadow.
float pixels_per_metre(float far, uint view) {
    float pixels = frame.views[0].scale / max(far, 0.5);
    return view == 0 ? pixels : min(0.5 * pixels, frame.views[view].scale);
}

// The leaves at the end of each list are inside of the crown, where hardly anyone sees them. So the others
// need to grow only once less than this part is left.
const float OUTER = 0.65;

// The part of the leaves to draw for leaves of this size in pixels. Not limited to 1.
float share_of_leaves(float pixels, float count) {
    float part = pixels / frame.leaf_size;
    return max(OUTER * part * part, FEWEST / count);
}

// The same for the width of blades, which do not get longer. Far away, the ground shows between them, which
// has the same colour.
float share_of_blades(float pixels, float far) {
    // Thinner things than leaves are fine, as long as a pixel can show them.
    return pixels / (0.3 * frame.leaf_size) * (1.0 - 0.7 * smoothstep(0.1, 0.7, far / frame.grass_reach));
}

// The factor for the size of the leaf at `rank`, from 0 to 1, if this share is drawn: 0 if it is left out. All
// others are larger the fewer there are.
float growth(float rank, float share) {
    return clamp((share - rank) / (VANISHING * share), 0.0, 1.0);
}

float growth_of_leaf(float rank, float share) {
    return growth(rank, share) * inversesqrt(min(share / OUTER, 1.0));
}

float scale_of(Transform t) {
    return length(vec3(t.rows[0].x, t.rows[1].x, t.rows[2].x));
}

// How many leaves or blades of a mesh one view draws, from the start of its list.
uint drawn_items(Mesh mesh, Transform to_world, uint view) {
    float far = distance(transform_point(to_world, mesh.center), frame.eye.xyz);
    float size = mesh.size * scale_of(to_world);
    if (mesh.kind == LEAVES) {
        float share = share_of_leaves(size * pixels_per_metre(far, view), float(mesh.items));
        return uint(ceil(min(share, 1.0) * float(mesh.items)));
    }
    // The closest seed that there may be.
    far = max(far - length(mesh.half_size), 0.0);
    float share;
    if (mesh.kind == TREES) {
        // The box around the trees is a bit higher than the highest one.
        size *= 2.0 * mesh.half_size.y;
        share = share_of_leaves(size * pixels_per_metre(far, view), float(mesh.items));
    } else {
        if (far > frame.grass_reach) {
            return 0;
        }
        share = share_of_blades(size * pixels_per_metre(far, view), far);
    }
    return uint(ceil(min(share, 1.0) * float(mesh.items))) * mesh.seeds;
}

// `Frame::wind`, or that of the last frame.
vec4 wind;

// Where the wind moves a point of a plant that stands at `root`. `amount` and `phase` are those of `Sway`.
vec3 swayed(vec3 place, vec2 root, float amount, float phase) {
    float speed = length(wind.xz);
    if (amount <= 0.0 || speed < 1e-3) {
        return place;
    }
    vec2 along = wind.xz / speed;
    float time = wind.w;
    // Gusts travel with the wind.
    float way = dot(root, along);
    float gust = 0.6 + 0.25 * sin(0.7 * time - 0.07 * way) + 0.15 * sin(1.7 * time - 0.19 * way);
    float bent = speed * amount * amount * 0.03 * gust;
    float turn = (1.6 + phase) * time + 6.2831853 * phase + way;
    float swing = speed * amount * 0.008 * gust * sin(turn);
    vec2 side = vec2(-along.y, along.x);
    vec2 flat_way = along * (bent + 0.6 * swing) + side * swing;
    return place + vec3(flat_way.x, swing * 0.7, flat_way.y);
}

float random(uint seed) {
    seed = seed * 747796405u + 2891336453u;
    seed = ((seed >> ((seed >> 28) + 4u)) ^ seed) * 277803737u;
    return float((seed >> 22) ^ seed) / 4294967295.0;
}
