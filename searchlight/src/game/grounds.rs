//! What a level's ground and building materials look like, by the name the level file gives
//! them: a tiling picture painted from noise and laid over the mesh by world position, so a
//! block-out needs neither texture files nor texture coordinates.

use glam::{Affine3A, Vec3};
use moho_render_api::{
    MaterialGpu, MaterialKey, RenderMaterial, Rgba8Image, TextureId, WorldMesh, WorldMeshId,
};
use moho_renderer::WorldMeshes;

/// A ground or building material a level can be made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LevelSurface {
    Grass,
    Dirt,
    Stone,
    Reeds,
    Rock,
    Brick,
    Concrete,
    Wood,
    Shingles,
}

/// Material keys of the surfaces count up from here, clear of the greybox paints'.
const SURFACE_VARIANT_BASE: u8 = 0x40;

/// Texture ids of the surfaces count up from here, clear of the held models'.
const SURFACE_TEXTURE_BASE: u64 = 1 << 32;

/// The side in pixels of a surface's picture.
const TILE_PIXELS: u32 = 512;

impl LevelSurface {
    /// The surface a level's material `name` means; `None` for a name that is none of them.
    pub(super) fn of(name: &str) -> Option<Self> {
        match name {
            "grass" => Some(Self::Grass),
            "dirt" => Some(Self::Dirt),
            "stone" => Some(Self::Stone),
            "reeds" => Some(Self::Reeds),
            "rock" => Some(Self::Rock),
            "brick" => Some(Self::Brick),
            "concrete" => Some(Self::Concrete),
            "wood" => Some(Self::Wood),
            "shingles" => Some(Self::Shingles),
            _ => None,
        }
    }

    fn texture(self) -> TextureId {
        TextureId(SURFACE_TEXTURE_BASE + self as u64)
    }

    /// The side in metres of the square the picture covers before it repeats. Buildings are seen
    /// from closer than the ground, and bricks and boards need the sharper picture.
    fn tile_metres(self) -> f32 {
        match self {
            Self::Grass | Self::Dirt | Self::Stone | Self::Reeds | Self::Rock => 8.0,
            Self::Concrete => 4.0,
            Self::Brick | Self::Wood | Self::Shingles => 1.8,
        }
    }

    /// The tint of a surface steeper than about 26 degrees, where grass and reeds thin out.
    fn steep_tint(self) -> [f32; 3] {
        match self {
            Self::Grass | Self::Reeds => [0.95, 0.75, 0.7],
            Self::Dirt | Self::Stone | Self::Rock => [0.85, 0.85, 0.85],
            Self::Brick | Self::Concrete | Self::Wood | Self::Shingles => [1.0; 3],
        }
    }

    /// The sRGB colour at `(u, v)`, each 0 to 1 across the tile; it wraps at the tile's edges.
    fn colour(self, u: f32, v: f32) -> Vec3 {
        let patches = fbm(u, v, 20, 1);
        let grain = noise(u, v, 256, 2);
        match self {
            Self::Grass => {
                let tuft = Cells::at(u, v, 40, 3);
                let green = rgb(74, 104, 50).lerp(rgb(126, 156, 84), 1.0 - tuft.nearest);
                let dry = green.lerp(rgb(150, 142, 84), step(patches, 0.55, 0.8) * 0.6);
                dry * (0.8 + 0.3 * grain)
            }
            Self::Dirt => {
                let pebble = Cells::at(u, v, 56, 4);
                let soil = rgb(88, 68, 50).lerp(rgb(134, 106, 78), patches);
                let size = 0.34 * pebble.shade - 0.08;
                let stones = step(size - pebble.nearest + 0.25 * (grain - 0.5), 0.0, 0.08);
                (soil * (0.8 + 0.34 * grain)).lerp(rgb(146, 132, 114) * (0.8 + 0.3 * grain), stones)
            }
            Self::Stone => rgb(158, 158, 156) * rough(u, v, 5),
            Self::Reeds => {
                let stalks = noise_stretched(u, v, [192, 24], 6);
                let straw = rgb(118, 100, 52).lerp(rgb(204, 184, 104), stalks);
                straw.lerp(rgb(84, 78, 50), step(patches, 0.5, 0.75) * 0.3)
            }
            Self::Rock => rgb(112, 113, 115) * rough(u, v, 7),
            Self::Brick => {
                let brick = Course::at(u, v, [8, 24], 8);
                let clay = rgb(128, 66, 50).lerp(rgb(164, 92, 70), brick.shade);
                let face = step(brick.edge_across.min(brick.edge_down / 3.0), 0.015, 0.03);
                rgb(168, 160, 148).lerp(clay, face) * (0.84 + 0.3 * grain)
            }
            Self::Concrete => rgb(188, 185, 176) * rough(u, v, 9),
            Self::Wood => {
                let board = Course::at(u, v, [1, 10], 10);
                let fibres = noise_stretched(u, v, [8, 160], 11);
                let plank = rgb(182, 146, 104).lerp(rgb(214, 180, 136), board.shade);
                plank * (0.82 + 0.3 * fibres) * step(board.edge_down, -0.04, 0.05)
            }
            Self::Shingles => {
                let shingle = Course::at(u, v, [8, 10], 12);
                let slate = rgb(66, 64, 68).lerp(rgb(96, 92, 92), shingle.shade);
                let gap =
                    step(shingle.edge_across, 0.0, 0.03).min(step(shingle.edge_down, 0.0, 0.1));
                slate * (0.84 + 0.3 * grain) * (0.45 + 0.55 * gap)
            }
        }
    }

