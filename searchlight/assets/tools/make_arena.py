#!/usr/bin/env python3
"""Generates the FPS prototype's greybox levels (arena.glb, proving_ground.glb, parkour.glb,
scatter_field.glb, testing_cell.glb), the scatter piece scatter/grass_clump.glb, rifle shot (rifle_shot.wav) and leader-down callout (callout_leader_down.wav).

Standard library only. Output is deterministic, so rerunning the script leaves the
committed files unchanged unless the layout below changes.

    python3 -I make_arena.py [output-directory]

The output directory defaults to the directory above this script (searchlight/assets).

Units are metres, Y up, the player stands at the player spawn facing +Z.

Markers are empty, named glTF nodes that the game reads by name (see searchlight::arena):

    player_spawn      exactly one
    dummy_NN          training dummy, a floor point
    enemy_spawn_NN    where an enemy starts, a floor point
    waypoint_NN       a patrol point, a floor point
    cover_NN          a floor point an enemy can hide at; its extras say which way the
                      hiding geometry lies
    control_NN        a floor point a usable post stands on; its extras name the `action`
                      (`next_wave`, `save_checkpoint`, `return_to_checkpoint`, or `give` with an
                      `item` and a `count` of items)
    menu_camera_NN    a view the main menu shows behind itself, optional: the node's translation
                      is the eye and its rotation turns +Z to the view direction (roll is
                      ignored); the views show in number order
    mirror_NN         a flat mirror, optional: the node's translation is its centre, +Z its
                      normal (the side that reflects), +Y its up; the extras `width` and
                      `height` are its full size in metres
    water_NN          a flat water surface, optional, placed and sized as a mirror; the engine
                      draws it with the default water look

A cover point sits COVER_DEPTH behind the rear face of a COVER_HEIGHT block. A ray at body
height (BODY_HEIGHT above the floor) coming from the block's side is stopped by the block; a
ray at eye height (EYE_HEIGHT) clears it. Replacing arena.glb from Blender is fine as long as
the markers (and the extras on cover points) stay.
"""

import json
import math
import random
import struct
import sys
import wave
from pathlib import Path

# Heights in metres above the floor. The player's capsule is 2.3 m tall.
BODY_HEIGHT = 1.15
EYE_HEIGHT = 1.85
COVER_HEIGHT = 1.4
COVER_DEPTH = 0.8

HALF_SIZE = 20.0
WALL_HEIGHT = 4.0
WALL_THICKNESS = 1.0
FLOOR_THICKNESS = 1.0

PLAYER_SPAWN = (0.0, 0.0, -17.0)
DUMMIES = [(-9.0, 6.0), (-3.0, 12.0), (5.0, 9.0), (11.0, 14.0)]
ENEMY_SPAWNS = [(-14.0, 15.0), (14.0, 16.0), (0.0, 19.0)]
WAYPOINTS = [(-12.0, -10.0), (12.0, -10.0), (10.0, 4.0), (0.0, 8.0), (-10.0, 2.0)]

# Usable posts: (x, z, extras). The next-wave post is 1.5 m beside the player spawn: in reach at
# once, clear of the spawn's capsule. The three spawners (the equipment table: one rifle
# magazine, one box of ball rounds, one box of armor-piercing rounds) stand in a row 1.5 m
# apart on the other side of the spawn.
CONTROLS = [
    (1.5, -17.0, {"action": "next_wave"}),
    (-4.5, -17.0, {"action": "give", "item": "mag_rifle", "count": "1"}),
    (-3.0, -17.0, {"action": "give", "item": "round_rifle_ball", "count": "1"}),
    (-1.5, -17.0, {"action": "give", "item": "round_rifle_ap", "count": "1"}),
]

# Menu camera views: (x, z, yaw degrees, pitch degrees down). Each stands at EYE_HEIGHT and looks
# across the cover lanes from a different side.
MENU_CAMERAS = [
    (-18.0, -18.0, 40.0, 8.0),
    (18.0, -18.0, -40.0, 8.0),
    (18.0, 10.0, -110.0, 8.0),
]

# Cover blocks: (centre x, centre z, size x, size z, direction from the cover point to the
# block). The cover point is COVER_DEPTH behind the face opposite that direction.
COVER = [
    (-6.0, -4.0, 3.0, 0.8, (0, -1)),
    (6.0, -4.0, 3.0, 0.8, (0, -1)),
    (14.0, 2.0, 0.8, 3.0, (-1, 0)),
    (-14.0, 8.0, 0.8, 3.0, (1, 0)),
    (0.0, 16.0, 4.0, 0.8, (0, -1)),
]

# Full-height walls that break line of sight (the cover blocks are hip-high): (centre x,
# centre z, size x, size z). They carry no cover marker; an enemy hiding behind one would have
# no shot.
SCREENS = [
    (3.5, 12.0, 6.0, 0.5),
    (-8.0, 15.0, 0.5, 6.0),
]

# The test mirror: 1 cm in front of screen wall 1's -z face (z = 12.0 - 0.25), which faces the
# player spawn. The node turns 180 degrees about +Y so its +Z, the mirror's normal, faces -z.
MIRROR_POSITION = (3.5, 2.0, 11.74)
MIRROR_ROTATION = [0.0, 1.0, 0.0, 0.0]
MIRROR_EXTRAS = {"width": "5.0", "height": "3.0"}

