//! The scatter bake: the gameplay pieces of a level, placed once and stored beside it, and the
//! `bake_scatter` program that writes them.
//!
//! The bake lives in `<level>.scatter.bake` next to the level, in postcard. The level hash
//! covers it, so a replay pinned to a level pins its pieces too.
//!
//! # Command-line contract 1
//!
//! `bake_scatter <level.glb> <content-root> [--seed <u64>]` reads `<content-root>/scatter.toml`
//! and bakes its `solid`, `soft` and `loose` rules over the level.
//!
//! - Exit codes: `0` baked or removed; `1` a bake error (unreadable level or rules, a write
//!   failure); `2` a usage error.
//! - On failure stderr holds exactly one line, `bake_scatter: <path>: <reason>`.
//! - On success stdout holds one line `rule <id> <count>` per baked rule in id order, then
//!   `total <count>`. When no gameplay rule is left, an existing bake is deleted and stdout is
//!   `removed <file>`; with none to delete it is `total 0`.
//! - `--help` documents the contract and `--version` prints `bake_scatter contract 1`; both
//!   exit 0.
//!
//! A change to any of this bumps the contract number.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Display;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use glam::Vec3;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::hand::{HandMarkerError, HandMarkers};
use super::{CellCoord, Interaction, ScatterField, ScatterRule, ScatterSurface};
use crate::{Level, LevelError, LevelHash};

/// The sidecar format version this build reads and writes.
pub const BAKE_VERSION: u16 = 1;

/// The most gameplay rules a bake can number: a piece's rule index is a `u16`.
const MAX_GAMEPLAY_RULES: usize = 1 << 16;

/// The contract number `--version` prints.
const CONTRACT: u32 = 1;

/// One baked rule: the rule's id, what its pieces do and the model path of each piece.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BakedRule {
    pub id: String,
    pub interaction: Interaction,
    /// The rule's piece models, in the rule's order; [`BakedPiece::piece`] indexes them.
    pub models: Vec<String>,
}

/// One baked piece; `rule` indexes [`ScatterBake::rules`] and `piece` the rule's models.
#[derive(Serialize, Deserialize, Copy, Clone, Debug, PartialEq)]
pub struct BakedPiece {
    pub rule: u16,
    pub piece: u16,
    pub cell: CellCoord,
    pub position: Vec3,
    /// Rotation about +Y in radians, in `[0, TAU)`.
    pub yaw: f32,
    pub scale: f32,
}

/// What a bake was made from.
#[derive(Serialize, Deserialize, Copy, Clone, Debug, PartialEq)]
pub struct BakeStamp {
    /// SHA-256 over the postcard bytes of the baked rules, in id order.
    pub rules: [u8; 32],
    /// The level's hash without the bake ([`crate::geometry_hash`]).
    pub geometry: LevelHash,
}

/// The gameplay pieces of one level.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct ScatterBake {
    pub version: u16,
    pub stamp: BakeStamp,
    pub seed: u64,
    /// The gameplay rules, in id order.
    pub rules: Vec<BakedRule>,
    /// The generated pieces by cell ascending, then rule, then piece, then the sampler's order;
    /// then the hand pieces of the level's place markers, in marker order.
    pub pieces: Vec<BakedPiece>,
}

fn is_gameplay(rule: &ScatterRule) -> bool {
    rule.interaction() != Interaction::None
}

/// The rules that are baked, ascending by id; a repeated id keeps its last rule.
pub(super) fn gameplay_rules<'r>(
    rules: &[(&'r str, &'r ScatterRule)],
) -> Vec<(&'r str, &'r ScatterRule)> {
    let by_id: BTreeMap<&str, &ScatterRule> = rules
        .iter()
        .copied()
        .filter(|(_, rule)| is_gameplay(rule))
        .collect();
    by_id.into_iter().collect()
}

/// SHA-256 over the postcard bytes of every rule in full, in id order.
fn rules_hash(rules: &[(&str, &ScatterRule)]) -> [u8; 32] {
    let bytes = postcard::to_allocvec(rules)
        .expect("a rule is plain data, which postcard always serialises");
    Sha256::digest(bytes).into()
}

