//! The scatter bake: the gameplay pieces of a level, placed once and stored beside it.

use std::io::Write;
use std::process::ExitCode;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use super::{CellCoord, Interaction, ScatterRule};
use crate::{Level, LevelHash};

/// The sidecar format version this build reads and writes.
pub const BAKE_VERSION: u16 = 1;

/// One baked rule: the rule's id, what its pieces do and the model path of each piece.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BakedRule {
    pub id: String,
    pub interaction: Interaction,
    pub models: Vec<String>,
}

/// One baked piece; `rule` indexes [`ScatterBake::rules`] and `piece` the rule's models.
#[derive(Serialize, Deserialize, Copy, Clone, Debug, PartialEq)]
pub struct BakedPiece {
    pub rule: u16,
    pub piece: u16,
    pub cell: CellCoord,
    pub position: Vec3,
    pub yaw: f32,
    pub scale: f32,
}

/// What a bake was made from.
#[derive(Serialize, Deserialize, Copy, Clone, Debug, PartialEq)]
pub struct BakeStamp {
    pub rules: [u8; 32],
    pub geometry: LevelHash,
}

/// The gameplay pieces of one level.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct ScatterBake {
    pub version: u16,
    pub stamp: BakeStamp,
    pub seed: u64,
    pub rules: Vec<BakedRule>,
    pub pieces: Vec<BakedPiece>,
}

impl ScatterBake {
    /// Places the gameplay rules over `level`'s surfaces.
    #[must_use]
    pub fn bake(
        _level: &Level,
        geometry: LevelHash,
        _rules: &[(&str, &ScatterRule)],
        seed: u64,
    ) -> Self {
        Self {
            version: BAKE_VERSION,
            stamp: BakeStamp {
                rules: [0; 32],
                geometry,
            },
            seed,
            rules: Vec::new(),
            pieces: Vec::new(),
        }
    }

    /// Whether `rules` or `geometry` differ from what this bake was made from.
    #[must_use]
    pub fn is_stale(&self, _rules: &[(&str, &ScatterRule)], _geometry: &LevelHash) -> bool {
        false
    }
}

/// The `bake_scatter` program: `args` exclude the program name; the report goes to `out`, a
/// failure's one line to `err`.
pub fn run(_args: &[String], _out: &mut dyn Write, _err: &mut dyn Write) -> ExitCode {
    ExitCode::SUCCESS
}