# The test pool, clear of the lanes and the spawn: a raised rim round an inner area, a shelf
# along the inside of the rim and the arena floor as the deep bottom. The water surface lies
# at POOL_WATER_Y, so it is 0.15 m deep over the shelf and 0.9 m in the middle.
POOL_CENTRE = (-11.0, -15.0)
POOL_INNER = (6.0, 4.0)
POOL_RIM_HEIGHT = 1.0
POOL_RIM_THICKNESS = 0.3
# The shelf and the rim top are one walkable step apart (0.25 m, under the agent's climb), so
# together they form a ring POOL_SHELF_WIDTH + POOL_RIM_THICKNESS wide. At 1.3 m the navmesh
# keeps a sliver of it after eroding by the agent's radius and fails to build; at 1.1 m the
# ring erodes away.
POOL_SHELF_WIDTH = 0.8
POOL_SHELF_TOP = 0.75
POOL_WATER_Y = 0.9
# The node turns -90 degrees about +X so its +Z, the water's normal, points up and its +Y, the
# water's up, points along -Z.
WATER_POSITION = (POOL_CENTRE[0], POOL_WATER_Y, POOL_CENTRE[1])
WATER_ROTATION = [-math.sqrt(0.5), 0.0, 0.0, math.sqrt(0.5)]
WATER_EXTRAS = {"width": str(POOL_INNER[0]), "height": str(POOL_INNER[1])}

# (normal, u, v) with u x v = normal: corners (-u-v, +u-v, +u+v, -u+v) wind counter-clockwise
# seen from outside, as glTF front faces do.
FACES = [
    ((1, 0, 0), (0, 1, 0), (0, 0, 1)),
    ((-1, 0, 0), (0, 0, 1), (0, 1, 0)),
    ((0, 1, 0), (0, 0, 1), (1, 0, 0)),
    ((0, -1, 0), (1, 0, 0), (0, 0, 1)),
    ((0, 0, 1), (1, 0, 0), (0, 1, 0)),
    ((0, 0, -1), (0, 1, 0), (1, 0, 0)),
]

MATERIALS = {
    "floor": [0.55, 0.55, 0.57, 1.0],
    "wall": [0.4, 0.42, 0.46, 1.0],
    "cover": [0.5, 0.45, 0.35, 1.0],
}

# The proving ground adds the floor markings (distance strips, digits, drop area). The game
# draws meshes of material `mark` in a contrasting colour.
PROVING_MATERIALS = {**MATERIALS, "mark": [0.95, 0.9, 0.2, 1.0]}

# Proving ground, +Z downrange, firing line at z = 0 (the player spawn).
LANE_HALF_WIDTH = 15.0
LANE_Z_MIN = -15.0
LANE_Z_MAX = 215.0
LANE_WALL_HEIGHT = 2.0
DUMMY_DISTANCES = [25, 50, 100, 200]
COVER_HEIGHTS = [0.6, 1.0, 1.4]
COVER_X = [4.0, 8.0, 12.0]
COVER_Z = 2.0
COVER_WIDTH = 2.0
COVER_DEPTH_Z = 1.0
PLATFORM_HEIGHT = 3.0
PLATFORM_X = (-15.0, -5.0)
PLATFORM_Z = (-15.0, -9.0)
STAIR_RISE = 0.2
STAIR_RUN = 0.3
STAIR_Z = (-15.0, -13.0)
SLOPE_DEGREES = 30.0
SLOPE_Z = (-12.0, -10.0)
DROP_AREA_X = (-14.0, -6.0)
DROP_AREA_Z = (-8.0, -3.0)
MARK_HEIGHT = 0.01
STRIP_DEPTH = 0.5
# A slab with its underside 1.2 m up: a crouched player fits under it, a standing one does not.
OVERHANG_X = (-14.0, -8.0)
OVERHANG_Z = (5.0, 9.0)
OVERHANG_UNDERSIDE = 1.2
OVERHANG_TOP = 1.5
# A slab with its underside 0.6 m up: a prone player crawls under it, a crouched one does not.
CRAWL_GAP_X = (-6.0, -1.0)
CRAWL_GAP_Z = (5.0, 9.0)
CRAWL_GAP_UNDERSIDE = 0.6
CRAWL_GAP_TOP = 0.9

# Seven-segment digits laid flat on the floor, readable from the firing line.
DIGIT_WIDTH = 1.2
DIGIT_HEIGHT = 2.4
DIGIT_STROKE = 0.25
DIGIT_GAP = 0.4
DIGIT_STRIP_GAP = 0.5
SEGMENTS = {
    "0": "abcdef", "1": "bc", "2": "abdeg", "3": "abcdg", "4": "bcfg",
    "5": "acdfg", "6": "acdefg", "7": "abc", "8": "abcdefg", "9": "abcdfg",
}


def box(centre, half):
    """Positions, normals and triangle indices of a closed box."""
    positions, normals, indices = [], [], []
    for normal, u, v in FACES:
        first = len(positions)
        face = [centre[i] + normal[i] * half[i] for i in range(3)]
        du = [u[i] * half[i] for i in range(3)]
        dv = [v[i] * half[i] for i in range(3)]
        for su, sv in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
            positions.append(tuple(face[i] + su * du[i] + sv * dv[i] for i in range(3)))
            normals.append(normal)
        indices += [first, first + 1, first + 2, first, first + 2, first + 3]
    return positions, normals, indices


def solids():
    """Every solid as (name, material, centre, half extents)."""
    out = [
        (
            "floor",
            "floor",
            (0.0, -FLOOR_THICKNESS / 2, 0.0),
            (HALF_SIZE + WALL_THICKNESS, FLOOR_THICKNESS / 2, HALF_SIZE + WALL_THICKNESS),
        )
    ]
    wall_centre = HALF_SIZE + WALL_THICKNESS / 2
    wall_long = HALF_SIZE + WALL_THICKNESS
    wall_half_y = WALL_HEIGHT / 2
    thin = WALL_THICKNESS / 2
    for name, sign, along_x in (("east", 1, True), ("west", -1, True),
                                ("north", 1, False), ("south", -1, False)):
        side = sign * wall_centre
        if along_x:
            centre, half = (side, wall_half_y, 0.0), (thin, wall_half_y, wall_long)
        else:
            centre, half = (0.0, wall_half_y, side), (wall_long, wall_half_y, thin)
        out.append((f"wall_{name}", "wall", centre, half))
    for index, (x, z, size_x, size_z, _) in enumerate(COVER, start=1):
        out.append(
            (f"crate_{index:02d}", "cover", (x, COVER_HEIGHT / 2, z),
             (size_x / 2, COVER_HEIGHT / 2, size_z / 2))
        )
    for index, (x, z, size_x, size_z) in enumerate(SCREENS, start=1):
        out.append(
            (f"screen_{index:02d}", "wall", (x, WALL_HEIGHT / 2, z),
             (size_x / 2, WALL_HEIGHT / 2, size_z / 2))
        )
    out.extend(pool_solids())
    return out