impl ScatterBake {
    /// Places the rules of `rules` that are not cosmetic over `level`'s surfaces, once, with
    /// `seed`, then applies the level's markers: no generated piece lies in a clear marker's
    /// box, and each place marker adds one piece after the generated ones, in marker order (see
    /// [`HandMarkers`]). `geometry` is the level's hash without a bake
    /// ([`crate::geometry_hash`]).
    ///
    /// # Errors
    /// [`HandMarkerError`] naming the first marker that is malformed or cannot be placed.
    ///
    /// # Panics
    /// With more than 65 536 gameplay rules or 2^32 or more meshes, which the format cannot
    /// number.
    pub fn bake(
        level: &Level,
        geometry: LevelHash,
        rules: &[(&str, &ScatterRule)],
        seed: u64,
    ) -> Result<Self, HandMarkerError> {
        let hand = HandMarkers::from_markers(&level.markers, rules)?;
        let gameplay = gameplay_rules(rules);
        let surfaces = level.meshes.iter().enumerate().filter_map(|(index, mesh)| {
            let material = mesh.material.as_deref()?;
            let key = u32::try_from(index).expect("a level has fewer than 2^32 meshes");
            Some(ScatterSurface {
                key,
                mesh: &mesh.mesh,
                material,
            })
        });
        let field = ScatterField::for_bake(surfaces, gameplay.iter().copied(), seed);

        assert!(
            gameplay.len() <= MAX_GAMEPLAY_RULES,
            "a level has at most 65536 gameplay rules, found {}",
            gameplay.len()
        );
        let baked_rules: Vec<BakedRule> = gameplay
            .iter()
            .map(|&(id, rule)| BakedRule {
                id: id.to_owned(),
                interaction: rule.interaction(),
                models: rule.pieces().iter().map(|p| p.model.clone()).collect(),
            })
            .collect();

        let mut pieces = Vec::new();
        for cell in field.cells() {
            for set in field.place_cell(cell) {
                let index = baked_rules
                    .binary_search_by(|rule| rule.id.as_str().cmp(set.rule.as_str()))
                    .expect("the field places only the baked rules");
                let rule = u16::try_from(index).expect("checked against 65536 above");
                let piece = u16::try_from(set.piece).expect("a rule has at most 65536 pieces");
                pieces.extend(
                    set.instances
                        .iter()
                        .filter(|instance| !hand.is_cleared(instance.position))
                        .map(|instance| BakedPiece {
                            rule,
                            piece,
                            cell,
                            position: instance.position,
                            yaw: instance.yaw,
                            scale: instance.scale,
                        }),
                );
            }
        }
        pieces.extend_from_slice(hand.pieces());

        Ok(Self {
            version: BAKE_VERSION,
            stamp: BakeStamp {
                rules: rules_hash(&gameplay),
                geometry,
            },
            seed,
            rules: baked_rules,
            pieces,
        })
    }

    /// Whether the gameplay rules of `rules` (in any order) or `geometry` differ from what this
    /// bake was made from. Cosmetic rules do not count.
    #[must_use]
    pub fn is_stale(&self, rules: &[(&str, &ScatterRule)], geometry: &LevelHash) -> bool {
        self.stamp.rules != rules_hash(&gameplay_rules(rules)) || self.stamp.geometry != *geometry
    }

