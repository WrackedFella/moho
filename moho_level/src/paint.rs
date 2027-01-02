//! Painted ground: weight maps a level's materials carry, and the weights at a point.
//!
//! The format and the read rule are ADR-0049. A material whose extras hold `moho_grounds`
//! is paint: its base colour image holds grounds 1 to 4 in R, G, B and A, its emissive image
//! grounds 5 to 8, both on `TEXCOORD_1`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use glam::{Vec2, Vec3};
use gltf::json::{Value, deserialize};
use moho_render_api::{Rgba8Image, WorldMesh};

use crate::error::LevelErrorKind;

/// The most grounds one mesh can name: four per weight map, two maps.
pub const MAX_GROUNDS: usize = 8;

/// The extras key that makes a material paint.
const GROUNDS_KEY: &str = "moho_grounds";

/// What a level mesh's material says about painted ground.
#[derive(Debug, Clone)]
pub enum MeshPaint {
    Unpainted,
    Painted(Arc<GroundPaint>),
    /// Laid out like paint, but the ground list is missing.
    PossiblyLost,
}

/// The ground names and weight maps of one material.
#[derive(Debug)]
pub struct GroundPaint {
    grounds: Vec<String>,
    first: Rgba8Image,
    second: Option<Rgba8Image>,
}

impl GroundPaint {
    /// Paint from decoded maps: `first` holds grounds 1 to 4, `second` grounds 5 to 8.
    pub(crate) fn from_maps(
        grounds: Vec<String>,
        first: Rgba8Image,
        second: Option<Rgba8Image>,
    ) -> Self {
        Self {
            grounds,
            first,
            second,
        }
    }

    /// The ground names in list order.
    pub fn grounds(&self) -> &[String] {
        &self.grounds
    }

    /// How strongly each ground is painted at `point` on triangle `triangle` of `mesh`.
    ///
    /// A point off the triangle is brought onto it, and a triangle with no area reads at its
    /// first corner. `None` when the mesh has no such triangle or no paint UVs.
    pub fn weights_at(
        &self,
        mesh: &WorldMesh,
        triangle: usize,
        point: Vec3,
    ) -> Option<GroundWeights<'_>> {
        let uvs = mesh.paint_uvs()?;
        let corners = mesh
            .indices()
            .get(triangle.checked_mul(3)?..)?
            .first_chunk::<3>()?;
        let [a, b, c] = corners.map(|index| index as usize);
        let positions = mesh.positions();
        let share = barycentric([a, b, c].map(|corner| Vec3::from(positions[corner])), point);
        let uv = Vec2::from(uvs[a]) * share[0]
            + Vec2::from(uvs[b]) * share[1]
            + Vec2::from(uvs[c]) * share[2];

        let count = self.grounds.len().min(MAX_GROUNDS);
        let mut raw = [0.0; MAX_GROUNDS];
        sample(&self.first, uv, &mut raw[..count.min(4)]);
        if let Some(second) = self.second.as_ref().filter(|_| count > 4) {
            sample(second, uv, &mut raw[4..count]);
        }
        Some(GroundWeights {
            names: &self.grounds,
            weights: share_out(raw, count),
        })
    }
}

/// How strongly each named ground is painted at one point; the weights add up to 1.
#[derive(Clone, Copy, Debug)]
pub struct GroundWeights<'a> {
    names: &'a [String],
    weights: [f32; MAX_GROUNDS],
}

impl<'a> GroundWeights<'a> {
    /// The weight of `ground`; `None` when it is not on this mesh's list.
    pub fn weight(&self, ground: &str) -> Option<f32> {
        let at = self.names.iter().position(|name| name == ground)?;
        self.weights.get(at).copied()
    }

    /// The strongest ground, the first listed among equals.
    pub fn strongest(&self) -> &'a str {
        let mut best = 0;
        for (at, weight) in self.weights.iter().take(self.names.len()).enumerate() {
            if *weight > self.weights[best] {
                best = at;
            }
        }
        &self.names[best]
    }

    /// Every ground with its weight, in list order.
    pub fn iter(&self) -> impl Iterator<Item = (&'a str, f32)> + use<'a> {
        self.names.iter().map(String::as_str).zip(self.weights)
    }
}