def pool_solids():
    """The test pool's rim walls and shelves, as `solids()` entries.

    The rim stands on the arena floor around the inner area; the shelf runs along the inside of
    the rim, so the water over it is POOL_WATER_Y - POOL_SHELF_TOP deep and over the bare
    floor in the middle POOL_WATER_Y deep.
    """
    cx, cz = POOL_CENTRE
    half_x, half_z = POOL_INNER[0] / 2, POOL_INNER[1] / 2
    rim_half = POOL_RIM_THICKNESS / 2
    rim_y = POOL_RIM_HEIGHT / 2
    shelf_y = POOL_SHELF_TOP / 2
    shelf_half = POOL_SHELF_WIDTH / 2
    rims = [
        # The long sides run the full outer width, so they close the corners.
        ((cx, rim_y, cz - half_z - rim_half), (half_x + POOL_RIM_THICKNESS, rim_y, rim_half)),
        ((cx, rim_y, cz + half_z + rim_half), (half_x + POOL_RIM_THICKNESS, rim_y, rim_half)),
        ((cx - half_x - rim_half, rim_y, cz), (rim_half, rim_y, half_z)),
        ((cx + half_x + rim_half, rim_y, cz), (rim_half, rim_y, half_z)),
    ]
    shelves = [
        # The short sides take the full inner depth; the long sides fit between them.
        ((cx - half_x + shelf_half, shelf_y, cz), (shelf_half, shelf_y, half_z)),
        ((cx + half_x - shelf_half, shelf_y, cz), (shelf_half, shelf_y, half_z)),
        ((cx, shelf_y, cz - half_z + shelf_half),
         (half_x - POOL_SHELF_WIDTH, shelf_y, shelf_half)),
        ((cx, shelf_y, cz + half_z - shelf_half),
         (half_x - POOL_SHELF_WIDTH, shelf_y, shelf_half)),
    ]
    out = []
    for prefix, parts in (("pool_rim", rims), ("pool_shelf", shelves)):
        for index, (centre, half) in enumerate(parts, start=1):
            out.append((f"{prefix}_{index:02d}", "wall", centre, half))
    return out


def cover_point(block):
    """The floor point COVER_DEPTH behind the face of `block` away from its direction."""
    x, z, size_x, size_z, (dx, dz) = block
    return (
        x - dx * (size_x / 2 + COVER_DEPTH),
        z - dz * (size_z / 2 + COVER_DEPTH),
    )


def direction_name(direction):
    return {(1, 0): "+x", (-1, 0): "-x", (0, 1): "+z", (0, -1): "-z"}[direction]


def markers():
    """Every marker as (name, translation, extras or None)."""
    out = [("player_spawn", PLAYER_SPAWN, None)]
    for kind, points in (("dummy", DUMMIES), ("enemy_spawn", ENEMY_SPAWNS),
                         ("waypoint", WAYPOINTS)):
        for index, (x, z) in enumerate(points, start=1):
            out.append((f"{kind}_{index:02d}", (x, 0.0, z), None))
    for index, block in enumerate(COVER, start=1):
        x, z = cover_point(block)
        out.append((f"cover_{index:02d}", (x, 0.0, z),
                    {"shielded_from": direction_name(block[4])}))
    for index, (x, z, extras) in enumerate(CONTROLS, start=1):
        out.append((f"control_{index:02d}", (x, 0.0, z), extras))
    for index, (x, z, yaw, pitch) in enumerate(MENU_CAMERAS, start=1):
        out.append((f"menu_camera_{index:02d}", (x, EYE_HEIGHT, z), None,
                    look_rotation(yaw, pitch)))
    out.append(("mirror_01", MIRROR_POSITION, MIRROR_EXTRAS, MIRROR_ROTATION))
    out.append(("water_01", WATER_POSITION, WATER_EXTRAS, WATER_ROTATION))
    return out


def look_rotation(yaw_degrees, pitch_degrees):
    """The quaternion (x, y, z, w) that tips +Z down by the pitch, then turns it about Y."""
    half_yaw = math.radians(yaw_degrees) / 2
    half_pitch = math.radians(pitch_degrees) / 2
    sy, cy = math.sin(half_yaw), math.cos(half_yaw)
    sx, cx = math.sin(half_pitch), math.cos(half_pitch)
    return [cy * sx, sy * cx, -sy * sx, cy * cx]


def prism(profile, z_min, z_max):
    """A convex profile in the XY plane (counter-clockwise) extruded along Z."""
    positions, normals, indices = [], [], []

    def face(corners, normal):
        first = len(positions)
        positions.extend(corners)
        normals.extend([normal] * len(corners))
        for i in range(1, len(corners) - 1):
            indices.extend([first, first + i, first + i + 1])

    face([(x, y, z_max) for x, y in profile], (0, 0, 1))
    face([(x, y, z_min) for x, y in reversed(profile)], (0, 0, -1))
    for i, (px, py) in enumerate(profile):
        qx, qy = profile[(i + 1) % len(profile)]
        length = math.hypot(qx - px, qy - py)
        normal = ((qy - py) / length, -(qx - px) / length, 0.0)
        face([(px, py, z_min), (qx, qy, z_min), (qx, qy, z_max), (px, py, z_max)], normal)
    return positions, normals, indices


def block(name, material, x_range, y_range, z_range):
    """A box solid spanning the given (min, max) ranges."""
    centre = tuple((lo + hi) / 2 for lo, hi in (x_range, y_range, z_range))
    half = tuple((hi - lo) / 2 for lo, hi in (x_range, y_range, z_range))
    return (name, material, box(centre, half))


