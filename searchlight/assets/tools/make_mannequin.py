#!/usr/bin/env python3
"""The shared humanoid placeholder: a segmented mannequin on the engine's 16 humanoid bones
(Unreal mannequin names), one box per bone, rigidly skinned.

Standard library only. It is the game's no-art fallback: an art
folder's files at the same relative paths take its place one file at a time (ADR-0042).

    python3 -I make_mannequin.py [output-directory]

The output directory defaults to characters/mannequin/ beside tools/. Outputs:
- mannequin.glb     enemies and any third-person body: every box, head included
- mannequin_fp.glb  the player's body: same rig and clips, no head or neck mesh, so the
                    camera never sits inside one (the head bone stays for the rig)
- head.glb          head and neck as one rigid part that rides the `head` bone, for the
                    player's shadow

1.8 m tall, +Y up, facing +Z (the character's left is +X), origin on the floor between the feet.
Bones have identity rest rotations, so a clip's rotation is the bone's bend from standing.
Both bodies carry the named points `hold_r` and `hold_l`: empty children of `hand_r` and
`hand_l`, where a held weapon's grips go. `hold_r` is at the joint; `hold_l` is ahead of it,
where the rifle's handguard is (see HOLD_L).
"""

from __future__ import annotations

import math
import sys
from pathlib import Path

# `python3 -I` leaves the script's own folder off the path; no bytecode is left beside the tools.
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

from gltf_writer import (IDENTITY, Document, Geometry, add, dot, euler_x, euler_y, euler_z, length,
                         normalize, quat_between, quat_conj, quat_mul, quat_rotate, scale, sub,
                         translation_matrix)

# name, parent, offset from parent joint (metres)
BONES = (
    ("pelvis", None, (0.0, 0.95, 0.0)),
    ("spine_01", "pelvis", (0.0, 0.15, 0.0)),
    ("neck_01", "spine_01", (0.0, 0.40, 0.0)),
    ("head", "neck_01", (0.0, 0.10, 0.0)),
    ("upperarm_l", "spine_01", (0.21, 0.36, 0.0)),
    ("lowerarm_l", "upperarm_l", (0.0, -0.30, 0.0)),
    ("hand_l", "lowerarm_l", (0.0, -0.27, 0.0)),
    ("upperarm_r", "spine_01", (-0.21, 0.36, 0.0)),
    ("lowerarm_r", "upperarm_r", (0.0, -0.30, 0.0)),
    ("hand_r", "lowerarm_r", (0.0, -0.27, 0.0)),
    ("thigh_l", "pelvis", (0.10, -0.05, 0.0)),
    ("calf_l", "thigh_l", (0.0, -0.42, 0.0)),
    ("foot_l", "calf_l", (0.0, -0.40, 0.0)),
    ("thigh_r", "pelvis", (-0.10, -0.05, 0.0)),
    ("calf_r", "thigh_r", (0.0, -0.42, 0.0)),
    ("foot_r", "calf_r", (0.0, -0.40, 0.0)),
)

# Each hand carries four fingers and a thumb of three box joints in a chain, identity at rest and
# bent about +X, so the game's fist rule has finger bones to pose. The clips never move them.
# Name, offset of the first joint from the hand (metres, the hand points down -Y).
FINGER_JOINTS, FINGER_SEGMENT = 3, 0.03
FINGERS = (
    ("index", (0.0165, -0.12, 0.0)), ("middle", (0.0055, -0.12, 0.0)),
    ("ring", (-0.0055, -0.12, 0.0)), ("pinky", (-0.0165, -0.12, 0.0)),
    ("thumb", (0.03, -0.03, 0.0)),
)


def finger_bones():
    """The finger joints of both hands, each after its parent: name, parent, offset."""
    bones = []
    for side, mirror in (("l", 1.0), ("r", -1.0)):
        for finger, (x, y, z) in FINGERS:
            parent = f"hand_{side}"
            for depth in range(1, FINGER_JOINTS + 1):
                name = f"digit_{finger}_{depth}_{side}"
                bones.append((name, parent, (x * mirror, y, z) if depth == 1 else (0.0, -FINGER_SEGMENT, 0.0)))
                parent = name
    return tuple(bones)