/// Shares of the triangle's corners for the point on it nearest `target`.
fn barycentric(corners: [Vec3; 3], target: Vec3) -> [f32; 3] {
    let [first, second, third] = corners;
    let edge_b = second - first;
    let edge_c = third - first;
    let area = edge_b.cross(edge_c).length_squared();
    if area.is_nan() || area <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let from_first = target - first;
    let (d1, d2) = (edge_b.dot(from_first), edge_c.dot(from_first));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let from_second = target - second;
    let (d3, d4) = (edge_b.dot(from_second), edge_c.dot(from_second));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let along = d1 / (d1 - d3);
        return [1.0 - along, along, 0.0];
    }
    let from_third = target - third;
    let (d5, d6) = (edge_b.dot(from_third), edge_c.dot(from_third));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let along = d2 / (d2 - d6);
        return [1.0 - along, 0.0, along];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let along = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [0.0, 1.0 - along, along];
    }
    let total = va + vb + vc;
    if total.is_nan() || total <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let (share_b, share_c) = (vb / total, vc / total);
    [1.0 - share_b - share_c, share_b, share_c]
}

/// The pixel coordinate of `v` of `len` pixels, held to the image's border.
fn pixel_coord(v: f32, len: u32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, len.saturating_sub(1) as f32)
    }
}

/// Blend the raw channel values of the four pixels nearest `uv` into `out`, one per channel.
fn sample(map: &Rgba8Image, uv: Vec2, out: &mut [f32]) {
    let [width, height] = map.size();
    let x = pixel_coord(uv.x * width as f32 - 0.5, width);
    let y = pixel_coord(uv.y * height as f32 - 0.5, height);
    let (x0, y0) = (x as usize, y as usize);
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let (x1, y1) = (
        (x0 + 1).min(width as usize - 1),
        (y0 + 1).min(height as usize - 1),
    );
    let row = width as usize;
    let pixels = map.pixels();
    let at = |column: usize, line: usize| pixels[line * row + column];
    let (p00, p10, p01, p11) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    for (channel, value) in out.iter_mut().enumerate() {
        let top = f32::from(p00[channel]) * (1.0 - tx) + f32::from(p10[channel]) * tx;
        let bottom = f32::from(p01[channel]) * (1.0 - tx) + f32::from(p11[channel]) * tx;
        *value = ((top * (1.0 - ty) + bottom * ty) / 255.0).clamp(0.0, 1.0);
    }
}

/// Make the first `count` raw values add up to 1: divide a sum over 1, and give a shortfall
/// to the first ground. Channels past `count` are zero.
fn share_out(mut raw: [f32; MAX_GROUNDS], count: usize) -> [f32; MAX_GROUNDS] {
    let sum: f32 = raw[..count].iter().sum();
    if sum > 1.0 {
        for weight in &mut raw[..count] {
            *weight /= sum;
        }
    } else if count > 0 {
        raw[0] = (raw[0] + (1.0 - sum)).min(1.0);
    }
    raw
}

/// A material's paint, read once and shared by every mesh that uses the material.
enum Entry {
    Unpainted,
    Lost,
    Painted(Arc<GroundPaint>),
}

/// Reads the paint of each material a triangle mesh uses, once.
pub(crate) struct PaintReader<'a> {
    buffers: &'a [Cow<'a, [u8]>],
    materials: HashMap<usize, Entry>,
}