def digit_slabs(name, digit, centre_x, far_z, scale=1.0, material="mark"):
    """The slabs of one digit, `scale` times the standard size; screen right is world -X,
    screen up is world +Z."""
    w, h, s = DIGIT_WIDTH * scale, DIGIT_HEIGHT * scale, DIGIT_STROKE * scale
    upper = (h / 2 + s / 2, h - s)
    lower = (s, h / 2 - s / 2)
    # segment: (u range, v range)
    layout = {
        "a": ((-w / 2, w / 2), (h - s, h)),
        "g": ((-w / 2, w / 2), (h / 2 - s / 2, h / 2 + s / 2)),
        "d": ((-w / 2, w / 2), (0.0, s)),
        "f": ((-w / 2, -w / 2 + s), upper),
        "b": ((w / 2 - s, w / 2), upper),
        "e": ((-w / 2, -w / 2 + s), lower),
        "c": ((w / 2 - s, w / 2), lower),
    }
    z0 = far_z - h
    out = []
    for segment in SEGMENTS[digit]:
        (u0, u1), (v0, v1) = layout[segment]
        out.append(block(f"{name}_{segment}", material,
                         (centre_x - u1, centre_x - u0), (0.0, MARK_HEIGHT),
                         (z0 + v0, z0 + v1)))
    return out


def label_slabs(name, text, centre_x, far_z, scale=1.0, material="mark"):
    """`text` in block digits `scale` times the standard size, centred on `centre_x`, its far
    edge at `far_z`."""
    digit_width = DIGIT_WIDTH * scale
    gap = DIGIT_GAP * scale
    total = len(text) * digit_width + (len(text) - 1) * gap
    out = []
    for index, digit in enumerate(text):
        screen_x = -total / 2 + digit_width / 2 + index * (digit_width + gap)
        out.extend(digit_slabs(f"{name}_{index}", digit, centre_x - screen_x, far_z,
                               scale, material))
    return out


def number_slabs(distance):
    """The distance written in digits, centred on x = 0, just short of its strip."""
    far_z = distance - STRIP_DEPTH / 2 - DIGIT_STRIP_GAP
    return label_slabs(f"mark_{distance}", str(distance), 0.0, far_z)


def proving_ground_solids():
    """Every solid of the proving ground as (name, material, geometry)."""
    half = LANE_HALF_WIDTH
    out = [
        block("floor", "floor", (-half - 1, half + 1), (-FLOOR_THICKNESS, 0.0),
              (LANE_Z_MIN - 1, LANE_Z_MAX + 1)),
        block("wall_east", "wall", (half, half + 1), (0.0, LANE_WALL_HEIGHT),
              (LANE_Z_MIN - 1, LANE_Z_MAX + 1)),
        block("wall_west", "wall", (-half - 1, -half), (0.0, LANE_WALL_HEIGHT),
              (LANE_Z_MIN - 1, LANE_Z_MAX + 1)),
        block("wall_north", "wall", (-half, half), (0.0, LANE_WALL_HEIGHT),
              (LANE_Z_MAX, LANE_Z_MAX + 1)),
        block("wall_south", "wall", (-half, half), (0.0, LANE_WALL_HEIGHT),
              (LANE_Z_MIN - 1, LANE_Z_MIN)),
    ]
    for height, x in zip(COVER_HEIGHTS, COVER_X):
        out.append(block(f"block_{height:.1f}".replace(".", "_"), "cover",
                         (x - COVER_WIDTH / 2, x + COVER_WIDTH / 2), (0.0, height),
                         (COVER_Z - COVER_DEPTH_Z / 2, COVER_Z + COVER_DEPTH_Z / 2)))
    out.append(block("platform", "cover", PLATFORM_X, (0.0, PLATFORM_HEIGHT), PLATFORM_Z))
    steps = round(PLATFORM_HEIGHT / STAIR_RISE)
    for step in range(1, steps):
        x_far = PLATFORM_X[1] + (steps - step) * STAIR_RUN
        out.append(block(f"stair_{step:02d}", "cover", (x_far - STAIR_RUN, x_far),
                         (0.0, step * STAIR_RISE), STAIR_Z))
    run = PLATFORM_HEIGHT / math.tan(math.radians(SLOPE_DEGREES))
    x_top = PLATFORM_X[1]
    profile = [(x_top, 0.0), (x_top + run, 0.0), (x_top, PLATFORM_HEIGHT)]
    out.append(("slope", "cover", prism(profile, *SLOPE_Z)))
    out.append(block("drop_area", "mark", DROP_AREA_X, (0.0, MARK_HEIGHT), DROP_AREA_Z))
    out.append(block("overhang", "cover", OVERHANG_X, (OVERHANG_UNDERSIDE, OVERHANG_TOP),
                     OVERHANG_Z))
    out.append(block("crawl_gap", "cover", CRAWL_GAP_X, (CRAWL_GAP_UNDERSIDE, CRAWL_GAP_TOP),
                     CRAWL_GAP_Z))
    for distance in DUMMY_DISTANCES:
        out.append(block(f"strip_{distance}", "mark", (-half, half), (0.0, MARK_HEIGHT),
                         (distance - STRIP_DEPTH / 2, distance + STRIP_DEPTH / 2)))
        out.extend(number_slabs(distance))
    return out


# The armoury: one take-post per item, behind the firing line on the east half. One row per kind,
# rows ARMOURY_ROW_PITCH apart from z = ARMOURY_FIRST_Z going south, posts ARMOURY_POST_PITCH
# apart from x = ARMOURY_FIRST_X going east. Listed by hand: a test fails when the item
# catalogue defines an item with no post.
ARMOURY_FIRST_X = 4.0
ARMOURY_FIRST_Z = -4.0
ARMOURY_POST_PITCH = 1.0
ARMOURY_ROW_PITCH = 2.0
ARMOURY = [
    ("weapons", "rifle"),
    ("weapons", "pistol"),
    ("weapons", "smg"),
    ("magazines", "mag_rifle"),
    ("magazines", "mag_pistol"),
    ("magazines", "mag_smg"),
    ("ammo", "round_rifle_ball"),
    ("ammo", "round_rifle_ap"),
    ("ammo", "round_pistol_ball"),
    ("gear", "rig_chest"),
    ("gear", "rig_assault"),
    ("gear", "backpack_small"),
    ("gear", "backpack_large"),
    ("gear", "backpack_frame"),
    ("supplies", "bandage"),
    ("supplies", "crowbar"),
]