    /// The surface's picture, [`TILE_PIXELS`] square.
    fn picture(self) -> Rgba8Image {
        let side = TILE_PIXELS as f32;
        let pixels = (0..TILE_PIXELS * TILE_PIXELS)
            .map(|i| {
                let (column, row) = (i % TILE_PIXELS, i / TILE_PIXELS);
                let colour = self.colour(column as f32 / side, row as f32 / side) * 255.0;
                let [red, green, blue] = colour.to_array().map(|c| c.clamp(0.0, 255.0) as u8);
                [red, green, blue, 255]
            })
            .collect();
        Rgba8Image::new([TILE_PIXELS; 2], pixels).expect("one pixel for each place in the square")
    }
}

impl RenderMaterial for LevelSurface {
    fn to_gpu(&self) -> MaterialGpu {
        // World meshes draw as terrain: `albedo` tints flat surfaces, `params.xyz` steep ones.
        let [r, g, b] = self.steep_tint();
        MaterialGpu {
            albedo: [1.0, 1.0, 1.0, 0.0],
            params: [r, g, b, 0.0],
        }
    }

    fn dedup_key(&self) -> MaterialKey {
        MaterialKey {
            variant: SURFACE_VARIANT_BASE + *self as u8,
            albedo_bits: [0; 3],
            fuzz_bits: 0,
            ref_idx_bits: 0,
            extra_bits: [0; 3],
        }
    }
}

/// The meshes of the level in play that have a [`LevelSurface`]. Only placed meshes take a texture, so they are
/// placed anew each frame.
#[derive(Debug, Default)]
pub(super) struct SurfaceMeshes {
    meshes: Vec<(WorldMeshId, LevelSurface, u32)>,
    painted: Vec<LevelSurface>,
}

impl SurfaceMeshes {
    /// Uploads `mesh` as `surface`, drawn with `material`, and the surface's picture the first
    /// time the surface is seen.
    pub(super) fn add(
        &mut self,
        world: &mut WorldMeshes,
        id: WorldMeshId,
        mesh: &WorldMesh,
        (surface, material): (LevelSurface, u32),
    ) {
        if !self.painted.contains(&surface) {
            world.upsert_texture(surface.texture(), surface.picture());
            self.painted.push(surface);
        }
        world.upsert_movable(id, with_world_uvs(mesh, surface.tile_metres()));
        self.meshes.push((id, surface, material));
    }

    /// Places every mesh for the frame.
    pub(super) fn place(&self, world: &mut WorldMeshes) {
        for &(id, surface, material) in &self.meshes {
            world.place_textured(id, Affine3A::IDENTITY, material, surface.texture());
        }
    }

    /// Forgets the meshes; the pictures stay for the next level.
    pub(super) fn clear(&mut self) {
        self.meshes.clear();
    }
}