BONES = BONES + finger_bones()
FINGER_BOXES = {name: ((0.0, -FINGER_SEGMENT / 2, 0.0), (0.01, FINGER_SEGMENT, 0.01), "skin")
                for name, _, _ in finger_bones()}
INDEX = {name: i for i, (name, _, _) in enumerate(BONES)}
PARENT = {name: parent for name, parent, _ in BONES}
OFFSET = {name: offset for name, _, offset in BONES}

UPPER_ARM, LOWER_ARM = 0.30, 0.27

# Each box in its bone's space: centre, size, material.
BOXES = {
    "pelvis": ((0.0, 0.02, 0.0), (0.32, 0.18, 0.20), "cloth"),
    # The chest ends at the shoulders and is shallow, so its top edge stays 5.5 cm from the eye of a
    # crouched body that looks straight down, leaning, with its back raised. The neck
    # reaches down to meet it.
    "spine_01": ((0.0, 0.15, 0.0), (0.38, 0.38, 0.14), "cloth"),
    "neck_01": ((0.0, 0.02, 0.0), (0.10, 0.16, 0.10), "skin"),
    "head": ((0.0, 0.12, 0.01), (0.20, 0.24, 0.22), "skin"),
    "upperarm_l": ((0.0, -0.15, 0.0), (0.10, 0.30, 0.10), "cloth"),
    "lowerarm_l": ((0.0, -0.135, 0.0), (0.09, 0.27, 0.09), "cloth"),
    "hand_l": ((0.0, -0.06, 0.0), (0.05, 0.12, 0.08), "skin"),
    "thigh_l": ((0.0, -0.21, 0.0), (0.14, 0.42, 0.14), "trousers"),
    "calf_l": ((0.0, -0.20, 0.0), (0.12, 0.40, 0.12), "trousers"),
    "foot_l": ((0.0, -0.04, 0.05), (0.10, 0.08, 0.24), "boots"),
}
for _bone in ("upperarm", "lowerarm", "hand", "thigh", "calf", "foot"):
    BOXES[f"{_bone}_r"] = BOXES[f"{_bone}_l"]

COLOURS = {
    "cloth": (0.42, 0.45, 0.47), "trousers": (0.30, 0.32, 0.33),
    "boots": (0.12, 0.11, 0.10), "skin": (0.72, 0.60, 0.50),
}
HEAD_PARTS = ("head", "neck_01")


def rest_global(name):
    pos = (0.0, 0.0, 0.0)
    while name:
        pos = add(pos, OFFSET[name])
        name = PARENT[name]
    return pos


# --- poses: dict bone -> local rotation, plus "root" -> pelvis translation offset ---

def legs_walk(phase, swing, knee, lean=0.0):
    """Opposed leg swing; phase in [0, 1)."""
    s = math.sin(2 * math.pi * phase)
    lift_l = max(0.0, math.sin(2 * math.pi * phase + math.pi / 2))
    lift_r = max(0.0, math.sin(2 * math.pi * phase - math.pi / 2))
    return {
        "thigh_l": euler_x(-swing * s), "calf_l": euler_x(knee * lift_l),
        "thigh_r": euler_x(swing * s), "calf_r": euler_x(knee * lift_r),
        "spine_01": euler_x(lean),
    }


def arms_swing(phase, swing):
    s = math.sin(2 * math.pi * phase)
    return {
        "upperarm_l": euler_x(swing * s), "lowerarm_l": euler_x(-15.0),
        "upperarm_r": euler_x(-swing * s), "lowerarm_r": euler_x(-15.0),
    }


def crouch(depth=1.0):
    """Knees forward, hips back and down: thighs -80, calves +90, feet back to level."""
    t, c = -80.0 * depth, 90.0 * depth
    drop = 0.353 * depth
    return {
        "root": (0.0, -drop, -0.25 * depth),
        "thigh_l": euler_x(t), "calf_l": euler_x(c), "foot_l": euler_x(-(t + c)),
        "thigh_r": euler_x(t), "calf_r": euler_x(c), "foot_r": euler_x(-(t + c)),
        "spine_01": euler_x(18.0 * depth),
    }