def armoury_posts():
    """The armoury's posts as (x, z, extras), the rows in the order ARMOURY first names them."""
    rows = list(dict.fromkeys(row for row, _ in ARMOURY))
    taken = {row: 0 for row in rows}
    out = []
    for row, item in ARMOURY:
        x = ARMOURY_FIRST_X + taken[row] * ARMOURY_POST_PITCH
        z = ARMOURY_FIRST_Z - rows.index(row) * ARMOURY_ROW_PITCH
        taken[row] += 1
        out.append((x, z, {"action": "give", "item": item, "count": "1"}))
    return out


def proving_ground_markers():
    """The proving ground's markers: no enemy spawns, waypoints or covers."""
    out = [("player_spawn", (0.0, 0.0, 0.0), None)]
    for index, distance in enumerate(DUMMY_DISTANCES, start=1):
        out.append((f"dummy_{index:02d}", (0.0, 0.0, float(distance)), None))
    for index, (x, z, extras) in enumerate(armoury_posts(), start=1):
        out.append((f"control_{index:02d}", (x, 0.0, z), extras))
    return out


# Parkour level, +Z the direction of travel. Everything stands on y = 0 floors.
# Gap ladder: one 2 m lane per width, side by side along X, each a run-up platform, a gap of
# the lane's width over a pit, and a landing platform. The widths are labelled in decimetres.
# (width in metres, clears): `clears` is the smallest movement that clears the gap: `stand` (a
# jump from standing), `run` (a jump out of a run-up at walking speed) or `none`. Set from what
# the headless jump tests measure with the shipped movement tuning; regenerate these when that
# tuning changes.
GAPS = [
    (0.5, "stand"),
    (1.0, "run"),
    (1.5, "run"),
    (2.0, "run"),
    (2.5, "run"),
    (3.0, "run"),
    (3.5, "run"),
    (4.0, "run"),
    (4.5, "run"),
    (5.0, "none"),
]
LANE_WIDTH = 2.0
RUN_UP_LENGTH = 6.0
LANDING_LENGTH = 6.0
PIT_DEPTH = 2.0
APRON_Z = (-12.0, -RUN_UP_LENGTH)
WALKWAY_X = (10.0, 15.0)
LABEL_SCALE = 0.4
LADDER_LABEL_FAR_Z = -1.2

# Course: one 3 m lane per piece, past the ladder. Each piece starts at COURSE_FOOT_Z, with a
# marker at its foot, and rises to a top platform COURSE_TOP_DEPTH deep.
# (kind, value, passable): steps and ledges in metres, slopes in degrees. `passable` is
# `walk`, `jump` or `none`, set from what the headless climb tests measure.
COURSE = [
    ("step", 0.3, "walk"),
    ("step", 0.5, "walk"),
    ("step", 0.6, "jump"),
    ("ledge", 1.0, "jump"),
    ("ledge", 1.2, "jump"),
    ("ledge", 1.4, "jump"),
    ("slope", 30.0, "walk"),
    ("slope", 45.0, "walk"),
    ("slope", 50.0, "jump"),
]
COURSE_LANE_WIDTH = 3.0
COURSE_FLOOR_Z = (11.0, 20.0)
COURSE_FOOT_Z = 20.0
COURSE_TOP_DEPTH = 6.0
RAMP_HEIGHT = 2.0
COURSE_HALF_WIDTH = 15.0
PARKOUR_SPAWN = (0.0, 0.0, -9.0)

PARKOUR_MATERIALS = {**PROVING_MATERIALS, "mark_run": [0.3, 0.85, 0.35, 1.0]}


# The ladder bay west of the course, its floor flush with the course floor. Each tower stands
# against the bay's far wall with a ladder on its -Z face. A ladder marker stands on the floor at
# the foot of the rungs and its +Z faces the climber, so it is turned half a round about Y.
BAY_X = (-32.0, -15.0)
BAY_Z = (11.0, 27.0)
LADDER_FACE_Z = 22.0
LADDER_DEPTH = 5.0
TOWER_WIDTH = 4.0
# (centre x, height, whether a crate stands on the platform where the climber would step).
LADDERS = [
    (-28.0, 4.0, False),
    (-20.0, 2.5, True),
]
LADDER_FACING = [0.0, 1.0, 0.0, 0.0]
RUNG_SPACING = 0.3
RUNG_DEPTH = 0.08
RUNG_THICKNESS = 0.04
RUNG_WIDTH = 0.6
PARAPET_HEIGHT = 1.2
PARAPET_THICKNESS = 0.2
CRATE_SIZE = 2.0
CRATE_HEIGHT = 1.0


def lane_centre(index, count, width):
    return (index - (count - 1) / 2) * width


def ladder_solids():
    """The bay's floor, and for each of LADDERS a tower, its rungs and maybe a crate on top."""
    out = [block("bay_floor", "floor", BAY_X, (-FLOOR_THICKNESS, 0.0), BAY_Z)]
    for index, (centre, height, blocked) in enumerate(LADDERS, start=1):
        half = TOWER_WIDTH / 2
        out.append(block(f"tower_{index:02d}", "wall", (centre - half, centre + half),
                         (0.0, height), (LADDER_FACE_Z, LADDER_FACE_Z + LADDER_DEPTH)))
        # A low wall along the platform's far edge, so a climber who keeps walking stops on it.
        out.append(block(f"parapet_{index:02d}", "wall", (centre - half, centre + half),
                         (height, height + PARAPET_HEIGHT),
                         (LADDER_FACE_Z + LADDER_DEPTH - PARAPET_THICKNESS,
                          LADDER_FACE_Z + LADDER_DEPTH)))
        rung = 1
        while rung * RUNG_SPACING < height:
            y = rung * RUNG_SPACING
            out.append(block(f"rung_{index:02d}_{rung:02d}", "cover",
                             (centre - RUNG_WIDTH / 2, centre + RUNG_WIDTH / 2),
                             (y - RUNG_THICKNESS / 2, y + RUNG_THICKNESS / 2),
                             (LADDER_FACE_Z - RUNG_DEPTH, LADDER_FACE_Z)))
            rung += 1
        if blocked:
            out.append(block(f"crate_{index:02d}", "cover",
                             (centre - CRATE_SIZE / 2, centre + CRATE_SIZE / 2),
                             (height, height + CRATE_HEIGHT),
                             (LADDER_FACE_Z, LADDER_FACE_Z + CRATE_SIZE)))
    return out