impl<'a> PaintReader<'a> {
    pub(crate) fn new(buffers: &'a [Cow<'a, [u8]>]) -> Self {
        Self {
            buffers,
            materials: HashMap::new(),
        }
    }

    /// The paint of `primitive` (glTF mesh `mesh`), with the paint UVs added to `converted`
    /// when it is painted.
    ///
    /// # Errors
    /// [`LevelErrorKind::BadPaint`] when the material's paint or the primitive's paint UVs
    /// cannot be read.
    pub(crate) fn read(
        &mut self,
        mesh: &gltf::Mesh<'_>,
        primitive: &gltf::Primitive<'_>,
        converted: WorldMesh,
    ) -> Result<(WorldMesh, MeshPaint), LevelErrorKind> {
        let material = primitive.material();
        let Some(index) = material.index() else {
            return Ok((converted, MeshPaint::Unpainted));
        };
        if !self.materials.contains_key(&index) {
            let entry = self.load(&material)?;
            self.materials.insert(index, entry);
        }
        match &self.materials[&index] {
            Entry::Unpainted => Ok((converted, MeshPaint::Unpainted)),
            Entry::Lost => Ok((converted, MeshPaint::PossiblyLost)),
            Entry::Painted(paint) => {
                let paint = Arc::clone(paint);
                let bad = |reason: String| LevelErrorKind::BadPaint {
                    material: label(&material),
                    reason,
                };
                let uvs = self.paint_uvs(mesh, primitive).map_err(bad)?;
                let converted = converted
                    .with_paint_uvs(uvs)
                    .map_err(|e| bad(e.to_string()))?;
                Ok((converted, MeshPaint::Painted(paint)))
            }
        }
    }

    /// `TEXCOORD_1` of `primitive`, which every value of must be finite.
    fn paint_uvs(
        &self,
        mesh: &gltf::Mesh<'_>,
        primitive: &gltf::Primitive<'_>,
    ) -> Result<Vec<[f32; 2]>, String> {
        let at = mesh.index();
        if primitive.get(&gltf::Semantic::TexCoords(1)).is_none() {
            return Err(format!("mesh {at} has no TEXCOORD_1, the paint's UV set"));
        }
        let reader = primitive.reader(crate::buffers::reader_data(self.buffers));
        let uvs: Vec<[f32; 2]> = reader
            .read_tex_coords(1)
            .ok_or_else(|| format!("mesh {at}: TEXCOORD_1 is out of buffer range"))?
            .into_f32()
            .collect();
        if uvs.iter().flatten().any(|value| !value.is_finite()) {
            return Err(format!(
                "mesh {at}: TEXCOORD_1 has a value that is not finite"
            ));
        }
        Ok(uvs)
    }

    fn load(&self, material: &gltf::Material<'_>) -> Result<Entry, LevelErrorKind> {
        let name = label(material);
        let Some(list) = grounds_value(material) else {
            let on_second_set = material
                .pbr_metallic_roughness()
                .base_color_texture()
                .is_some_and(|info| info.tex_coord() == 1);
            if on_second_set {
                tracing::warn!(
                    material = name,
                    "material looks painted (its base colour image uses TEXCOORD_1) but has no \
                     `{GROUNDS_KEY}` list; loading it unpainted. In Blender's glTF export, \
                     turn on Include > Custom Properties"
                );
                return Ok(Entry::Lost);
            }
            return Ok(Entry::Unpainted);
        };
        self.read_paint(material, &list)
            .map(|paint| Entry::Painted(Arc::new(paint)))
            .map_err(|reason| LevelErrorKind::BadPaint {
                material: name,
                reason,
            })
    }

    fn read_paint(
        &self,
        material: &gltf::Material<'_>,
        list: &Value,
    ) -> Result<GroundPaint, String> {
        let grounds = ground_names(list)?;
        let base = material
            .pbr_metallic_roughness()
            .base_color_texture()
            .ok_or("the material has no base colour image")?;
        if base.tex_coord() != 1 {
            return Err("the base colour image must use TEXCOORD_1".into());
        }
        let first = self.weight_map("base colour", &base.texture(), grounds.len() >= 4)?;
        let second = if grounds.len() > 4 {
            let emissive = material
                .emissive_texture()
                .ok_or("more than 4 grounds need an emissive image for grounds 5 to 8")?;
            if emissive.tex_coord() != 1 {
                return Err("the emissive image must use TEXCOORD_1".into());
            }
            Some(self.weight_map("emissive", &emissive.texture(), grounds.len() >= 8)?)
        } else {
            None
        };
        Ok(GroundPaint::from_maps(grounds, first, second))
    }

    /// Decode the PNG of `texture`, which must sit in a buffer view of the level.
    fn weight_map(
        &self,
        which: &str,
        texture: &gltf::Texture<'_>,
        needs_alpha: bool,
    ) -> Result<Rgba8Image, String> {
        let gltf::image::Source::View { view, .. } = texture.source().source() else {
            return Err(format!(
                "the {which} image must be embedded in the level, not a file or uri"
            ));
        };
        let bytes = view
            .offset()
            .checked_add(view.length())
            .and_then(|end| {
                self.buffers
                    .get(view.buffer().index())
                    .and_then(|buffer| buffer.get(view.offset()..end))
            })
            .ok_or_else(|| format!("the {which} image's buffer view runs past its buffer"))?;
        let not_png = |detail: String| format!("the {which} image must be a PNG: {detail}");
        let format = image::guess_format(bytes).map_err(|e| not_png(e.to_string()))?;
        if format != image::ImageFormat::Png {
            return Err(not_png(format!("it is {format:?}")));
        }
        let decoded = image::load_from_memory_with_format(bytes, format)
            .map_err(|e| not_png(e.to_string()))?;
        let (size, pixels) = match decoded {
            image::DynamicImage::ImageRgba8(rgba) => (
                [rgba.width(), rgba.height()],
                rgba.pixels().map(|pixel| pixel.0).collect(),
            ),
            image::DynamicImage::ImageRgb8(_) if needs_alpha => {
                return Err(format!(
                    "the {which} image needs an alpha channel to hold its fourth ground"
                ));
            }
            image::DynamicImage::ImageRgb8(rgb) => (
                [rgb.width(), rgb.height()],
                rgb.pixels()
                    .map(|pixel| [pixel.0[0], pixel.0[1], pixel.0[2], 0])
                    .collect(),
            ),
            image::DynamicImage::ImageRgb16(_) | image::DynamicImage::ImageRgba16(_) => {
                return Err(format!(
                    "the {which} image has 16 bits per channel, it needs 8"
                ));
            }
            _ => {
                return Err(format!(
                    "the {which} image must be RGB or RGBA with 8 bits per channel"
                ));
            }
        };
        Rgba8Image::new(size, pixels).map_err(|e| e.to_string())
    }
}