def two_bone(shoulder, target, pole):
    """Elbow position for an arm from shoulder to target, bending towards pole."""
    d_vec = sub(target, shoulder)
    d = min(length(d_vec), UPPER_ARM + LOWER_ARM - 1e-3)
    u = normalize(d_vec)
    x = (UPPER_ARM ** 2 - LOWER_ARM ** 2 + d * d) / (2 * d)
    h = math.sqrt(max(0.0, UPPER_ARM ** 2 - x * x))
    p = sub(pole, scale(u, dot(pole, u)))
    return add(add(shoulder, scale(u, x)), scale(normalize(p), h))


def arm_to(side, hand_target, pole, spine_rot=IDENTITY, root=(0.0, 0.0, 0.0), pelvis_rot=IDENTITY):
    """Local rotations for upperarm and lowerarm that put the wrist at hand_target (model space)."""
    parent_rot = quat_mul(pelvis_rot, spine_rot)
    pelvis = add(OFFSET["pelvis"], root)
    spine = add(pelvis, quat_rotate(pelvis_rot, OFFSET["spine_01"]))
    shoulder = add(spine, quat_rotate(parent_rot, OFFSET[f"upperarm_{side}"]))
    elbow = two_bone(shoulder, hand_target, pole)
    down = quat_rotate(parent_rot, (0.0, -1.0, 0.0))
    upper_world = quat_mul(quat_between(down, sub(elbow, shoulder)), parent_rot)
    lower_down = quat_rotate(upper_world, (0.0, -1.0, 0.0))
    lower_world = quat_mul(quat_between(lower_down, sub(hand_target, elbow)), upper_world)
    return {
        f"upperarm_{side}": quat_mul(quat_conj(parent_rot), upper_world),
        f"lowerarm_{side}": quat_mul(quat_conj(upper_world), lower_world),
        # The hand keeps the model's orientation, so a rifle attached at hand_r points +Z.
        f"hand_{side}": quat_conj(lower_world),
    }


# Wrist positions holding the rifle at the ready, model space when standing. The left arm keeps
# about a quarter of its length spare, so the hand still reaches when the view looks steeply up.
# The left wrist cannot reach the rifle's grip_l (0.57 m of arm, the grip 0.70 m from the
# shoulder), so the left hand holds it with `hold_l` ahead of the wrist by HOLD_L, which puts
# `hold_l` on the rifle's grip_l when grip_r sits at GRIP_R (make_weapons.py: grip_l at
# RIFLE_GRIP_L).
GRIP_R = (-0.04, 1.47, 0.257)
GRIP_L = (-0.04, 1.40, 0.34)
RIFLE_GRIP_L = (0.0, -0.02, 0.40)
HOLD_L = sub(add(GRIP_R, RIFLE_GRIP_L), GRIP_L)


def hold_rifle(spine_deg=0.0, root=(0.0, 0.0, 0.0)):
    spine_rot = euler_x(spine_deg)
    pose = {"spine_01": spine_rot}
    grip_r, grip_l = add(GRIP_R, root), add(GRIP_L, root)
    pose.update(arm_to("r", grip_r, (-1.0, -1.0, 0.0), spine_rot, root))
    pose.update(arm_to("l", grip_l, (1.0, -1.0, -0.3), spine_rot, root))
    return pose


LOW_READY_DEGREES = 35.0


def hold_rifle_lowered(degrees):
    """The rifle held at the ready, then pitched muzzle-down by `degrees` about the right grip: the
    right wrist stays on GRIP_R, both hands turn with the rifle, and the left wrist follows so
    `hold_l` stays on the rifle's grip_l. At 0 degrees it is `hold_rifle(0)`."""
    turn = euler_x(degrees)
    grip_l = add(GRIP_R, quat_rotate(turn, sub(RIFLE_GRIP_L, HOLD_L)))
    pose = {"spine_01": IDENTITY}
    pose.update(arm_to("r", GRIP_R, (-1.0, -1.0, 0.0)))
    pose.update(arm_to("l", grip_l, (1.0, -1.0, -0.3)))
    for hand in ("hand_r", "hand_l"):
        pose[hand] = quat_mul(pose[hand], turn)
    return pose