def ladder_markers():
    """A `ladder_NN` at the foot of each ladder, with its height in metres."""
    return [
        (f"ladder_{index:02d}", (centre, 0.0, LADDER_FACE_Z), {"height": height},
         LADDER_FACING)
        for index, (centre, height, _) in enumerate(LADDERS, start=1)
    ]


def ramp(name, material, x_range, height, run, z_start):
    """A wedge rising from y = 0 at `z_start` to `height` at `z_start + run`, across x_range."""
    profile = [(z_start, 0.0), (z_start + run, 0.0), (z_start + run, height)]
    positions, normals, indices = prism(profile, *x_range)
    # The profile's X is world Z and its extrusion is world X: a reflection, so the
    # triangles are reversed to stay counter-clockwise from outside.
    positions = [(pz, py, px) for px, py, pz in positions]
    normals = [(nz, ny, nx) for nx, ny, nz in normals]
    flipped = []
    for i in range(0, len(indices), 3):
        a, b, c = indices[i:i + 3]
        flipped += [a, c, b]
    return (name, material, (positions, normals, flipped))


def parkour_solids():
    """Every solid of the parkour level as (name, material, geometry)."""
    ladder_half = len(GAPS) * LANE_WIDTH / 2
    out = [
        block("apron", "floor", (-ladder_half, ladder_half), (-FLOOR_THICKNESS, 0.0), APRON_Z),
        block("walkway", "floor", WALKWAY_X, (-FLOOR_THICKNESS, 0.0),
              (APRON_Z[0], COURSE_FLOOR_Z[0])),
        block("course_floor", "floor", (-COURSE_HALF_WIDTH, COURSE_HALF_WIDTH),
              (-FLOOR_THICKNESS, 0.0), COURSE_FLOOR_Z),
    ]
    for index, (width, clears) in enumerate(GAPS):
        centre = lane_centre(index, len(GAPS), LANE_WIDTH)
        lane = (centre - LANE_WIDTH / 2, centre + LANE_WIDTH / 2)
        number = index + 1
        out.append(block(f"pit_{number:02d}", "wall",
                         lane, (-PIT_DEPTH - FLOOR_THICKNESS, -PIT_DEPTH),
                         (-RUN_UP_LENGTH, width + LANDING_LENGTH)))
        out.append(block(f"runup_{number:02d}", "floor", lane, (-PIT_DEPTH, 0.0),
                         (-RUN_UP_LENGTH, 0.0)))
        out.append(block(f"landing_{number:02d}", "floor", lane, (-PIT_DEPTH, 0.0),
                         (width, width + LANDING_LENGTH)))
        decimetres = str(round(width * 10))
        # Raised digits across a lane stop a capsule, so the clears colour is in the digits,
        # which are sparse, not in a strip.
        colour = "mark_run" if clears == "run" else "mark"
        out.extend(label_slabs(f"label_{number:02d}", decimetres, centre,
                               LADDER_LABEL_FAR_Z, LABEL_SCALE, colour))
    for index, (kind, value, _) in enumerate(COURSE):
        centre = lane_centre(index, len(COURSE), COURSE_LANE_WIDTH)
        lane = (centre - COURSE_LANE_WIDTH / 2, centre + COURSE_LANE_WIDTH / 2)
        number = index + 1
        if kind == "slope":
            run = RAMP_HEIGHT / math.tan(math.radians(value))
            out.append(ramp(f"piece_{number:02d}", "cover", lane, RAMP_HEIGHT, run,
                            COURSE_FOOT_Z))
            out.append(block(f"top_{number:02d}", "cover", lane, (0.0, RAMP_HEIGHT),
                             (COURSE_FOOT_Z + run, COURSE_FOOT_Z + run + COURSE_TOP_DEPTH)))
            text = str(round(value))
        else:
            out.append(block(f"piece_{number:02d}", "cover", lane, (0.0, value),
                             (COURSE_FOOT_Z, COURSE_FOOT_Z + COURSE_TOP_DEPTH)))
            text = str(round(value * 100))
        out.extend(label_slabs(f"course_label_{number:02d}", text, centre,
                               COURSE_FOOT_Z - 1.0, LABEL_SCALE))
    out.extend(ladder_solids())
    return out


def parkour_markers():
    """The parkour level's markers: a spawn, a `gap_NN` at each take-off edge and a
    `course_NN` at the foot of each piece, all on their floors and facing +Z, and a `ladder_NN`
    at the foot of each ladder."""
    out = [("player_spawn", PARKOUR_SPAWN, None)]
    for index, (width, clears) in enumerate(GAPS, start=1):
        centre = lane_centre(index - 1, len(GAPS), LANE_WIDTH)
        out.append((f"gap_{index:02d}", (centre, 0.0, 0.0),
                    {"width": width, "clears": clears}))
    for index, (kind, value, passable) in enumerate(COURSE, start=1):
        centre = lane_centre(index - 1, len(COURSE), COURSE_LANE_WIDTH)
        out.append((f"course_{index:02d}", (centre, 0.0, COURSE_FOOT_Z),
                    {"kind": kind, "value": value, "passable": passable}))
    out.extend(ladder_markers())
    return out


