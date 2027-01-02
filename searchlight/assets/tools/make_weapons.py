#!/usr/bin/env python3
"""The box weapon placeholders: a rifle, an SMG and a pistol, each with a box magazine.

Standard library only. They are the game's no-art fallback: an art folder's files at the same
relative paths take their place one file at a time (ADR-0042).

    python3 -I make_weapons.py [output-directory]

The output directory defaults to weapons/ beside tools/. Outputs, per weapon `<name>`:
- <name>/<name>.glb    the gun, one box mesh
- <name>/magazine.glb  its magazine, one box mesh (the SMG and pistol round is shared, the
                       magazine is not)

+Y up, +Z down the barrel, origin at the right hand's grip (`grip_r`). Every gun carries the
points `grip_r`, `grip_l`, `muzzle`, `sight` and `magazine`, one `col_box`, and the root extras
`mass_kg` and `surface`. The rifle also carries a `charging_handle` node: a box mesh under a node
at the origin, so the handle's place is the centre of its mesh. Every magazine carries `attach` (the point that seats on the gun's
`magazine` point at the same orientation), one `col_box` and the same extras.
"""

from __future__ import annotations

import sys
from pathlib import Path

# `python3 -I` leaves the script's own folder off the path; no bytecode is left beside the tools.
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

from gltf_writer import Document, Geometry, collision_box

METAL = (0.22, 0.23, 0.25)

# name -> the gun's boxes as (centre, size), its points besides `grip_r` and its mass in kg;
# metres, `grip_r` at the origin.
GUNS = {
    # about 0.9 m: stock, receiver, barrel and grip
    "rifle": {
        "boxes": (
            ((0.0, 0.0, -0.20), (0.05, 0.12, 0.30)),
            ((0.0, 0.05, 0.20), (0.06, 0.10, 0.50)),
            ((0.0, 0.06, 0.50), (0.03, 0.03, 0.10)),
            ((0.0, -0.06, 0.0), (0.04, 0.12, 0.05)),
        ),
        "points": {
            "grip_l": (0.0, -0.02, 0.40),
            "muzzle": (0.0, 0.06, 0.50),
            "sight": (0.0, 0.12, 0.25),
            "magazine": (0.0, 0.0, 0.20),
        },
        "mass_kg": 3.4,
    },
    # about 0.6 m: short body, short barrel, no stock
    "smg": {
        "boxes": (
            ((0.0, 0.04, 0.10), (0.05, 0.09, 0.40)),
            ((0.0, 0.05, 0.40), (0.025, 0.025, 0.20)),
            ((0.0, -0.06, 0.0), (0.035, 0.11, 0.045)),
        ),
        "points": {
            "grip_l": (0.0, 0.0, 0.25),
            "muzzle": (0.0, 0.05, 0.50),
            "sight": (0.0, 0.095, 0.10),
            "magazine": (0.0, 0.0, 0.15),
        },
        "mass_kg": 2.6,
    },
    # about 0.2 m: slide on a grip that holds the magazine
    "pistol": {
        "boxes": (
            ((0.0, 0.03, 0.05), (0.03, 0.04, 0.20)),
            ((0.0, -0.05, -0.02), (0.03, 0.10, 0.05)),
        ),
        "points": {
            "grip_l": (0.0, -0.04, 0.0),
            "muzzle": (0.0, 0.03, 0.15),
            "sight": (0.0, 0.055, 0.12),
            "magazine": (0.0, -0.04, -0.02),
        },
        "mass_kg": 0.9,
    },
}

# name -> the charging handle's box as (centre, size): the rifle's handle, which the left hand
# pulls. Its node sits at the origin, so the handle's place is the centre of its mesh.
HANDLES = {
    "rifle": ((0.0, 0.10, -0.02), (0.02, 0.02, 0.03)),
}

# name -> (box centre, box size, mass_kg), hanging below `attach` at the origin.
MAGAZINES = {
    "rifle": ((0.0, -0.08, 0.0), (0.04, 0.16, 0.08), 0.4),
    "smg": ((0.0, -0.09, 0.0), (0.03, 0.18, 0.06), 0.3),
    "pistol": ((0.0, -0.04, 0.0), (0.02, 0.08, 0.04), 0.1),
}


def extras(mass_kg):
    return {"mass_kg": mass_kg, "surface": "metal"}


def add_body(doc, root, mesh_name, geo):
    """The `body` mesh node and the `col_box` that fills it, under `root`."""
    doc.node("body", root, mesh=doc.mesh(mesh_name, [(geo, doc.material("metal", METAL))]))
    collision_box(doc, root, geo)


def gun(name):
    spec = GUNS[name]
    doc = Document(name)
    root = doc.node(name, extras=extras(spec["mass_kg"]))
    doc.node("grip_r", root)
    for point, at in spec["points"].items():
        doc.node(point, root, translation=at)
    geo = Geometry()
    for centre, size in spec["boxes"]:
        geo.box(centre, size)
    add_body(doc, root, name, geo)
    if name in HANDLES:
        centre, size = HANDLES[name]
        handle = Geometry()
        handle.box(centre, size)
        # The node's origin stays at the grip; the handle is where its mesh is.
        doc.node(
            "charging_handle", root, mesh=doc.mesh(f"{name}_charging_handle", [(handle, doc.material("metal", METAL))])
        )
    return doc.glb()


def magazine(name):
    centre, size, mass_kg = MAGAZINES[name]
    doc = Document(f"{name}_magazine")
    root = doc.node(f"{name}_magazine", extras=extras(mass_kg))
    doc.node("attach", root)
    geo = Geometry()
    geo.box(centre, size)
    add_body(doc, root, f"{name}_magazine", geo)
    return doc.glb()


def build():
    files = {}
    for name in GUNS:
        files[f"{name}/{name}.glb"] = gun(name)
        files[f"{name}/magazine.glb"] = magazine(name)
    return files


def main():
    default = Path(__file__).resolve().parent.parent / "weapons"
    target = Path(sys.argv[1]) if len(sys.argv) > 1 else default
    for name, data in build().items():
        path = target / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


if __name__ == "__main__":
    main()
