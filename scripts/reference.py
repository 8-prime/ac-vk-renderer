"""Renders a scene from the `export` example with Blender's path tracer, to compare our pictures with.

    blender --background --factory-startup --python scripts/reference.py -- <scene> <out.png> [1280x720] [samples]

scripts/truth.sh runs all of it.

There is no denoising and no clamping, so the only error is noise. The sun, the sky, the haze and the tone curve
are ours, as they are not what is compared. Fine noise that stays is light that got lucky in a mirror.
"""

import json
import math
import os
import sys
import time
from pathlib import Path

import bpy
import numpy as np
from mathutils import Matrix, Vector

args = sys.argv[sys.argv.index("--") + 1 :]
source, output = Path(args[0]), Path(args[1])
width, height = map(int, (args[2] if len(args) > 2 else "1280x720").split("x"))
samples = int(args[3]) if len(args) > 3 else 256
info = json.loads((source / "scene.json").read_text())

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
# Ours has y up, Blender has z up.
TURN = np.array([[1, 0, 0], [0, 0, -1], [0, 1, 0]], dtype=np.float32)


def turned(v):
    return Vector((v[0], -v[2], v[1]))


class Nodes:
    """Builds a material's nodes from expressions."""

    def __init__(self, material):
        self.tree = material.node_tree
        self.tree.nodes.clear()

    def add(self, kind, inputs=None, **settings):
        node = self.tree.nodes.new(kind)
        for name, value in settings.items():
            setattr(node, name, value)
        for name, value in (inputs or {}).items():
            self.set(node.inputs[name], value)
        return node

    def set(self, socket, value):
        if isinstance(value, bpy.types.NodeSocket):
            self.tree.links.new(value, socket)
        elif socket.type == "RGBA" and not hasattr(value, "__len__"):
            socket.default_value = (value, value, value, 1)
        else:
            socket.default_value = value

    def math(self, operation, a, b=0.0, c=0.0, clamp=False):
        node = self.add("ShaderNodeMath", {0: a, 1: b, 2: c}, operation=operation, use_clamp=clamp)
        return node.outputs[0]

    def vector(self, operation, a, b):
        def three(v):
            return v if isinstance(v, bpy.types.NodeSocket) or hasattr(v, "__len__") else (v, v, v)

        return self.add("ShaderNodeVectorMath", {0: three(a), 1: three(b)}, operation=operation).outputs[0]

    def lerp(self, a, b, part):
        return self.vector("ADD", self.vector("MULTIPLY", a, self.math("SUBTRACT", 1.0, part)),
                           self.vector("MULTIPLY", b, part))

    def mix(self, part, a, b):
        return self.add("ShaderNodeMixShader", {0: part, 1: a, 2: b}).outputs[0]


images = {}


def image(entry):
    name = entry["file"]
    if name not in images:
        loaded = bpy.data.images.load(str(source / name))
        loaded.colorspace_settings.name = "sRGB" if entry["color"] else "Non-Color"
        # Alpha is often something else than opacity.
        loaded.alpha_mode = "CHANNEL_PACKED"
        assert loaded.size[0] > 0, name
        images[name] = loaded
    return images[name]