/// `mesh` with texture coordinates from its world positions, `tile_metres` to the tile. Each
/// triangle is seen along the axis it faces most, so walls don't smear; a vertex shared by
/// triangles that face different axes is split.
fn with_world_uvs(mesh: &WorldMesh, tile_metres: f32) -> WorldMesh {
    let positions = mesh.positions();
    let mut split: Vec<[Option<u32>; 3]> = vec![[None; 3]; positions.len()];
    let mut sources = Vec::with_capacity(positions.len());
    let mut uvs = Vec::with_capacity(positions.len());
    let mut indices = Vec::with_capacity(mesh.indices().len());
    for triangle in mesh.indices().as_chunks::<3>().0 {
        let [first, second, third] = triangle.map(|vertex| Vec3::from(positions[vertex as usize]));
        let axis = (second - first).cross(third - first).abs().max_position();
        for &vertex in triangle {
            let vertex = vertex as usize;
            let index = *split[vertex][axis].get_or_insert_with(|| {
                let [x, y, z] = positions[vertex];
                let seen = [[z, -y], [x, z], [x, -y]][axis];
                sources.push(vertex);
                uvs.push(seen.map(|metres| metres / tile_metres));
                sources.len() as u32 - 1
            });
            indices.push(index);
        }
    }
    WorldMesh::new(
        pick(&sources, positions),
        pick(&sources, mesh.normals()),
        pick(&sources, mesh.ao()),
        pick(&sources, mesh.light_rgb()),
        pick(&sources, mesh.sky_exposure()),
        pick(&sources, mesh.surface()),
        indices,
    )
    .and_then(|split| split.with_uvs(uvs))
    .expect("every channel has one entry for each split vertex")
}

