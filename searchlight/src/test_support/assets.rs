use moho_core::assets::AssetRoots;
use serde_json::{Value, json};

use crate::assets_root;

/// The asset roots every test uses: the committed placeholders alone, never a named folder.
pub(crate) fn placeholder_assets() -> AssetRoots {
    AssetRoots::placeholders(&assets_root()).expect("the committed placeholder folder exists")
}

/// The glTF binary `bytes` with its JSON chunk edited by `edit`; the BIN chunk is kept.
pub(crate) fn edit_glb_json(bytes: &[u8], edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    fn word(bytes: &[u8], at: usize) -> usize {
        let word: [u8; 4] = bytes[at..at + 4].try_into().expect("four bytes");
        u32::from_le_bytes(word) as usize
    }
    let json_len = word(bytes, 12);
    let mut json: serde_json::Value =
        serde_json::from_slice(&bytes[20..20 + json_len]).expect("JSON chunk");
    let bin_at = 20 + json_len;
    let bin_len = word(bytes, bin_at);
    let bin = &bytes[bin_at + 8..bin_at + 8 + bin_len];

    edit(&mut json);

    let mut json = serde_json::to_vec(&json).expect("JSON serializes");
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(u32::try_from(total).expect("small file").to_le_bytes());
    out.extend(u32::try_from(json.len()).expect("small file").to_le_bytes());
    out.extend(b"JSON");
    out.extend(json);
    out.extend(u32::try_from(bin.len()).expect("small file").to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

/// A glTF binary split into its JSON and BIN chunks, so a test can edit either.
pub(crate) struct Gltf {
    pub(crate) json: Value,
    pub(crate) bin: Vec<u8>,
}

fn word(bytes: &[u8], at: usize) -> usize {
    let word: [u8; 4] = bytes[at..at + 4].try_into().expect("four bytes");
    u32::from_le_bytes(word) as usize
}

impl Gltf {
    pub(crate) fn parse(bytes: &[u8]) -> Self {
        let json_len = word(bytes, 12);
        let json = serde_json::from_slice(&bytes[20..20 + json_len]).expect("JSON chunk");
        let bin_at = 20 + json_len;
        let bin_len = word(bytes, bin_at);
        let bin = bytes[bin_at + 8..bin_at + 8 + bin_len].to_vec();
        Self { json, bin }
    }

    pub(crate) fn pack(&self) -> Vec<u8> {
        let mut json = serde_json::to_vec(&self.json).expect("JSON serializes");
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + self.bin.len();
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(u32::try_from(total).expect("small file").to_le_bytes());
        out.extend(u32::try_from(json.len()).expect("small file").to_le_bytes());
        out.extend(b"JSON");
        out.extend(json);
        out.extend(
            u32::try_from(self.bin.len())
                .expect("small file")
                .to_le_bytes(),
        );
        out.extend(b"BIN\0");
        out.extend(&self.bin);
        out
    }

    pub(crate) fn node(&self, name: &str) -> usize {
        self.json["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["name"] == name)
            .unwrap_or_else(|| panic!("fixture has no node {name}"))
    }

    pub(crate) fn rename_node(&mut self, from: &str, to: &str) {
        let node = self.node(from);
        self.json["nodes"][node]["name"] = json!(to);
    }

    pub(crate) fn push_child(&mut self, parent: usize, child: usize) {
        let node = self.json["nodes"][parent]
            .as_object_mut()
            .expect("node object");
        node.entry("children")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .expect("children")
            .push(json!(child));
    }
}