# The scatter fixture: a flat grass field crossed by a stone path along Z, the player at one
# corner on the ground. The grass is the only surface the `grass` scatter rule matches.
SCATTER_HALF_SIZE = 80.0
SCATTER_PATH_HALF_WIDTH = 2.0
SCATTER_SPAWN = (-SCATTER_HALF_SIZE + 2.0, 0.0, -SCATTER_HALF_SIZE + 2.0)
SCATTER_MATERIALS = {
    "grass": [0.25, 0.45, 0.18, 1.0],
    "stone": [0.5, 0.5, 0.52, 1.0],
}

# The grass clump piece: BLADE_COUNT blades of BLADE_TRIANGLES each, drawn from both sides, so
# 300 triangles. Every blade stays within CLUMP_RADIUS of the clump's centre.
BLADE_COUNT = 30
BLADE_RINGS = [(0.0, 0.04), (1.0 / 3.0, 0.03), (2.0 / 3.0, 0.018)]
CLUMP_RADIUS = 0.3
BLADE_HEIGHT = (0.35, 0.6)
BLADE_LEAN = 0.15
CLUMP_MATERIALS = {"blade": [0.3, 0.55, 0.2, 1.0]}


def flat_quad(x_range, z_range, y):
    """An upward-facing rectangle at height `y`, counter-clockwise seen from above."""
    (x0, x1), (z0, z1) = x_range, z_range
    positions = [(x0, y, z0), (x0, y, z1), (x1, y, z1), (x1, y, z0)]
    return positions, [(0, 1, 0)] * 4, [0, 1, 2, 0, 2, 3]


def scatter_field_solids():
    """The scatter fixture's surfaces as (name, material, geometry): a grass field either side
    of a stone path, all at y = 0."""
    edge = SCATTER_HALF_SIZE
    path = SCATTER_PATH_HALF_WIDTH
    return [
        ("grass_west", "grass", flat_quad((-edge, -path), (-edge, edge), 0.0)),
        ("path", "stone", flat_quad((-path, path), (-edge, edge), 0.0)),
        ("grass_east", "grass", flat_quad((path, edge), (-edge, edge), 0.0)),
    ]


def scatter_field_markers():
    return [("player_spawn", SCATTER_SPAWN, None)]


def grass_clump():
    """One clump of blades around the origin as geometry: each blade is three rings tapering to
    a tip, leaning outward, with both faces."""
    rng = random.Random(11)
    positions, normals, indices = [], [], []
    for _ in range(BLADE_COUNT):
        angle = rng.uniform(0.0, 2.0 * math.pi)
        radius = CLUMP_RADIUS * math.sqrt(rng.random())
        base_x, base_z = radius * math.cos(angle), radius * math.sin(angle)
        facing = rng.uniform(0.0, 2.0 * math.pi)
        lean_x, lean_z = math.cos(facing), math.sin(facing)
        side_x, side_z = -lean_z, lean_x
        height = rng.uniform(*BLADE_HEIGHT)
        lean = rng.uniform(0.3, 1.0) * BLADE_LEAN
        first = len(positions)
        for t, half_width in BLADE_RINGS:
            along = lean * t * t
            centre_x, centre_z = base_x + lean_x * along, base_z + lean_z * along
            positions.append((centre_x - side_x * half_width, t * height,
                              centre_z - side_z * half_width))
            positions.append((centre_x + side_x * half_width, t * height,
                              centre_z + side_z * half_width))
        positions.append((base_x + lean_x * lean, height, base_z + lean_z * lean))
        normals += [(0, 1, 0)] * 7
        triangles = [(0, 1, 3), (0, 3, 2), (2, 3, 5), (2, 5, 4), (4, 5, 6)]
        for a, b, c in triangles:
            indices += [first + a, first + b, first + c]
        for a, b, c in triangles:
            indices += [first + a, first + c, first + b]
    return positions, normals, indices


# The testing cell: a 20 m square room open above, the player at the south wall, a 2 m platform
# at the north wall with a ramp up to it. Two posts by the spawn save and return a checkpoint;
# a third save post stands on the platform beside the ramp's top, since a post is used from
# within 2 m.
CELL_HALF_SIZE = 10.0
CELL_SPAWN = (0.0, 0.0, -8.0)
CELL_PLATFORM_HEIGHT = 2.0
CELL_PLATFORM_Z = (6.0, 10.0)
CELL_RAMP_X = (-2.0, 2.0)
CELL_RAMP_RUN = 4.0
CELL_POSTS = [
    ((-1.5, 0.0, -6.0), "save_checkpoint"),
    ((1.5, 0.0, -6.0), "return_to_checkpoint"),
    ((3.0, CELL_PLATFORM_HEIGHT, 7.0), "save_checkpoint"),
]


def testing_cell_solids():
    """The testing cell's solids as (name, material, geometry): floor, four walls, the
    platform and its ramp."""
    half = CELL_HALF_SIZE
    outer = half + WALL_THICKNESS
    return [
        block("floor", "floor", (-half, half), (-FLOOR_THICKNESS, 0.0), (-half, half)),
        block("wall_west", "wall", (-outer, -half), (0.0, WALL_HEIGHT), (-outer, outer)),
        block("wall_east", "wall", (half, outer), (0.0, WALL_HEIGHT), (-outer, outer)),
        block("wall_south", "wall", (-half, half), (0.0, WALL_HEIGHT), (-outer, -half)),
        block("wall_north", "wall", (-half, half), (0.0, WALL_HEIGHT), (half, outer)),
        block("platform", "cover", (-half, half), (0.0, CELL_PLATFORM_HEIGHT), CELL_PLATFORM_Z),
        ramp("ramp", "cover", CELL_RAMP_X, CELL_PLATFORM_HEIGHT, CELL_RAMP_RUN,
             CELL_PLATFORM_Z[0] - CELL_RAMP_RUN),
    ]


def testing_cell_markers():
    """The testing cell's markers: a spawn and its `control_NN` posts; no enemy spawns."""
    out = [("player_spawn", CELL_SPAWN, None)]
    for index, (position, action) in enumerate(CELL_POSTS, start=1):
        out.append((f"control_{index:02d}", position, {"action": action}))
    return out