    /// The postcard bytes of the sidecar file.
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        postcard::to_allocvec(self).expect("a bake is plain data, which postcard always serialises")
    }

    /// Reads a sidecar file; refuses an unknown version, a truncated file, trailing bytes and a
    /// piece whose rule or model the bake lacks.
    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let (version, _) = postcard::take_from_bytes::<u16>(bytes)
            .map_err(|error| format!("cannot read the version: {error}"))?;
        if version != BAKE_VERSION {
            return Err(format!(
                "version {version} is not the supported version {BAKE_VERSION}; bake the level again"
            ));
        }
        let (bake, rest) = postcard::take_from_bytes::<Self>(bytes)
            .map_err(|error| format!("malformed: {error}"))?;
        if !rest.is_empty() {
            return Err(format!("{} bytes follow the bake", rest.len()));
        }
        bake.check_indices()?;
        Ok(bake)
    }

    /// Refuses the first piece whose `rule` or `piece` index is out of range, naming it.
    fn check_indices(&self) -> Result<(), String> {
        for (index, piece) in self.pieces.iter().enumerate() {
            let rule = self.rules.get(usize::from(piece.rule)).ok_or_else(|| {
                format!(
                    "piece {index} names rule {}, but the bake has {} rules",
                    piece.rule,
                    self.rules.len()
                )
            })?;
            if usize::from(piece.piece) >= rule.models.len() {
                return Err(format!(
                    "piece {index} names model {} of rule `{}`, which has {} models",
                    piece.piece,
                    rule.id,
                    rule.models.len()
                ));
            }
        }
        Ok(())
    }
}

/// Where the bake of the level at `level` lives: beside it, with the extension
/// `scatter.bake`.
pub(crate) fn sidecar_path(level: &Path) -> PathBuf {
    level.with_extension("scatter.bake")
}

const HELP: &str = "\
bake_scatter: bake a level's gameplay scatter pieces

usage: bake_scatter <level.glb> <content-root> [--seed <u64>]
       bake_scatter --help | --version

Reads <content-root>/scatter.toml and places its solid, soft and loose rules over the level,
writing <level>.scatter.bake beside it. The seed defaults to 0 and is stored in the bake.

stdout: one line `rule <id> <count>` per baked rule in id order, then `total <count>`.
        With no solid, soft or loose rule left, an existing bake is deleted and stdout is
        `removed <file>`; with none to delete it is `total 0`.
stderr: on failure, exactly one line `bake_scatter: <path>: <reason>`.
exit:   0 baked or removed, 1 bake error, 2 usage error.

--version prints `bake_scatter contract 1`; a change to this contract bumps the number.
";

/// Why a run failed: the exit code, what it failed on and why.
struct Failure {
    code: u8,
    subject: String,
    reason: String,
}

impl Failure {
    fn bake(subject: impl Display, reason: impl Display) -> Self {
        Self {
            code: 1,
            subject: subject.to_string(),
            reason: reason.to_string(),
        }
    }

    fn usage(subject: impl Display, reason: impl Display) -> Self {
        Self {
            code: 2,
            ..Self::bake(subject, reason)
        }
    }

    fn level(error: &LevelError) -> Self {
        let mut reason = error.kind().to_string();
        let mut source = error.source();
        while let Some(cause) = source {
            reason.push_str(": ");
            reason.push_str(&cause.to_string());
            source = cause.source();
        }
        Self::bake(error.path().display(), reason)
    }
}

enum Command {
    Help,
    Version,
    Bake {
        level: PathBuf,
        content: PathBuf,
        seed: u64,
    },
}

fn parse(args: &[String]) -> Result<Command, Failure> {
    if args.iter().any(|arg| arg == "--help") {
        return Ok(Command::Help);
    }
    if args.iter().any(|arg| arg == "--version") {
        return Ok(Command::Version);
    }
    let mut paths = Vec::new();
    let mut seed = 0;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == "--seed" {
            let value = rest
                .next()
                .ok_or_else(|| Failure::usage("--seed", "needs a value"))?;
            seed = value
                .parse()
                .map_err(|error| Failure::usage(value, format!("not a u64 seed: {error}")))?;
        } else if arg.starts_with("--") {
            return Err(Failure::usage(arg, "unknown option"));
        } else {
            paths.push(arg);
        }
    }
    let [level, content] = paths.as_slice() else {
        return Err(Failure::usage(
            "usage",
            format!(
                "expected <level.glb> <content-root> [--seed <u64>], got {} paths",
                paths.len()
            ),
        ));
    };
    Ok(Command::Bake {
        level: PathBuf::from(level),
        content: PathBuf::from(content),
        seed,
    })
}