def make_material(number, m):
    material = bpy.data.materials.new(f"m{number}")
    material.use_nodes = True
    n = Nodes(material)
    uv = n.add("ShaderNodeUVMap", uv_map="uv").outputs[0]

    def sample(entry, at=None):
        node = n.add("ShaderNodeTexImage", {"Vector": at or uv})
        node.image = image(entry)
        return node.outputs["Color"], node.outputs["Alpha"]

    def scaled(at, scale):
        # Our v points down.
        return n.vector("MULTIPLY", at, (scale[0], scale[1], 1))

    color, alpha = sample(m["diffuse"]) if m["diffuse"] else ((1, 1, 1), 1.0)
    if m["detail"]:
        paint, _ = sample(m["detail"], scaled(uv, [m["detail_scale"]] * 2))
        color = n.vector("MULTIPLY", color, n.lerp(paint, 1.0, alpha))
    layers = m.get("layers")
    if layers:
        at = uv
        if layers["top"]:
            split = n.add("ShaderNodeSeparateXYZ", {0: n.add("ShaderNodeNewGeometry").outputs["Position"]})
            # x and z of ours, with v upside down.
            at = n.add("ShaderNodeCombineXYZ", {0: split.outputs[0], 1: split.outputs[1]}).outputs[0]
        mask, last = sample(layers["mask"])
        parts = n.add("ShaderNodeSeparateColor", {0: mask})
        weights = [*parts.outputs[:3], last]
        total = (0, 0, 0)
        shine = 0.0
        for entry, scale, weight in zip(layers["maps"], layers["scales"], weights):
            layer, layer_alpha = sample(entry, scaled(at, scale)) if entry else ((1, 1, 1), 1.0)
            shine = n.math("MULTIPLY_ADD", layer_alpha, weight, shine)
            total = n.vector("ADD", total, n.vector("MULTIPLY", layer, weight))
        color = n.vector("MULTIPLY", color, total)
        alpha = n.math("MULTIPLY", alpha, shine)

    # What scene.frag makes of the maps.
    opaque = m["surface"] == "opaque"
    gloss = reflects = n.math("MULTIPLY", alpha, m["gloss"], clamp=True) if opaque and not m["detail"] and not m["foliage"] else 1.0
    coat = m["coat"]
    if m["shine"]:
        parts = n.add("ShaderNodeSeparateColor", {0: sample(m["shine"])[0]})
        red, gloss, blue = parts.outputs[:3]
        reflects = n.math("MAXIMUM", red, blue)
        coat = n.math("MULTIPLY", blue, coat)
    softer = n.math("POWER", n.math("MAXIMUM", gloss, 0.01), 0.25)
    roughness = n.math("DIVIDE", m["roughness"], softer, clamp=True)
    parts = n.add("ShaderNodeSeparateXYZ", {0: color})
    highest = n.math("MAXIMUM", n.math("MAXIMUM", parts.outputs[0], parts.outputs[1]), parts.outputs[2])
    lowest = n.math("MINIMUM", n.math("MINIMUM", parts.outputs[0], parts.outputs[1]), parts.outputs[2])
    strong = n.math("DIVIDE", n.math("SUBTRACT", highest, lowest), n.math("MAXIMUM", highest, 1e-3))
    fade = n.add("ShaderNodeMapRange", {"Value": strong, "From Min": 0.45, "From Max": 0.75, "To Min": 1.0,
                                        "To Max": 0.0}, interpolation_type="SMOOTHSTEP").outputs[0]
    metallic = n.math("MULTIPLY", fade, m["metallic"])
    gain = n.math("MULTIPLY_ADD", metallic, m["metal_gain"] - 1.0, 1.0)
    color = n.vector("MULTIPLY", color, n.math("MULTIPLY", gain, m["color"]))
    color = n.vector("MINIMUM", color, 1.0)
    color = n.vector("MULTIPLY", color, n.add("ShaderNodeAttribute", attribute_name="tint").outputs["Vector"])
    color = n.vector("MULTIPLY", color, n.add("ShaderNodeObjectInfo").outputs["Color"])
    color = n.vector("MINIMUM", color, 1.0)

    normal = None
    if m["normal"] or m["detail_normal"]:
        bumps = (0.5, 0.5, 1.0)
        if m["normal"]:
            bumps = sample(m["normal"])[0]
        if m["detail_normal"]:
            fine = sample(m["detail_normal"], scaled(uv, m["detail_normal_scale"]))[0]
            fine = n.vector("MULTIPLY", n.vector("SUBTRACT", fine, 0.5), (1, 1, 0))
            bumps = n.vector("ADD", bumps, fine)
        # Green points down in our textures.
        bumps = n.vector("ADD", n.vector("MULTIPLY", bumps, (1, -1, 1)), (0, 1, 0))
        normal = n.add("ShaderNodeNormalMap", {"Color": bumps}, uv_map="uv").outputs[0]
    smooth = n.add("ShaderNodeNewGeometry").outputs["Normal"]

    clear = n.add("ShaderNodeBsdfTransparent").outputs[0]
    if m["glass"]:
        inside = n.mix(alpha, clear, n.add("ShaderNodeBsdfDiffuse", {"Color": color}).outputs[0])
        mirror = n.add("ShaderNodeBsdfAnisotropic", {"Color": 1.0, "Roughness": m["roughness"]}).outputs[0]
        # A window is thin. From behind, the node would take it for the inside of a block of glass, which mirrors all.
        behind = n.add("ShaderNodeNewGeometry").outputs["Backfacing"]
        ior = n.math("ADD", n.math("MULTIPLY", behind, 1 / 1.5 - 1.5), 1.5)
        result = n.mix(n.add("ShaderNodeFresnel", {"IOR": ior}).outputs[0], inside, mirror)
    else:
        level = n.math("MULTIPLY_ADD", reflects, 0.6, 0.4)
        inputs = {
            "Base Color": color,
            "Metallic": metallic,
            "Roughness": roughness,
            "IOR": 1.5,
            # 0.5 stands for a reflectance of 0.04.
            "Specular IOR Level": n.math("MULTIPLY", level, m["reflectance"] / 0.08),
            "Coat Weight": coat,
            "Coat Roughness": m["coat_roughness"],
            "Coat IOR": 1.5,
            "Coat Normal": smooth,
        }
        if normal:
            inputs["Normal"] = normal
        if m["emissive"] > 0:
            inputs |= {"Emission Color": color, "Emission Strength": m["emissive"]}
        result = n.add("ShaderNodeBsdfPrincipled", inputs).outputs[0]
        if m["translucency"] > 0:
            through = n.add("ShaderNodeBsdfTranslucent", {"Color": color}).outputs[0]
            result = n.mix(m["translucency"], result, through)
        if m["surface"] == "cut":
            result = n.mix(n.math("GREATER_THAN", alpha, m["alpha_ref"]), clear, result)
        elif m["surface"] == "blend":
            result = n.mix(alpha, clear, result)
        if m["surface"] != "blend" and not m["foliage"]:
            # Walls with one side are not drawn from behind.
            behind = n.math("MULTIPLY", n.add("ShaderNodeNewGeometry").outputs["Backfacing"],
                            n.add("ShaderNodeLightPath").outputs["Is Camera Ray"])
            result = n.mix(behind, result, clear)
    n.add("ShaderNodeOutputMaterial", {"Surface": result})
    return material