fn pick<T: Copy>(sources: &[usize], channel: &[T]) -> Vec<T> {
    sources.iter().map(|&source| channel[source]).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> Vec3 {
    Vec3::new(f32::from(r), f32::from(g), f32::from(b)) / 255.0
}

/// 0 up to `low`, 1 from `high`, smooth between.
fn step(x: f32, low: f32, high: f32) -> f32 {
    smooth(((x - low) / (high - low)).clamp(0.0, 1.0))
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// A value from 0 to 1 fixed by the lattice point and `seed`.
fn hash(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ (seed << 16);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

/// Smooth noise from 0 to 1 with `cells` lattice cells across the tile.
fn noise(u: f32, v: f32, cells: u32, seed: u32) -> f32 {
    noise_stretched(u, v, [cells; 2], seed)
}

fn noise_stretched(u: f32, v: f32, [across, down]: [u32; 2], seed: u32) -> f32 {
    let (x, y) = (u * across as f32, v * down as f32);
    let (left, top) = (x as u32, y as u32);
    let (fx, fy) = (smooth(x.fract()), smooth(y.fract()));
    let at = |dx: u32, dy: u32| hash((left + dx) % across, (top + dy) % down, seed);
    let upper = at(0, 0) + (at(1, 0) - at(0, 0)) * fx;
    let lower = at(0, 1) + (at(1, 1) - at(0, 1)) * fx;
    upper + (lower - upper) * fy
}

/// Four octaves of [`noise`], from 0 to 1, the widest with `cells` cells.
fn fbm(u: f32, v: f32, cells: u32, seed: u32) -> f32 {
    (0..4)
        .map(|octave| noise(u, v, cells << octave, seed + octave) * 0.5_f32.powi(octave as i32 + 1))
        .sum::<f32>()
        / 0.9375
}

/// The brightness, around 1, of a plain rough surface: fine grain over faint blotches.
fn rough(u: f32, v: f32, seed: u32) -> f32 {
    let blotches = noise(u, v, 24, seed);
    let pits = noise(u, v, 96, seed + 1);
    let grain = noise(u, v, 256, seed + 2);
    0.84 + 0.06 * blotches + 0.12 * pits + 0.14 * grain
}

/// Where a point lies among bricks, boards or shingles laid in rows, every other row shifted by
/// half a piece. Distances are in piece widths and heights.
struct Course {
    /// Distance to the nearer end of the piece.
    edge_across: f32,
    /// Distance to the nearer long side of the piece.
    edge_down: f32,
    /// The piece's own value, 0 to 1.
    shade: f32,
}

impl Course {
    /// `down` must be even, or the shifted rows don't meet across the tile's edge.
    fn at(u: f32, v: f32, [across, down]: [u32; 2], seed: u32) -> Self {
        let y = v * down as f32;
        let row = y as u32 % down;
        let x = u * across as f32 + 0.5 * (row % 2) as f32;
        let to_edge = |along: f32| 0.5 - (along.fract() - 0.5).abs();
        Self {
            edge_across: to_edge(x),
            edge_down: to_edge(y),
            shade: hash(x as u32 % across, row, seed),
        }
    }
}

/// Where a point lies among scattered cells, in cell widths.
struct Cells {
    /// Distance to the middle of the nearest cell.
    nearest: f32,
    /// The nearest cell's own value, 0 to 1.
    shade: f32,
}

impl Cells {
    fn at(u: f32, v: f32, cells: u32, seed: u32) -> Self {
        let (x, y) = (u * cells as f32, v * cells as f32);
        let (column, row) = (x as u32, y as u32);
        let mut found = Self {
            nearest: f32::MAX,
            shade: 0.0,
        };
        for (dx, dy) in (0..9).map(|i| (i % 3, i / 3)) {
            let (cx, cy) = (
                (column + cells + dx - 1) % cells,
                (row + cells + dy - 1) % cells,
            );
            let px = column as f32 + dx as f32 - 1.0 + hash(cx, cy, seed);
            let py = row as f32 + dy as f32 - 1.0 + hash(cx, cy, seed + 50);
            let distance = (px - x).hypot(py - y);
            if distance < found.nearest {
                found.nearest = distance;
                found.shade = hash(cx, cy, seed + 100);
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [LevelSurface; 9] = [
        LevelSurface::Grass,
        LevelSurface::Dirt,
        LevelSurface::Stone,
        LevelSurface::Reeds,
        LevelSurface::Rock,
        LevelSurface::Brick,
        LevelSurface::Concrete,
        LevelSurface::Wood,
        LevelSurface::Shingles,
    ];

    fn mean(surface: LevelSurface) -> Vec3 {
        let picture = surface.picture();
        let sum: Vec3 = picture
            .pixels()
            .iter()
            .map(|&[r, g, b, _]| rgb(r, g, b))
            .sum();
        sum / picture.pixels().len() as f32
    }

    /// A 2 m square floor and a wall rising from its far edge, sharing that edge's vertices.
    fn floor_and_wall() -> WorldMesh {
        let positions = vec![
            [8.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [8.0, 0.0, 2.0],
            [10.0, 0.0, 2.0],
            [8.0, 4.0, 2.0],
            [10.0, 4.0, 2.0],
        ];
        let count = positions.len();
        WorldMesh::new(
            positions,
            vec![[0.0, 1.0, 0.0]; count],
            (0..count).map(|i| i as f32 / 10.0).collect(),
            vec![[1.0; 3]; count],
            vec![1.0; count],
            vec![0; count],
            vec![0, 2, 1, 1, 2, 3, 2, 4, 3, 3, 4, 5],
        )
        .expect("matching channels")
    }

    #[test]
    fn surfaces_differ_in_their_average_colour() {
        let means = ALL.map(mean);

        for (i, one) in means.iter().enumerate() {
            for (j, other) in means.iter().enumerate().skip(i + 1) {
                let apart = one.distance(*other);
                assert!(apart > 0.12, "{:?} and {:?}: {apart}", ALL[i], ALL[j]);
            }
        }
    }

    #[test]
    fn stone_and_rock_are_plain_gray_with_no_marks_on_them() {
        for surface in [LevelSurface::Stone, LevelSurface::Rock] {
            let mean = mean(surface);

            for &[r, g, b, _] in surface.picture().pixels() {
                let pixel = rgb(r, g, b);
                let tinge = pixel.max_element() - pixel.min_element();
                let off = (pixel - mean).abs().max_element();
                assert!(tinge < 0.04, "{surface:?}: {pixel} is not gray");
                assert!(off < 0.13, "{surface:?}: {pixel} stands out from {mean}");
            }
        }
    }

    #[test]
    fn no_ground_has_a_patch_that_shows_from_a_hill_as_a_repeat() {
        const BLOCKS: u32 = 4;
        let grounds = ALL.into_iter().filter(|s| s.tile_metres() > 4.0);
        for surface in grounds {
            let mean = mean(surface);
            let picture = surface.picture();
            let side = TILE_PIXELS / BLOCKS;

            for block in 0..BLOCKS * BLOCKS {
                let (left, top) = (block % BLOCKS * side, block / BLOCKS * side);
                let sum: Vec3 = (0..side * side)
                    .map(|i| (top + i / side) * TILE_PIXELS + left + i % side)
                    .map(|i| picture.pixels()[i as usize])
                    .map(|[r, g, b, _]| rgb(r, g, b))
                    .sum();
                let off = (sum / (side * side) as f32).distance(mean);
                assert!(
                    off < 0.025,
                    "{surface:?}: block {block} is {off} from the rest"
                );
            }
        }
    }

    #[test]
    fn a_picture_joins_itself_at_its_edges() {
        for surface in ALL {
            let (inside, across) = (0..64)
                .map(|i| {
                    let v = i as f32 / 64.0;
                    let pixel = 1.0 / TILE_PIXELS as f32;
                    let edge = surface.colour(0.0, v);
                    (
                        edge.distance(surface.colour(pixel, v)),
                        edge.distance(surface.colour(1.0 - pixel, v)),
                    )
                })
                .fold((0.0_f32, 0.0_f32), |sum, d| (sum.0 + d.0, sum.1 + d.1));

            assert!(
                across < inside * 2.0 + 0.5,
                "{surface:?}: {across} across the seam, {inside} inside"
            );
        }
    }

    #[test]
    fn a_floor_is_mapped_from_above_and_a_wall_from_its_side() {
        let mapped = with_world_uvs(&floor_and_wall(), 8.0);

        let uvs = mapped.uvs().expect("mapped");
        let corner = |index: usize| {
            let vertex = mapped.indices()[index] as usize;
            (mapped.positions()[vertex], uvs[vertex])
        };
        assert_eq!(corner(1), ([8.0, 0.0, 2.0], [1.0, 0.25]), "floor");
        assert_eq!(corner(5), ([10.0, 0.0, 2.0], [1.25, 0.25]), "floor");
        assert_eq!(corner(6), ([8.0, 0.0, 2.0], [1.0, 0.0]), "wall");
        assert_eq!(corner(11), ([10.0, 4.0, 2.0], [1.25, -0.5]), "wall");
    }

    #[test]
    fn a_wall_facing_sideways_is_mapped_along_its_length() {
        let mesh = floor_and_wall();
        let turned = mesh
            .positions()
            .iter()
            .map(|&[x, y, z]| [z, y, x])
            .collect();
        let turned = WorldMesh::new(
            turned,
            mesh.normals().to_vec(),
            mesh.ao().to_vec(),
            mesh.light_rgb().to_vec(),
            mesh.sky_exposure().to_vec(),
            mesh.surface().to_vec(),
            mesh.indices().to_vec(),
        )
        .expect("matching channels");

        let mapped = with_world_uvs(&turned, 8.0);

        let vertex = mapped.indices()[11] as usize;
        assert_eq!(mapped.positions()[vertex], [2.0, 4.0, 10.0]);
        assert_eq!(mapped.uvs().expect("mapped")[vertex], [1.25, -0.5]);
    }

    #[test]
    fn only_vertices_on_a_fold_are_split_and_each_keeps_its_light() {
        let mesh = floor_and_wall();

        let mapped = with_world_uvs(&mesh, 8.0);

        assert_eq!(mapped.positions().len(), mesh.positions().len() + 2);
        for (&new, &old) in mapped.indices().iter().zip(mesh.indices()) {
            let (new, old) = (new as usize, old as usize);
            assert_eq!(mapped.positions()[new], mesh.positions()[old]);
            assert_eq!(mapped.ao()[new], mesh.ao()[old]);
        }
    }
}