/// What errors and logs call `material`: its name, or `#<index>` without one.
fn label(material: &gltf::Material<'_>) -> String {
    material.name().map_or_else(
        || format!("#{}", material.index().unwrap_or_default()),
        str::to_owned,
    )
}

/// The material's `moho_grounds` value; `None` when it has no such key.
fn grounds_value(material: &gltf::Material<'_>) -> Option<Value> {
    let raw = material.extras().as_ref()?;
    let Ok(Value::Object(mut entries)) = deserialize::from_str::<Value>(raw.get()) else {
        return None;
    };
    entries.remove(GROUNDS_KEY)
}

/// The names in `list`: 1 to 8 different, non-empty strings.
fn ground_names(list: &Value) -> Result<Vec<String>, String> {
    let invalid =
        || format!("`{GROUNDS_KEY}` must be a list of 1 to {MAX_GROUNDS} different names");
    let Value::Array(items) = list else {
        return Err(invalid());
    };
    if items.is_empty() || items.len() > MAX_GROUNDS {
        return Err(invalid());
    }
    let mut names: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        match item.as_str() {
            Some(name) if !name.is_empty() => {
                if names.iter().any(|seen| seen == name) {
                    return Err(format!("`{GROUNDS_KEY}` lists `{name}` more than once"));
                }
                names.push(name.to_owned());
            }
            _ => return Err(invalid()),
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests;