def hold_rifle_braced(root):
    """The rifle held where hold_rifle holds it, the shoulders lowered with the pelvis to `root`."""
    pose = {"spine_01": IDENTITY, "root": root}
    pose.update(arm_to("r", GRIP_R, (-1.0, -1.0, 0.0), IDENTITY, root))
    pose.update(arm_to("l", GRIP_L, (1.0, -1.0, -0.3), IDENTITY, root))
    return pose


# --- forward gaits: the planted foot moves back at the gait's speed, so the clip's stride speed is
# a design number and the feet do not slide when it is played at the matching rate ---

THIGH, CALF = 0.42, 0.40
HIP_HEIGHT = OFFSET["pelvis"][1] + OFFSET["thigh_l"][1]            # standing hip, above the floor
ANKLE_HEIGHT = HIP_HEIGHT - THIGH - CALF                           # the foot bone, flat on the floor
LIFT = 0.12                                                        # how high a swinging ankle rises


def clamp(x, low, high):
    return max(low, min(high, x))


def leg_ik(dz, dy):
    """Thigh, calf and foot rotations that put the ankle at (dz forward, dy up) from the hip, the
    knee forward and the foot level."""
    d = min(math.hypot(dz, dy), (THIGH + CALF) * 0.999)
    toward = math.atan2(dz, -dy)    # from straight down, towards +Z
    hip = math.acos(clamp((THIGH ** 2 + d * d - CALF ** 2) / (2 * THIGH * d), -1.0, 1.0))
    knee = math.pi - math.acos(clamp((THIGH ** 2 + CALF ** 2 - d * d) / (2 * THIGH * CALF), -1.0, 1.0))
    thigh = toward + hip
    return (euler_x(-math.degrees(thigh)), euler_x(math.degrees(knee)),
            euler_x(math.degrees(thigh - knee)))


def ankle_track(phase, duty, stride):
    """The ankle's (z, height above the flat foot) over one loop: planted and moving back at
    stride / duty per loop, then swung forward."""
    if phase < duty:
        return stride / 2 - stride * phase / duty, 0.0
    u = (phase - duty) / (1.0 - duty)
    # The ankle leaves and meets the floor steeply, so a sample just off the floor is not planted.
    return -stride / 2 + stride * (0.5 - 0.5 * math.cos(math.pi * u)), LIFT * math.sin(math.pi * u) ** 0.25


def gait_drop(duty, stride):
    """How far the pelvis sits below standing so the legs reach every ankle of the track."""
    reach = (THIGH + CALF) * 0.995
    drop = 0.0
    for i in range(240):
        z, lift = ankle_track(i / 240.0, duty, stride)
        drop = min(drop, lift - (HIP_HEIGHT - ANKLE_HEIGHT) + math.sqrt(max(reach ** 2 - z * z, 0.0)))
    return drop


def gait(speed, seconds, duty):
    """A clip's pose function for a forward gait whose planted foot moves back at `speed` m/s:
    the feet alternate half a loop apart, each planted for `duty` of it."""
    stride = speed * duty * seconds
    drop = gait_drop(duty, stride)

    def pose(t):
        legs = {"root": (0.0, drop, 0.0)}
        for side, shift in (("l", 0.0), ("r", 0.5)):
            z, lift = ankle_track((t + shift) % 1.0, duty, stride)
            thigh, calf, foot = leg_ik(z, lift - (HIP_HEIGHT + drop - ANKLE_HEIGHT))
            legs.update({f"thigh_{side}": thigh, f"calf_{side}": calf, f"foot_{side}": foot})
        return merge(legs, hold_rifle_braced((0.0, drop, 0.0)))
    return pose


