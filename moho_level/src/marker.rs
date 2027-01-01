use std::collections::BTreeMap;

use glam::{Mat4, Quat, Vec3};
use gltf::json::{Value, deserialize};

/// A named, mesh-less glTF node: a point in the level that game code gives meaning to.
///
/// `scale` is the world scale with its sign dropped: a mirrored node still reports a
/// size, and rotation does not change it. A zero-scale world matrix decomposes to a
/// NaN rotation (not guarded); a sheared one (a turned node under an unevenly scaled
/// parent) gives the closest-fit rotation and scale, and only `world` holds its shape.
#[derive(Debug, Clone, PartialEq)]
pub struct LevelMarker {
    pub name: String,
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    /// The node's transform into level space, exactly as placed. `position`, `rotation` and
    /// `scale` are its closest fit, so a reader uses either them or `world`, never a mix.
    pub world: Mat4,
    /// The node's `extras` object, one entry per key. Strings are kept as is; any
    /// other JSON value is its compact JSON text.
    pub properties: BTreeMap<String, String>,
}

/// The marker for `node` at `world`, or `None` if it has a mesh or no name.
pub(crate) fn from_node(node: &gltf::Node<'_>, world: Mat4) -> Option<LevelMarker> {
    if node.mesh().is_some() {
        return None;
    }
    let name = node.name()?;
    let (scale, rotation, position) = world.to_scale_rotation_translation();
    Some(LevelMarker {
        name: name.to_owned(),
        position,
        rotation,
        scale: scale.abs(),
        world,
        properties: properties(node, name),
    })
}

fn properties(node: &gltf::Node<'_>, name: &str) -> BTreeMap<String, String> {
    let Some(raw) = node.extras() else {
        return BTreeMap::new();
    };
    match deserialize::from_str::<Value>(raw.get()) {
        Ok(Value::Object(entries)) => entries
            .into_iter()
            .map(|(key, value)| match value {
                Value::String(text) => (key, text),
                other => (key, other.to_string()),
            })
            .collect(),
        Ok(_) => {
            tracing::warn!(marker = name, "marker extras are not an object; ignoring");
            BTreeMap::new()
        }
        Err(error) => {
            tracing::warn!(marker = name, %error, "marker extras are unreadable; ignoring");
            BTreeMap::new()
        }
    }
}