def build_glb(solid_list, marker_list, materials):
    """A glb of `solid_list` ((name, material, geometry)) and `marker_list`."""
    document = {
        "asset": {"version": "2.0", "generator": "searchlight/assets/tools/make_arena.py"},
        "scene": 0,
        "scenes": [{"nodes": []}],
        "nodes": [],
        "meshes": [],
        "materials": [
            {"name": name, "pbrMetallicRoughness": {"baseColorFactor": colour,
                                                    "metallicFactor": 0.0,
                                                    "roughnessFactor": 1.0}}
            for name, colour in materials.items()
        ],
        "accessors": [],
        "bufferViews": [],
        "buffers": [],
    }
    material_index = {name: i for i, name in enumerate(materials)}
    blob = bytearray()

    def add_view(data, target):
        document["bufferViews"].append(
            {"buffer": 0, "byteOffset": len(blob), "byteLength": len(data), "target": target}
        )
        blob.extend(data)
        while len(blob) % 4:
            blob.append(0)
        return len(document["bufferViews"]) - 1

    def add_accessor(view, component, count, kind, bounds=None):
        accessor = {"bufferView": view, "componentType": component, "count": count,
                    "type": kind}
        if bounds:
            accessor["min"], accessor["max"] = bounds
        document["accessors"].append(accessor)
        return len(document["accessors"]) - 1

    for name, material, (positions, normals, indices) in solid_list:
        flat = [c for p in positions for c in p]
        bounds = ([min(p[i] for p in positions) for i in range(3)],
                  [max(p[i] for p in positions) for i in range(3)])
        position_view = add_view(struct.pack(f"<{len(flat)}f", *flat), 34962)
        normal_view = add_view(
            struct.pack(f"<{len(flat)}f", *[c for n in normals for c in n]), 34962)
        index_view = add_view(struct.pack(f"<{len(indices)}H", *indices), 34963)
        document["meshes"].append({
            "name": name,
            "primitives": [{
                "attributes": {
                    "POSITION": add_accessor(position_view, 5126, len(positions), "VEC3", bounds),
                    "NORMAL": add_accessor(normal_view, 5126, len(normals), "VEC3"),
                },
                "indices": add_accessor(index_view, 5123, len(indices), "SCALAR"),
                "material": material_index[material],
            }],
        })
        document["nodes"].append({"name": f"{name}_node", "mesh": len(document["meshes"]) - 1})

    for name, translation, extras, *rotation in marker_list:
        node = {"name": name, "translation": list(translation)}
        if rotation:
            node["rotation"] = rotation[0]
        if extras:
            node["extras"] = extras
        document["nodes"].append(node)

    document["scenes"][0]["nodes"] = list(range(len(document["nodes"])))
    document["buffers"].append({"byteLength": len(blob)})

    json_chunk = json.dumps(document, separators=(",", ":")).encode()
    json_chunk += b" " * (-len(json_chunk) % 4)
    total = 12 + 8 + len(json_chunk) + 8 + len(blob)
    return b"".join([
        struct.pack("<4sII", b"glTF", 2, total),
        struct.pack("<I4s", len(json_chunk), b"JSON"), json_chunk,
        struct.pack("<I4s", len(blob), b"BIN\0"), bytes(blob),
    ])


def build_shot(path):
    """A short gunshot: a noise crack over a falling low thump, both decaying fast."""
    rate = 22050
    length = 0.35
    rng = random.Random(7)
    samples = []
    phase = 0.0
    for n in range(int(rate * length)):
        t = n / rate
        crack = rng.uniform(-1.0, 1.0) * math.exp(-t * 40.0)
        frequency = 40.0 + 110.0 * math.exp(-t * 25.0)
        phase += 2.0 * math.pi * frequency / rate
        thump = math.sin(phase) * math.exp(-t * 14.0)
        value = max(-1.0, min(1.0, 0.7 * crack + 0.6 * thump))
        samples.append(int(value * 32767 * 0.9))
    with wave.open(str(path), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(rate)
        out.writeframes(struct.pack(f"<{len(samples)}h", *samples))


def build_callout(path, pattern):
    """A callout: a sequence of (frequency in Hz, seconds) tones with a fast attack and a decay.

    No voice. Each callout kind has its own pattern so the kinds are easy to tell apart."""
    rate = 22050
    samples = []
    for frequency, seconds in pattern:
        count = int(rate * seconds)
        for n in range(count):
            t = n / rate
            attack = min(1.0, t / 0.01)
            decay = math.exp(-t * 6.0)
            value = math.sin(2.0 * math.pi * frequency * t) * attack * decay
            samples.append(int(value * 32767 * 0.6))
    with wave.open(str(path), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(rate)
        out.writeframes(struct.pack(f"<{len(samples)}h", *samples))


def main():
    target = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent
    target.mkdir(parents=True, exist_ok=True)
    arena = [(name, material, box(centre, half)) for name, material, centre, half in solids()]
    (target / "arena.glb").write_bytes(build_glb(arena, markers(), MATERIALS))
    (target / "proving_ground.glb").write_bytes(
        build_glb(proving_ground_solids(), proving_ground_markers(), PROVING_MATERIALS))
    (target / "parkour.glb").write_bytes(
        build_glb(parkour_solids(), parkour_markers(), PARKOUR_MATERIALS))
    (target / "scatter_field.glb").write_bytes(
        build_glb(scatter_field_solids(), scatter_field_markers(), SCATTER_MATERIALS))
    (target / "testing_cell.glb").write_bytes(
        build_glb(testing_cell_solids(), testing_cell_markers(), MATERIALS))
    (target / "scatter").mkdir(exist_ok=True)
    (target / "scatter" / "grass_clump.glb").write_bytes(
        build_glb([("grass_clump", "blade", grass_clump())], [], CLUMP_MATERIALS))
    build_shot(target / "rifle_shot.wav")
    build_callout(target / "callout_leader_down.wav", [(660.0, 0.3), (440.0, 0.3)])


if __name__ == "__main__":
    main()