def prone(arm_phase=None, leg_phase=None):
    pose = {"root": (0.0, -0.84, -0.55), "pelvis": euler_x(90.0),
            "thigh_l": euler_x(-5.0), "thigh_r": euler_x(-5.0),
            "foot_l": euler_x(60.0), "foot_r": euler_x(60.0),
            "spine_01": euler_x(-10.0),
            "upperarm_l": euler_x(-175.0), "upperarm_r": euler_x(-175.0),
            "neck_01": euler_x(-50.0)}
    if arm_phase is not None:
        s = math.sin(2 * math.pi * arm_phase)
        pose["upperarm_l"] = euler_x(-175.0 + 25.0 * s)
        pose["upperarm_r"] = euler_x(-175.0 - 25.0 * s)
        pose["thigh_l"] = quat_mul(euler_z(12.0), euler_x(-5.0 - 20.0 * max(0.0, -s)))
        pose["calf_l"] = euler_x(60.0 * max(0.0, -s))
        pose["thigh_r"] = quat_mul(euler_z(-12.0), euler_x(-5.0 - 20.0 * max(0.0, s)))
        pose["calf_r"] = euler_x(60.0 * max(0.0, s))
        pose["pelvis"] = quat_mul(euler_x(90.0), euler_y(6.0 * s))
    return pose


def merge(*poses):
    out = {}
    for p in poses:
        out.update(p)
    return out


def death(t):
    """Knees give way, then fall backwards onto the back."""
    if t <= 0.4:
        k = t / 0.4
        p = crouch(0.6 * k)
        p["spine_01"] = euler_x(-15.0 * k)
        p["upperarm_l"] = euler_z(25.0 * k)
        p["upperarm_r"] = euler_z(-25.0 * k)
        return on_floor(p)
    k = min(1.0, (t - 0.4) / 0.6)
    ease = 1 - (1 - k) ** 2
    p = crouch(0.6 * (1 - ease))
    # From the half-crouch (pelvis 0.21 m down, 0.15 m back) to lying on the back, pelvis 0.11 m up.
    p["root"] = (0.0, -0.212 * (1 - ease) - 0.84 * ease, -0.15 * (1 - ease) - 0.55 * ease)
    p["pelvis"] = euler_x(-90.0 * ease)
    p["spine_01"] = euler_x(-15.0 * (1 - ease))
    p["upperarm_l"] = euler_z(25.0 + 35.0 * ease)
    p["upperarm_r"] = euler_z(-25.0 - 35.0 * ease)
    p["thigh_l"] = euler_x(-48.0 * (1 - ease) - 20.0 * ease)
    p["calf_l"] = euler_x(54.0 * (1 - ease) + 30.0 * ease)
    p["thigh_r"] = euler_x(-48.0 * (1 - ease))
    p["calf_r"] = euler_x(54.0 * (1 - ease))
    p["foot_l"] = p["foot_r"] = IDENTITY
    return on_floor(p)