materials = [make_material(i, m) for i, m in enumerate(info["materials"])]
print("materials:", len(materials), "images:", len(images))


def make_mesh(entry):
    count, triangles = entry["vertices"], entry["triangles"]
    data = np.fromfile(source / f"{entry['name']}.bin", dtype=np.float32)
    ends = np.cumsum([3 * count, 3 * count, 2 * count, 3 * count, 3 * triangles, triangles])
    places, normals, uvs, tints, indices, numbers = np.split(data, ends[:-1])
    indices, numbers = indices.view(np.int32), numbers.view(np.int32)
    mesh = bpy.data.meshes.new(entry["name"])
    mesh.vertices.add(count)
    mesh.vertices.foreach_set("co", (places.reshape(-1, 3) @ TURN.T).ravel())
    mesh.loops.add(3 * triangles)
    mesh.loops.foreach_set("vertex_index", indices)
    mesh.polygons.add(triangles)
    mesh.polygons.foreach_set("loop_start", np.arange(0, 3 * triangles, 3, dtype=np.int32))
    used, slots = np.unique(numbers, return_inverse=True)
    for number in used:
        mesh.materials.append(materials[number])
    mesh.polygons.foreach_set("material_index", slots.astype(np.int32).ravel())
    layer = mesh.uv_layers.new(name="uv")
    flipped = uvs.reshape(-1, 2) * (1, -1) + (0, 1)
    layer.uv.foreach_set("vector", flipped[indices].astype(np.float32).ravel())
    tint = mesh.attributes.new("tint", "FLOAT_VECTOR", "POINT")
    tint.data.foreach_set("vector", tints)
    mesh.update(calc_edges=True)
    mesh.normals_split_custom_set_from_vertices(normals.reshape(-1, 3) @ TURN.T)
    return mesh