/// The rules of `<content>/scatter.toml`, by id.
fn read_rules(file: &Path) -> Result<BTreeMap<String, ScatterRule>, Failure> {
    let text = fs::read_to_string(file).map_err(|error| Failure::bake(file.display(), error))?;
    let table: toml::Table = text
        .parse()
        .map_err(|error| Failure::bake(file.display(), error))?;
    table
        .into_iter()
        .map(|(id, value)| {
            if id.is_empty() || id.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(Failure::bake(
                    file.display(),
                    format!(
                        "rule id {id:?} must be non-empty with no whitespace or control character"
                    ),
                ));
            }
            let rule = value
                .try_into::<ScatterRule>()
                .map_err(|error| Failure::bake(file.display(), format!("{id}: {error}")))?;
            Ok((id, rule))
        })
        .collect()
}

fn say(out: &mut dyn Write, line: impl Display) -> Result<(), Failure> {
    writeln!(out, "{line}").map_err(|error| Failure::bake("stdout", error))
}

fn execute(args: &[String], out: &mut dyn Write) -> Result<(), Failure> {
    let (level_path, content, seed) = match parse(args)? {
        Command::Help => {
            return out
                .write_all(HELP.as_bytes())
                .map_err(|e| Failure::bake("stdout", e));
        }
        Command::Version => return say(out, format!("bake_scatter contract {CONTRACT}")),
        Command::Bake {
            level,
            content,
            seed,
        } => (level, content, seed),
    };
    let rules_file = content.join("scatter.toml");
    let rules = read_rules(&rules_file)?;
    let gameplay_count = rules.values().filter(|rule| is_gameplay(rule)).count();
    if gameplay_count > MAX_GAMEPLAY_RULES {
        return Err(Failure::bake(
            rules_file.display(),
            format!("at most {MAX_GAMEPLAY_RULES} gameplay rules, found {gameplay_count}"),
        ));
    }
    let rule_refs: Vec<(&str, &ScatterRule)> =
        rules.iter().map(|(id, rule)| (id.as_str(), rule)).collect();
    let sidecar = sidecar_path(&level_path);

    let (level, geometry) = crate::load_geometry(&level_path).map_err(|e| Failure::level(&e))?;
    if !rules.values().any(is_gameplay) {
        HandMarkers::from_markers(&level.markers, &rule_refs)
            .map_err(|e| Failure::bake(level_path.display(), e))?;
        return match fs::remove_file(&sidecar) {
            Ok(()) => say(out, format!("removed {}", sidecar.display())),
            Err(error) if error.kind() == ErrorKind::NotFound => say(out, "total 0"),
            Err(error) => Err(Failure::bake(sidecar.display(), error)),
        };
    }

    let bake = ScatterBake::bake(&level, geometry, &rule_refs, seed)
        .map_err(|e| Failure::bake(level_path.display(), e))?;
    fs::write(&sidecar, bake.to_bytes()).map_err(|e| Failure::bake(sidecar.display(), e))?;

    let mut counts = vec![0usize; bake.rules.len()];
    for piece in &bake.pieces {
        counts[usize::from(piece.rule)] += 1;
    }
    for (rule, count) in bake.rules.iter().zip(counts) {
        say(out, format!("rule {} {count}", rule.id))?;
    }
    say(out, format!("total {}", bake.pieces.len()))
}

/// The `bake_scatter` program. `args` exclude the program name. The report goes to `out`; a
/// failure is one line on `err` and a non-zero exit code.
pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> ExitCode {
    match execute(args, out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            let reason = failure
                .reason
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            // A path may hold a line break; the contract is one line.
            let subject = failure.subject.replace(['\n', '\r'], " ");
            // If stderr itself cannot be written, the exit code is all that is left to report.
            match writeln!(err, "bake_scatter: {subject}: {reason}") {
                Ok(()) | Err(_) => ExitCode::from(failure.code),
            }
        }
    }
}