# name, duration (s), keys, pose(t in [0, 1])
CLIPS = (
    ("idle", 2.0, 5, lambda t: {"spine_01": euler_x(1.5 * math.sin(2 * math.pi * t))}),
    ("walk", 1.0, 9, lambda t: merge(legs_walk(t, 25.0, 40.0), arms_swing(t, 15.0))),
    ("run", 0.7, 9, lambda t: merge(legs_walk(t, 45.0, 80.0, lean=10.0), arms_swing(t, 35.0),
                                    {"lowerarm_l": euler_x(-80.0), "lowerarm_r": euler_x(-80.0)})),
    # Deeper than the walk's crouch: the game raises this clip's back until its head bone is 3.2 cm
    # under the crouched eye (SHIPPED_LOW_STANCE), which puts the lower foot on the floor.
    ("crouch_idle", 2.0, 3, lambda t: merge(crouch(1.09), {
        "spine_01": euler_x(18.0 * 1.09 + 70.0), "neck_01": euler_x(-70.0)})),
    ("crouch_walk", 1.2, 9, lambda t: merge(
        crouch(),
        {"thigh_l": euler_x(-80.0 - 15.0 * math.sin(2 * math.pi * t)),
         "thigh_r": euler_x(-80.0 + 15.0 * math.sin(2 * math.pi * t))})),
    ("prone_idle", 2.0, 3, lambda t: prone()),
    ("crawl", 1.6, 9, lambda t: prone(arm_phase=t)),
    ("rifle_idle", 2.0, 5, lambda t: hold_rifle(1.0 * math.sin(2 * math.pi * t))),
    # The forward gaits: planted-foot speed in m/s (the stride speed the game measures), loop
    # seconds (a whole number of 60 Hz ticks), the share of the loop each foot is planted, and
    # keys (one per tick). The jog and the run are the speeds the player jogs and sprints at
    # (SHIPPED_JOG_SPEED, SHIPPED_SPRINT_SPEED); the walk is the backpedal pace.
    ("rifle_walk", 0.70, 43, gait(1.9, 0.70, 0.60)),
    ("rifle_jog_slow", 0.50, 31, gait(3.75, 0.50, 0.50)),
    ("rifle_jog", 0.40, 25, gait(6.0, 0.40, 0.40)),
    ("rifle_run", 0.35, 22, gait(8.0, 0.35, 0.35)),
    # Placeholder reload stages and the magazine check: the rifle held at the ready with the
    # spine dipping and coming back, a different way for each, so the arms visibly move.
    ("rifle_mag_out", 1.0, 5, lambda t: hold_rifle(6.0 * math.sin(math.pi * t))),
    ("rifle_mag_in", 1.0, 5, lambda t: hold_rifle(-6.0 * math.sin(math.pi * t))),
    ("rifle_charge", 1.0, 5, lambda t: hold_rifle(4.0 * math.sin(2 * math.pi * t))),
    ("rifle_check", 1.0, 5, lambda t: hold_rifle(8.0 * math.sin(math.pi * t))),
    # The carry poses: the rifle going down to low-ready, held there, and coming back up to the
    # `rifle_idle` pose (the raise's last frame is the shouldered pose the bore is checked on).
    ("rifle_lower", 0.3, 5, lambda t: hold_rifle_lowered(LOW_READY_DEGREES * t)),
    ("rifle_lowready", 1.0, 3, lambda t: hold_rifle_lowered(LOW_READY_DEGREES)),
    ("rifle_raise", 0.3, 5, lambda t: hold_rifle_lowered(LOW_READY_DEGREES * (1.0 - t))),
    ("death", 1.2, 13, death),
)
# A jog and a run have both feet off the ground between strides.
AIRBORNE_OK = {"run", "rifle_walk", "rifle_jog_slow", "rifle_jog", "rifle_run"}
LOOPING = {"idle", "walk", "run", "crouch_idle", "crouch_walk", "prone_idle", "crawl", "rifle_idle",
           "rifle_walk", "rifle_jog_slow", "rifle_jog", "rifle_run"}


def bone_geometry(skip=()):
    """One primitive per material, each box skinned to its bone, in bind (model) space."""
    parts = {}
    for name, (centre, size, material) in {**BOXES, **FINGER_BOXES}.items():
        if name in skip:
            continue
        geo = parts.setdefault(material, Geometry())
        geo.box(add(rest_global(name), centre), size, joint=INDEX[name])
    return parts


def character(scene_name, skip=()):
    doc = Document(scene_name)
    root = doc.node(scene_name)
    joints = {}
    for name, parent, offset in BONES:
        joints[name] = doc.node(name, joints[parent] if parent else root, translation=offset)
    # Where a held weapon's grip sits: the hands keep the model's orientation, so a grip placed
    # here points its barrel +Z with its top +Y.
    doc.node("hold_r", joints["hand_r"])
    doc.node("hold_l", joints["hand_l"], translation=HOLD_L)
    materials = {m: doc.material(m, COLOURS[m]) for m in COLOURS}
    parts = bone_geometry(skip)
    mesh = doc.mesh(f"{scene_name}_body", [(geo, materials[m]) for m, geo in sorted(parts.items())], skinned=True)
    skin = doc.skin(scene_name, [joints[n] for n, _, _ in BONES],
                    [translation_matrix(scale(rest_global(n), -1.0)) for n, _, _ in BONES], joints["pelvis"])
    # A skinned mesh node sits at the scene root: glTF ignores its parents' transforms anyway.
    doc.json["nodes"].append({"name": f"{scene_name}_body", "mesh": mesh, "skin": skin})
    doc.json["scenes"][0]["nodes"].append(len(doc.json["nodes"]) - 1)
    for clip, duration, keys, fn in CLIPS:
        add_clip(doc, joints, clip, duration, keys, fn)
    return doc.glb()