meshes = [make_mesh(entry) for entry in info["objects"]]
print(f"meshes after {time.process_time():.0f} s", flush=True)
turn = Matrix(TURN.tolist()).to_4x4()
instances = np.fromfile(source / "instances.bin", dtype=np.float32).reshape(-1, 20)
for i, row in enumerate(instances):
    number = int(row[0])
    thing = bpy.data.objects.new(f"{i}", meshes[number])
    thing.matrix_world = turn @ Matrix(row[1:17].reshape(4, 4).tolist()) @ turn.inverted()
    thing.color = (*row[17:20], 1)
    thing.visible_shadow = info["objects"][number]["shadows"]
    scene.collection.objects.link(thing)

print(f"things after {time.process_time():.0f} s", flush=True)

sun = bpy.data.lights.new("sun", "SUN")
strength = max(info["sun"])
sun.energy = strength
sun.color = [c / strength for c in info["sun"]]
sun.angle = 2 * 0.00465
thing = bpy.data.objects.new("sun", sun)
thing.rotation_euler = turned(info["to_sun"]).to_track_quat("Z", "Y").to_euler()
scene.collection.objects.link(thing)

sky_width, sky_height = info["sky"]
sky = np.fromfile(source / "sky.bin", dtype=np.float32)
picture = bpy.data.images.new("sky", sky_width, sky_height, float_buffer=True, is_data=True)
picture.pixels.foreach_set(sky)
picture.pack()
world = bpy.data.worlds.new("world")
scene.world = world
world.use_nodes = True
n = Nodes(world)
node = n.add("ShaderNodeTexEnvironment")
node.image = picture
n.add("ShaderNodeOutputWorld", {"Surface": n.add("ShaderNodeBackground", {"Color": node.outputs[0]}).outputs[0]})

camera = bpy.data.cameras.new("camera")
camera.sensor_fit = "VERTICAL"
camera.angle_y = math.radians(info["fov"])
camera.clip_start, camera.clip_end = 0.1, 1e5
thing = bpy.data.objects.new("camera", camera)
eye, target = turned(info["eye"]), turned(info["target"])
thing.location = eye
thing.rotation_euler = (target - eye).to_track_quat("-Z", "Y").to_euler()
scene.collection.objects.link(thing)
scene.camera = thing

scene.render.engine = "CYCLES"
cycles = scene.cycles
cycles.device = "CPU"
# DEVICE=GPU is much faster on NVIDIA's cards, if the scene fits into their memory.
if os.environ.get("DEVICE") == "GPU":
    preferences = bpy.context.preferences.addons["cycles"].preferences
    preferences.compute_device_type = "OPTIX"
    preferences.get_devices()
    for device in preferences.devices:
        device.use = device.type == "OPTIX"
    cycles.device = "GPU"
cycles.samples = samples
cycles.use_adaptive_sampling = False
cycles.use_denoising = False
cycles.sample_clamp_direct = cycles.sample_clamp_indirect = 0
cycles.blur_glossy = 0
cycles.caustics_reflective = cycles.caustics_refractive = True
cycles.use_light_tree = True
cycles.max_bounces = 16
cycles.diffuse_bounces = cycles.glossy_bounces = cycles.transmission_bounces = 16
cycles.transparent_max_bounces = 256
scene.render.resolution_x, scene.render.resolution_y = width, height
scene.render.resolution_percentage = 100
layer = bpy.context.view_layer
layer.use_pass_z = True
layer.use_pass_position = True
# To see which part of the light is wrong. They stay in the EXR file.
for part in ("diffuse", "glossy"):
    for kind in ("direct", "indirect", "color"):
        setattr(layer, f"use_pass_{part}_{kind}", True)
settings = scene.render.image_settings
if hasattr(settings, "media_type"):
    settings.media_type = "MULTI_LAYER_IMAGE"
settings.file_format = "OPEN_EXR_MULTILAYER"
settings.color_depth = "32"
raw = output.with_suffix(".exr")
scene.render.filepath = str(raw.resolve())
start = time.time()
bpy.ops.render.render(write_still=True)
print(f"rendered in {time.time() - start:.0f} s")