def forward(pose):
    """Model-space (position, rotation) of every bone for a pose."""
    world = {}
    for name, parent, offset in BONES:
        local = pose.get(name, IDENTITY)
        if parent is None:
            world[name] = (add(offset, pose.get("root", (0.0, 0.0, 0.0))), local)
        else:
            ppos, prot = world[parent]
            world[name] = (add(ppos, quat_rotate(prot, offset)), quat_mul(prot, local))
    return world


def lowest_point(pose):
    """The lowest box corner in model space: below 0 means the body is in the floor."""
    world, low = forward(pose), float("inf")
    for name, (centre, size, _) in BOXES.items():
        pos, rot = world[name]
        for sx in (-0.5, 0.5):
            for sy in (-0.5, 0.5):
                for sz in (-0.5, 0.5):
                    corner = add(centre, (size[0] * sx, size[1] * sy, size[2] * sz))
                    low = min(low, add(pos, quat_rotate(rot, corner))[1])
    return low


def on_floor(pose):
    """Raises the pose so its lowest point rests on the floor (for falls, which have no planted foot)."""
    root = pose.get("root", (0.0, 0.0, 0.0))
    pose["root"] = (root[0], root[1] - lowest_point(pose), root[2])
    return pose


def add_clip(doc, joints, name, duration, keys, fn):
    times = [duration * i / (keys - 1) for i in range(keys)]
    looping = name in LOOPING
    poses = [fn(0.0 if (looping and i == keys - 1) else i / (keys - 1)) for i in range(keys)]
    # Each key rests on the floor, which gives walks their hip bob; a run may leave it, never sink.
    for pose in poses:
        if name not in AIRBORNE_OK or lowest_point(pose) < 0.0:
            on_floor(pose)
    animated = sorted({b for p in poses for b in p if b != "root"}, key=lambda b: INDEX[b])
    channels = []
    for bone in animated:
        values, prev = [], None
        for p in poses:
            q = p.get(bone, IDENTITY)
            if prev is not None and dot(q, prev) < 0:   # keep slerp on the short arc
                q = tuple(-x for x in q)
            values.append(q)
            prev = q
        channels.append((joints[bone], "rotation", times, values))
    if any("root" in p for p in poses):
        values = [add(OFFSET["pelvis"], p.get("root", (0.0, 0.0, 0.0))) for p in poses]
        channels.append((joints["pelvis"], "translation", times, values))
    doc.animation(name, channels)


def head():
    doc = Document("head")
    root = doc.node("head_part")
    doc.node("attach", root)
    skin_mat = doc.material("skin", COLOURS["skin"])
    geo = Geometry()
    centre, size, _ = BOXES["head"]
    geo.box(centre, size)
    n_centre, n_size, _ = BOXES["neck_01"]
    geo.box(add(n_centre, scale(OFFSET["head"], -1.0)), n_size)
    doc.node("head_mesh", root, mesh=doc.mesh("head", [(geo, skin_mat)]))
    return doc.glb()


def build():
    return {
        "mannequin.glb": character("mannequin"),
        "mannequin_fp.glb": character("mannequin_fp", skip=HEAD_PARTS),
        "head.glb": head(),
    }


def main():
    default = Path(__file__).resolve().parent.parent / "characters" / "mannequin"
    target = Path(sys.argv[1]) if len(sys.argv) > 1 else default
    target.mkdir(parents=True, exist_ok=True)
    for name, data in build().items():
        (target / name).write_bytes(data)


if __name__ == "__main__":
    main()