import OpenImageIO as oiio  # noqa: E402

file = oiio.ImageInput.open(str(raw))
names, parts = [], []
# Each pass is a picture of its own.
while file.seek_subimage(len(parts), 0):
    part = file.spec().get_string_attribute("name")
    names += [f"{part}.{name}" for name in file.spec().channelnames]
    parts.append(np.asarray(file.read_image("float")).reshape(height, width, -1))
data = np.concatenate(parts, axis=-1)
file.close()
print("passes:", names)


def channels(part, letters):
    return data[..., [next(i for i, c in enumerate(names) if part in c and c.endswith("." + x)) for x in letters]]


light = channels("Combined", "RGB").astype(np.float64)
place = channels("Position", "XYZ").astype(np.float64)
depth = channels("Depth", ["Z" if any("Depth" in c and c.endswith(".Z") for c in names) else "V"])[..., 0]

# The haze of light.glsl.
way = place - np.array(eye)
far = np.linalg.norm(way, axis=-1)
hit = (depth < 1e5) & (far > 0)
direction = way / np.maximum(far, 1e-4)[..., None]
climb = way[..., 2] * info["haze_falloff"]
near = np.abs(climb) < 1e-3
part = np.where(near, 1 - 0.5 * climb, (1 - np.exp(-climb)) / np.where(near, 1, climb))
left = np.exp(-np.array(info["haze"]) * (far * part)[..., None])
direction[..., 2] = np.clip(direction[..., 2], 0.02, 1)
direction /= np.linalg.norm(direction, axis=-1, keepdims=True)
sky = sky.reshape(sky_height, sky_width, 4)
u = 0.5 - np.arctan2(direction[..., 1], direction[..., 0]) / (2 * np.pi)
v = np.arcsin(direction[..., 2]) / np.pi + 0.5
behind = sky[np.minimum((v * sky_height).astype(int), sky_height - 1), (u * sky_width).astype(int) % sky_width, :3]
light = np.where(hit[..., None], light * left + behind * (1 - left), light)


# What tone.glsl does.
def smoothstep(low, high, x):
    t = np.clip((x - low) / (high - low), 0, 1)
    return t * t * (3 - 2 * t)


def graded(x):
    light = np.maximum(x @ np.array([0.2126, 0.7152, 0.0722]), 1e-5)[..., None]
    strong = 1 - x.min(-1) / np.maximum(x.max(-1), 1e-5)
    color = 1.18 - 0.18 * np.maximum(smoothstep(0.4, 1.5, light), smoothstep(0.55, 0.9, strong)[..., None])
    part = smoothstep(-4.322, -1.322, np.log2(light))
    return np.maximum(light + (x - light) * color, 0) * (1.2 + (1.42 - 1.2) * part)


def tone_map(x):
    x = graded(x)
    start, length, black = 0.22, 0.4, 1.25
    line = (1 - start) * length
    end = start + line
    toe = start * (x / start) ** black
    shoulder = 1 - (1 - end) * np.exp(-(x - end) / (1 - end))
    t = np.clip(x / start, 0, 1)
    above = t * t * (3 - 2 * t)
    return toe * (1 - above) + np.where(x < end, x, shoulder) * above


color = np.clip(tone_map(np.maximum(light * info["exposure"], 0)), 0, 1)
color = np.where(color <= 0.0031308, color * 12.92, 1.055 * color ** (1 / 2.4) - 0.055)
pixels = (color * 255 + 0.5).astype(np.uint8)


def save(path, pixels):
    target = oiio.ImageOutput.create(str(path))
    target.open(str(path), oiio.ImageSpec(pixels.shape[1], pixels.shape[0], 3, "uint8"))
    target.write_image(np.ascontiguousarray(pixels))
    target.close()
    print("saved:", path)


save(output, pixels)
ours = output.with_name("ours.png")
if ours.exists():
    ours = np.asarray(oiio.ImageBuf(str(ours)).get_pixels(oiio.UINT8)).reshape(height, width, -1)[..., :3]
    save(output.with_name("both.png"), np.concatenate([ours, pixels], axis=1))
