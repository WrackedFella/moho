//! Items defined in data: one model for weapons, magazines, rounds, rigs and tools.

use crate::ballistics::{Ballistics, MIN_SPEED, RoundStats};
use crate::stats::{Stat, Verb};
use crate::weapon::FirearmDef;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroU32;
use thiserror::Error;

macro_rules! string_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Wraps `id` as given; whether it names anything is checked where it is looked up.
            #[must_use]
            pub fn new(id: impl Into<String>) -> Self {
                Self(id.into())
            }

            /// The id as text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

string_id!(
    /// The id an item is defined under.
    ItemId
);
string_id!(
    /// A round's caliber; a round loads into a magazine of the same caliber.
    Caliber
);
string_id!(
    /// The kind of magazine well a weapon has; a magazine fits a weapon with the same well.
    MagazineWell
);
string_id!(
    /// The kind of rig slot a magazine takes, such as `rifle` or `pistol`; a mod may name its own.
    SlotKind
);

/// What an item is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemClass {
    /// Fired or swung.
    Weapon,
    /// Used up.
    Consumable,
    /// Held and used, not used up.
    Tool,
    /// Worn or fitted, neither used up nor held: rigs and magazines.
    Gear,
}

impl fmt::Display for ItemClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Weapon => "weapon",
            Self::Consumable => "consumable",
            Self::Tool => "tool",
            Self::Gear => "gear",
        })
    }
}

/// Footprint in inventory cells, at least 1 by 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// Cells across.
    pub width: u8,
    /// Cells down.
    pub height: u8,
}

/// How an item wears, if it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    /// Neither wears nor is used up.
    Unchanging,
    /// Condition from 0 (worn out) to 100 (new).
    Condition(u8),
    /// A number of uses left.
    Uses(NonZeroU32),
}

impl Lifecycle {
    /// The wear a new item of this lifecycle starts with; `None` for an unchanging item.
    #[must_use]
    pub fn full(self) -> Option<Wear> {
        match self {
            Self::Unchanging => None,
            Self::Condition(condition) => Some(Wear::Condition(condition)),
            Self::Uses(uses) => Some(Wear::Uses(uses)),
        }
    }
}

/// How worn one carried unit is, of the kind its item's [`Lifecycle`] names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wear {
    /// Condition from 0 (worn out) to 100 (new).
    Condition(u8),
    /// A number of uses left.
    Uses(NonZeroU32),
}

impl Wear {
    /// Whether this wear is of the same kind as `full` and not above it.
    #[must_use]
    pub fn within(self, full: Wear) -> bool {
        match (self, full) {
            (Self::Condition(held), Self::Condition(top)) => held <= top,
            (Self::Uses(held), Self::Uses(top)) => held <= top,
            _ => false,
        }
    }
}

/// The round section of an item definition.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "RawRoundSpec")]
pub struct RoundSpec {
    /// Caliber of the round.
    pub caliber: Caliber,
    /// Speed at the muzzle, in m/s; above [`crate::MIN_SPEED`].
    pub muzzle_velocity: f32,
    /// Fraction of its velocity the round sheds per second, in 1/s; not negative.
    pub drag: f32,
    /// Damage of a hit arriving at the muzzle velocity; at least 1.
    pub damage: u32,
    /// Rounds in a full box of this round; at least 1.
    pub box_size: u32,
}

/// Why a round section was refused.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum RoundSpecError {
    /// The muzzle velocity is not a finite speed above the minimum.
    #[error("muzzle_velocity must be above {MIN_SPEED} m/s, got {0}")]
    MuzzleVelocity(f32),
    /// The drag is negative or not finite.
    #[error("drag must be 0 or more, got {0}")]
    Drag(f32),
    /// The damage is 0.
    #[error("damage must be at least 1, got {0}")]
    Damage(u32),
    /// The box size is 0.
    #[error("box_size must be at least 1, got {0}")]
    BoxSize(u32),
}

/// Unvalidated wire form of a [`RoundSpec`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRoundSpec {
    caliber: Caliber,
    muzzle_velocity: f32,
    drag: f32,
    damage: u32,
    box_size: u32,
}

impl TryFrom<RawRoundSpec> for RoundSpec {
    type Error = RoundSpecError;

    fn try_from(raw: RawRoundSpec) -> Result<Self, Self::Error> {
        if !(raw.muzzle_velocity.is_finite() && raw.muzzle_velocity > MIN_SPEED) {
            return Err(RoundSpecError::MuzzleVelocity(raw.muzzle_velocity));
        }
        if !(raw.drag.is_finite() && raw.drag >= 0.0) {
            return Err(RoundSpecError::Drag(raw.drag));
        }
        if raw.damage == 0 {
            return Err(RoundSpecError::Damage(raw.damage));
        }
        if raw.box_size == 0 {
            return Err(RoundSpecError::BoxSize(raw.box_size));
        }
        Ok(Self {
            caliber: raw.caliber,
            muzzle_velocity: raw.muzzle_velocity,
            drag: raw.drag,
            damage: raw.damage,
            box_size: raw.box_size,
        })
    }
}

impl RoundSpec {
    /// How the round flies and the damage it does at the muzzle.
    #[must_use]
    pub fn stats(&self) -> RoundStats {
        RoundStats {
            ballistics: Ballistics {
                muzzle_velocity: self.muzzle_velocity,
                drag: self.drag,
            },
            damage: self.damage,
        }
    }
}

/// The magazine section of an item definition.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MagazineSpec {
    /// The well it fits.
    pub well: MagazineWell,
    /// The caliber it takes.
    pub caliber: Caliber,
    /// The kind of rig slot it takes. A kind no rig defines is allowed: the magazine then
    /// fits no slot.
    pub slot: SlotKind,
    /// Rounds it holds.
    pub capacity: u32,
}

/// The rig section of an item definition.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RigSpec {
    /// How many magazine slots of each kind the rig carries; a kind left out has none. The
    /// rig's slots run in the order of the kind names (sorted, as the data loader keeps no
    /// file order), each kind's slots together.
    pub magazine_slots: BTreeMap<SlotKind, u32>,
}

/// The backpack section of an item definition: marks an item that goes in the backpack slot.
/// It holds nothing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackpackSpec {}

/// What an item does beyond being carried.
#[derive(Debug, Clone, PartialEq)]
pub enum ItemKind {
    /// A weapon.
    Weapon(FirearmDef),
    /// A magazine.
    Magazine(MagazineSpec),
    /// A round.
    Round(RoundSpec),
    /// A magazine rig.
    Rig(RigSpec),
    /// A backpack.
    Backpack(BackpackSpec),
    /// Nothing beyond its class, like a tool.
    Plain,
}

impl ItemKind {
    /// The class an item with this kind's section must have; `None` for a kind with no section.
    pub(crate) fn required_class(&self) -> Option<ItemClass> {
        match self {
            Self::Weapon(_) => Some(ItemClass::Weapon),
            Self::Magazine(_) | Self::Rig(_) | Self::Backpack(_) => Some(ItemClass::Gear),
            Self::Round(_) => Some(ItemClass::Consumable),
            Self::Plain => None,
        }
    }

    /// The data key of this kind's section; `None` for a kind with no section.
    fn section_name(&self) -> Option<&'static str> {
        match self {
            Self::Weapon(_) => Some("weapon"),
            Self::Magazine(_) => Some("magazine"),
            Self::Round(_) => Some("round"),
            Self::Rig(_) => Some("rig"),
            Self::Backpack(_) => Some("backpack"),
            Self::Plain => None,
        }
    }
}

/// One change a worn item makes to a stat.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemStat {
    /// The stat it changes.
    pub stat: Stat,
    /// How it changes it.
    pub verb: Verb,
}

/// Unvalidated wire form of an [`ItemStat`]: the stat and exactly one of `add`, `scale`, `cap`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawItemStat {
    stat: Stat,
    add: Option<f32>,
    scale: Option<f32>,
    cap: Option<f32>,
}

impl TryFrom<RawItemStat> for ItemStat {
    type Error = ItemDefError;

    fn try_from(raw: RawItemStat) -> Result<Self, Self::Error> {
        let stat = raw.stat;
        let refused = Err(ItemDefError::StatEntry { stat });
        let (verb, value, non_negative) = match (raw.add, raw.scale, raw.cap) {
            (Some(x), None, None) => (Verb::Add(x), x, false),
            (None, Some(x), None) => (Verb::Scale(x), x, true),
            (None, None, Some(x)) => (Verb::Cap(x), x, true),
            _ => return refused,
        };
        let valid = if non_negative {
            finite_non_negative(value)
        } else {
            value.is_finite()
        };
        if valid {
            Ok(Self { stat, verb })
        } else {
            refused
        }
    }
}

/// An item as defined in data.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "RawItemDef")]
pub struct ItemDef {
    /// The name screens show for the item; trimmed and not empty.
    pub name: String,
    /// What the item is for.
    pub class: ItemClass,
    /// Inventory footprint.
    pub size: Size,
    /// Wear or uses.
    pub lifecycle: Lifecycle,
    /// Mass in kilograms; finite and at least 0.
    pub weight: f32,
    /// What the item does.
    pub kind: ItemKind,
    /// What wearing the item does to the player's stats.
    pub stats: Vec<ItemStat>,
}

/// Whether `value` is a number that is 0 or more: not negative, `NaN` or infinite.
pub(crate) fn finite_non_negative(value: f32) -> bool {
    value.is_finite() && value >= 0.0
}

/// Why an item definition was refused.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum ItemDefError {
    /// The name is empty or only whitespace.
    #[error("name must not be blank")]
    EmptyName,
    /// The weight is negative or not finite.
    #[error("weight must be 0 kg or more, got {0}")]
    Weight(f32),
    /// Both lifecycle keys were given.
    #[error("an item has either a condition or uses, not both")]
    ConditionAndUses,
    /// Condition is a percentage.
    #[error("condition {condition} is over 100")]
    ConditionOver100 {
        /// The value given.
        condition: u8,
    },
    /// A side of the size was 0.
    #[error("size must be at least 1 by 1")]
    ZeroSize,
    /// A section that the item's class does not take.
    #[error("a {section} section does not belong on an item of class {class}")]
    SectionForClass {
        /// The section given.
        section: &'static str,
        /// The item's class.
        class: ItemClass,
    },
    /// More than one section was given.
    #[error("an item takes at most one section")]
    TwoSections,
    /// A stats entry that is not a stat with exactly one finite add, scale or cap.
    #[error("stats entry for {stat:?} is not exactly one finite add, scale or cap")]
    StatEntry {
        /// The entry's stat.
        stat: Stat,
    },
}

/// Unvalidated wire form of an [`ItemDef`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawItemDef {
    name: String,
    class: ItemClass,
    size: [u8; 2],
    condition: Option<u8>,
    uses: Option<NonZeroU32>,
    weight: f32,
    weapon: Option<FirearmDef>,
    magazine: Option<MagazineSpec>,
    round: Option<RoundSpec>,
    rig: Option<RigSpec>,
    backpack: Option<BackpackSpec>,
    #[serde(default)]
    stats: Vec<RawItemStat>,
}

impl RawItemDef {
    fn lifecycle(&self) -> Result<Lifecycle, ItemDefError> {
        match (self.condition, self.uses) {
            (Some(_), Some(_)) => Err(ItemDefError::ConditionAndUses),
            (Some(condition), None) if condition > 100 => {
                Err(ItemDefError::ConditionOver100 { condition })
            }
            (Some(condition), None) => Ok(Lifecycle::Condition(condition)),
            (None, Some(uses)) => Ok(Lifecycle::Uses(uses)),
            (None, None) => Ok(Lifecycle::Unchanging),
        }
    }
}

impl TryFrom<RawItemDef> for ItemDef {
    type Error = ItemDefError;

    fn try_from(raw: RawItemDef) -> Result<Self, Self::Error> {
        let name = raw.name.trim().to_owned();
        if name.is_empty() {
            return Err(ItemDefError::EmptyName);
        }
        let lifecycle = raw.lifecycle()?;
        if !finite_non_negative(raw.weight) {
            return Err(ItemDefError::Weight(raw.weight));
        }
        let [width, height] = raw.size;
        if width == 0 || height == 0 {
            return Err(ItemDefError::ZeroSize);
        }
        let stats = raw
            .stats
            .into_iter()
            .map(ItemStat::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        let class = raw.class;
        let mut sections = [
            raw.weapon.map(ItemKind::Weapon),
            raw.magazine.map(ItemKind::Magazine),
            raw.round.map(ItemKind::Round),
            raw.rig.map(ItemKind::Rig),
            raw.backpack.map(ItemKind::Backpack),
        ]
        .into_iter()
        .flatten();
        let kind = sections.next().unwrap_or(ItemKind::Plain);
        if sections.next().is_some() {
            return Err(ItemDefError::TwoSections);
        }
        if let (Some(needs), Some(section)) = (kind.required_class(), kind.section_name())
            && class != needs
        {
            return Err(ItemDefError::SectionForClass { section, class });
        }
        Ok(Self {
            name,
            class,
            size: Size { width, height },
            lifecycle,
            weight: raw.weight,
            kind,
            stats,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weapon::{FireBehaviour, FirearmDef, WeaponSlotKind};
    use serde_json::{Value, json};
    use std::num::NonZeroU32;

    fn parse(mut value: Value) -> Result<ItemDef, serde_json::Error> {
        if let Some(fields) = value.as_object_mut() {
            fields.entry("weight").or_insert(json!(1.0));
            fields.entry("name").or_insert(json!("Thing"));
        }
        serde_json::from_value(value)
    }

    /// One value of a hand-built item definition, so a weight JSON cannot write (NaN,
    /// infinity) still reaches the deserializer.
    enum Field {
        Text(&'static str),
        Size([u8; 2]),
        Float(f32),
        List(Vec<Field>),
        /// A stats entry: its stat and one verb key with a float value.
        Entry(&'static str, &'static str, f32),
    }

    impl<'de> serde::Deserializer<'de> for Field {
        type Error = serde::de::value::Error;

        fn deserialize_any<V: serde::de::Visitor<'de>>(
            self,
            visitor: V,
        ) -> Result<V::Value, Self::Error> {
            match self {
                Field::Text(text) => visitor.visit_str(text),
                Field::Size(size) => visitor
                    .visit_seq(serde::de::value::SeqDeserializer::<_, Self::Error>::new(
                        size.into_iter(),
                    )),
                Field::Float(float) => visitor.visit_f32(float),
                Field::List(items) => visitor
                    .visit_seq(serde::de::value::SeqDeserializer::<_, Self::Error>::new(
                        items.into_iter(),
                    )),
                Field::Entry(stat, key, value) => {
                    visitor.visit_map(serde::de::value::MapDeserializer::<_, Self::Error>::new(
                        [("stat", Field::Text(stat)), (key, Field::Float(value))].into_iter(),
                    ))
                }
            }
        }

        fn deserialize_option<V: serde::de::Visitor<'de>>(
            self,
            visitor: V,
        ) -> Result<V::Value, Self::Error> {
            visitor.visit_some(self)
        }

        fn deserialize_enum<V: serde::de::Visitor<'de>>(
            self,
            _name: &'static str,
            _variants: &'static [&'static str],
            visitor: V,
        ) -> Result<V::Value, Self::Error> {
            match self {
                Field::Text(text) => {
                    visitor.visit_enum(serde::de::value::StrDeserializer::<Self::Error>::new(text))
                }
                _ => Err(serde::de::Error::custom("only text names an enum variant")),
            }
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes
            byte_buf unit unit_struct newtype_struct seq tuple tuple_struct map
            struct identifier ignored_any
        }
    }

    impl serde::de::IntoDeserializer<'_, serde::de::value::Error> for Field {
        type Deserializer = Self;

        fn into_deserializer(self) -> Self {
            self
        }
    }

    /// The error text of a tool definition weighing `weight` kg, which JSON cannot always say.
    fn weight_error_text(weight: f32) -> String {
        let fields = [
            ("name", Field::Text("Thing")),
            ("class", Field::Text("tool")),
            ("size", Field::Size([1, 1])),
            ("weight", Field::Float(weight)),
        ];
        let definition = serde::de::value::MapDeserializer::<_, serde::de::value::Error>::new(
            fields.into_iter(),
        );

        ItemDef::deserialize(definition)
            .expect_err("the weight should be refused")
            .to_string()
            .to_lowercase()
    }

    /// The error text of a gear definition whose one stats entry gives `key` the float `value`
    /// on `stat`, which JSON cannot always say.
    fn stat_error_text(stat: &'static str, key: &'static str, value: f32) -> String {
        let fields = [
            ("name", Field::Text("Thing")),
            ("class", Field::Text("gear")),
            ("size", Field::Size([1, 1])),
            ("weight", Field::Float(1.0)),
            ("stats", Field::List(vec![Field::Entry(stat, key, value)])),
        ];
        let definition = serde::de::value::MapDeserializer::<_, serde::de::value::Error>::new(
            fields.into_iter(),
        );

        ItemDef::deserialize(definition)
            .expect_err("the non-finite verb should be refused")
            .to_string()
            .to_lowercase()
    }

    fn weapon_section() -> Value {
        json!({
            "well": "rifle",
            "slot": "long_gun",
            "draw_ticks": 0,
            "fire": "semi_auto",
            "cooldown_ticks": 6,
            "remove_ticks": 45,
            "seat_ticks": 75,
            "muzzle": { "side": 0.10, "down": 0.29, "forward": 0.87 },
            "charge_ticks": 30,
            "check_ticks": 54,
            "check_look_at": 0.6
        })
    }

    fn round_section(muzzle_velocity: Value, drag: Value) -> Value {
        json!({
            "caliber": "5.56x45", "muzzle_velocity": muzzle_velocity, "drag": drag, "damage": 30,
            "box_size": 20
        })
    }

    fn round_error(round: Value) -> String {
        error_text(json!({"class": "consumable", "size": [1, 1], "round": round}))
    }

    fn error_text(value: Value) -> String {
        parse(value)
            .expect_err("the definition should be refused")
            .to_string()
            .to_lowercase()
    }

    #[test]
    fn a_tool_loads_with_the_tool_class_and_no_section() {
        let item = parse(json!({"class": "tool", "size": [1, 3], "condition": 100}))
            .expect("a tool needs no section");

        assert_eq!(item.class, ItemClass::Tool);
        assert_eq!(
            item.size,
            Size {
                width: 1,
                height: 3
            }
        );
        assert_eq!(item.lifecycle, Lifecycle::Condition(100));
        assert!(matches!(item.kind, ItemKind::Plain), "{:?}", item.kind);
    }

    #[test]
    fn an_item_with_condition_and_uses_is_refused() {
        let text = error_text(json!({
            "class": "tool", "size": [1, 1], "condition": 50, "uses": 3
        }));

        assert!(text.contains("condition"), "{text}");
        assert!(text.contains("uses"), "{text}");
    }

    #[test]
    fn condition_alone_and_uses_alone_are_each_accepted() {
        let worn = parse(json!({"class": "tool", "size": [1, 1], "condition": 0}))
            .expect("condition 0 is a valid, fully worn item");
        let limited = parse(json!({"class": "consumable", "size": [1, 1], "uses": 1}))
            .expect("one use is valid");
        let plain = parse(json!({"class": "tool", "size": [1, 1]}))
            .expect("neither condition nor uses is valid");

        assert_eq!(worn.lifecycle, Lifecycle::Condition(0));
        assert_eq!(limited.lifecycle, Lifecycle::Uses(NonZeroU32::MIN));
        assert_eq!(plain.lifecycle, Lifecycle::Unchanging);
    }

    #[test]
    fn a_condition_of_100_is_accepted_and_101_is_refused() {
        let top = parse(json!({"class": "tool", "size": [1, 1], "condition": 100}));
        let text = error_text(json!({"class": "tool", "size": [1, 1], "condition": 101}));

        assert_eq!(
            top.expect("100 is the top").lifecycle,
            Lifecycle::Condition(100)
        );
        assert!(text.contains("100"), "{text}");
    }

    #[test]
    fn zero_uses_are_refused() {
        let result = parse(json!({"class": "consumable", "size": [1, 1], "uses": 0}));

        assert!(result.is_err(), "{result:?}");
    }

    #[test]
    fn a_zero_width_or_height_is_refused() {
        for size in [json!([0, 1]), json!([1, 0]), json!([0, 0])] {
            let text = error_text(json!({"class": "tool", "size": size}));

            assert!(text.contains("size"), "{size}: {text}");
        }
    }

    #[test]
    fn a_missing_class_or_size_is_refused() {
        assert!(parse(json!({"size": [1, 1]})).is_err());
        assert!(parse(json!({"class": "tool"})).is_err());
    }

    #[test]
    fn an_unknown_class_or_field_is_refused() {
        let class = error_text(json!({"class": "ammo", "size": [1, 1]}));
        let field = error_text(json!({"class": "tool", "size": [1, 1], "wieght": 2}));

        assert!(class.contains("ammo"), "{class}");
        assert!(field.contains("wieght"), "{field}");
    }

    #[test]
    fn a_weapon_section_loads_the_rifle_definition_with_its_well() {
        let item = parse(json!({
            "class": "weapon", "size": [2, 5], "condition": 100, "weapon": weapon_section()
        }))
        .expect("a weapon with a weapon section loads");

        assert_eq!(item.class, ItemClass::Weapon);
        let ItemKind::Weapon(rifle) = item.kind else {
            panic!("expected a weapon kind, got {:?}", item.kind);
        };
        assert_eq!(
            rifle,
            FirearmDef {
                slot: WeaponSlotKind::LongGun,
                draw_ticks: 0,
                one_handed: false,
                well: MagazineWell::new("rifle"),
                fire: FireBehaviour::SemiAuto,
                cooldown_ticks: 6,
                remove_ticks: 45,
                seat_ticks: 75,
                charge_ticks: 30,
                check_ticks: 54,
                check_look_at: crate::weapon::CheckLookAt::try_from(0.6).unwrap(),
                muzzle_velocity_factor: crate::weapon::VelocityFactor::default(),
                muzzle: crate::muzzle::MuzzleOffset::new(0.10, 0.29, 0.87).unwrap(),
            }
        );
    }

    fn weapon_of(section: Value) -> FirearmDef {
        let item = parse(json!({
            "class": "weapon", "size": [1, 2], "condition": 100, "weapon": section
        }))
        .expect("a weapon with a weapon section loads");
        let ItemKind::Weapon(def) = item.kind else {
            panic!("expected a weapon kind, got {:?}", item.kind);
        };
        def
    }

    #[test]
    fn the_pistol_is_one_handed_and_the_rifle_is_not() {
        let pistol = weapon_of(json!({
            "well": "pistol", "fire": "semi_auto", "cooldown_ticks": 4, "remove_ticks": 24, "seat_ticks": 36,
            "charge_ticks": 15, "slot": "sidearm", "draw_ticks": 20, "one_handed": true,
            "check_ticks": 54, "check_look_at": 0.6,
            "muzzle": { "side": 0.10, "down": 0.20, "forward": 0.5 }
        }));
        let rifle = weapon_of(json!({
            "well": "rifle", "fire": "semi_auto", "cooldown_ticks": 6, "remove_ticks": 45, "seat_ticks": 75,
            "charge_ticks": 30, "slot": "long_gun", "draw_ticks": 40,
            "check_ticks": 54, "check_look_at": 0.6,
            "muzzle": { "side": 0.10, "down": 0.29, "forward": 0.87 }
        }));

        assert!(pistol.one_handed);
        assert_eq!(pistol.slot, WeaponSlotKind::Sidearm);
        assert_eq!(pistol.draw_ticks, 20);
        assert!(!rifle.one_handed, "the flag defaults to false");
        assert_eq!(rifle.slot, WeaponSlotKind::LongGun);
        assert_eq!(rifle.draw_ticks, 40);
    }

    #[test]
    fn a_magazine_section_loads_well_caliber_and_capacity() {
        let item = parse(json!({
            "class": "gear", "size": [1, 2],
            "magazine": {"well": "rifle", "caliber": "5.56x45", "capacity": 30, "slot": "rifle"}
        }))
        .expect("gear with a magazine section loads");

        let ItemKind::Magazine(spec) = item.kind else {
            panic!("expected a magazine kind, got {:?}", item.kind);
        };
        assert_eq!(
            spec,
            MagazineSpec {
                well: MagazineWell::new("rifle"),
                caliber: Caliber::new("5.56x45"),
                slot: SlotKind::new("rifle"),
                capacity: 30,
            }
        );
    }

    #[test]
    fn a_round_section_loads_its_caliber() {
        let item = parse(json!({
            "class": "consumable", "size": [1, 1],
            "round": round_section(json!(940.0), json!(1.0))
        }))
        .expect("a consumable with a round section loads");

        let ItemKind::Round(spec) = item.kind else {
            panic!("expected a round kind, got {:?}", item.kind);
        };
        assert_eq!(spec.caliber, Caliber::new("5.56x45"));
        assert_eq!(spec.muzzle_velocity, 940.0);
        assert_eq!(spec.drag, 1.0);
    }

    #[test]
    fn a_round_without_muzzle_velocity_is_refused_naming_the_field() {
        let text = round_error(json!({"caliber": "5.56x45", "drag": 1.0}));

        assert!(text.contains("muzzle_velocity"), "{text}");
    }

    #[test]
    fn a_round_without_drag_is_refused_naming_the_field() {
        let text = round_error(json!({"caliber": "5.56x45", "muzzle_velocity": 940.0}));

        assert!(text.contains("drag"), "{text}");
    }

    #[test]
    fn a_round_section_loads_its_damage() {
        for damage in [45, 1] {
            let item = parse(json!({
                "class": "consumable", "size": [1, 1],
                "round": {
                    "caliber": "5.56x45", "muzzle_velocity": 940.0, "drag": 1.0, "damage": damage,
                    "box_size": 20
                }
            }))
            .unwrap_or_else(|e| panic!("a round with damage {damage} loads: {e}"));

            let ItemKind::Round(spec) = item.kind else {
                panic!("expected a round kind, got {:?}", item.kind);
            };
            assert_eq!(spec.damage, damage);
        }
    }

    #[test]
    fn a_round_without_damage_is_refused_naming_the_field() {
        let text = round_error(json!({
            "caliber": "5.56x45", "muzzle_velocity": 940.0, "drag": 1.0
        }));

        assert!(text.contains("damage"), "{text}");
    }

    #[test]
    fn a_round_with_damage_0_is_refused_naming_the_field() {
        let text = round_error(json!({
            "caliber": "5.56x45", "muzzle_velocity": 940.0, "drag": 1.0, "damage": 0,
            "box_size": 20
        }));

        assert!(text.contains("damage must be at least 1, got 0"), "{text}");
    }

    #[test]
    fn a_round_with_a_muzzle_velocity_of_0_is_refused_naming_the_field() {
        let text = round_error(round_section(json!(0.0), json!(1.0)));

        assert!(text.contains("muzzle_velocity"), "{text}");
        assert!(text.contains("above 100"), "{text}");
    }

    #[test]
    fn a_round_with_negative_drag_is_refused_naming_the_field() {
        let text = round_error(round_section(json!(940.0), json!(-0.5)));

        assert!(text.contains("drag"), "{text}");
        assert!(text.contains("-0.5"), "{text}");
    }

    #[test]
    fn a_round_at_the_minimum_speed_is_refused_naming_the_field() {
        let text = round_error(round_section(json!(100.0), json!(1.0)));

        assert!(text.contains("muzzle_velocity"), "{text}");
        let above = parse(json!({
            "class": "consumable", "size": [1, 1],
            "round": round_section(json!(100.5), json!(1.0))
        }));
        assert!(above.is_ok(), "{above:?}");
    }

    #[test]
    fn a_round_with_drag_0_is_accepted() {
        let item = parse(json!({
            "class": "consumable", "size": [1, 1],
            "round": round_section(json!(940.0), json!(0.0))
        }))
        .expect("a round that never slows is valid");

        let ItemKind::Round(spec) = item.kind else {
            panic!("expected a round kind, got {:?}", item.kind);
        };
        assert_eq!(spec.drag, 0.0);
    }

    #[test]
    fn a_rig_section_loads_its_magazine_slots() {
        let item = parse(json!({
            "class": "gear", "size": [3, 2], "rig": {"magazine_slots": {"rifle": 3}}
        }))
        .expect("gear with a rig section loads");

        let ItemKind::Rig(spec) = item.kind else {
            panic!("expected a rig kind, got {:?}", item.kind);
        };
        assert_eq!(
            spec,
            RigSpec {
                magazine_slots: BTreeMap::from([(SlotKind::new("rifle"), 3)])
            }
        );
    }

    #[test]
    fn a_section_that_disagrees_with_the_class_is_refused() {
        let cases = [
            ("gear", "weapon", weapon_section()),
            (
                "weapon",
                "magazine",
                json!({"well": "w", "caliber": "c", "capacity": 1, "slot": "s"}),
            ),
            ("gear", "round", round_section(json!(940.0), json!(1.0))),
            ("consumable", "rig", json!({"magazine_slots": {"rifle": 1}})),
            ("tool", "rig", json!({"magazine_slots": {"rifle": 1}})),
        ];
        for (class, section, body) in cases {
            let mut value = json!({"class": class, "size": [1, 1]});
            value[section] = body;

            let text = error_text(value);

            assert!(text.contains(section), "{class}/{section}: {text}");
            assert!(text.contains(class), "{class}/{section}: {text}");
        }
    }

    #[test]
    fn two_sections_on_one_item_are_refused() {
        let result = parse(json!({
            "class": "gear", "size": [1, 1],
            "magazine": {"well": "rifle", "caliber": "5.56x45", "capacity": 30, "slot": "rifle"},
            "rig": {"magazine_slots": {"rifle": 3}}
        }));

        assert!(result.is_err(), "{result:?}");
    }

    #[test]
    fn an_unknown_section_key_inside_a_section_is_refused() {
        let text = error_text(json!({
            "class": "gear", "size": [1, 1], "rig": {"magazine_slots": {"rifle": 3}, "slotz": 1}
        }));

        assert!(text.contains("slotz"), "{text}");
    }

    #[test]
    fn a_class_without_a_section_is_plain() {
        for class in ["weapon", "consumable", "tool", "gear"] {
            let item = parse(json!({"class": class, "size": [1, 1]}))
                .unwrap_or_else(|e| panic!("{class} without a section should load: {e}"));

            assert!(matches!(item.kind, ItemKind::Plain), "{class}");
        }
    }

    #[test]
    fn an_item_without_weight_is_refused() {
        let result = serde_json::from_value::<ItemDef>(
            json!({"name": "Thing", "class": "tool", "size": [1, 1]}),
        );

        let text = result
            .expect_err("an item with no weight is refused")
            .to_string();
        assert!(text.contains("weight"), "{text}");
    }

    #[test]
    fn a_negative_or_non_finite_weight_is_refused() {
        let negative = parse(json!({"class": "tool", "size": [1, 1], "weight": -0.5}))
            .expect_err("a negative weight is refused")
            .to_string();
        let texts = [
            weight_error_text(f32::NAN),
            weight_error_text(f32::INFINITY),
            weight_error_text(f32::NEG_INFINITY),
        ];

        assert!(negative.contains("weight"), "{negative}");
        assert!(negative.contains("-0.5"), "{negative}");
        for text in texts {
            assert!(text.contains("weight"), "{text}");
        }
    }

    #[test]
    fn a_weight_of_0_or_more_is_kept() {
        let none = parse(json!({"class": "tool", "size": [1, 1], "weight": 0.0}))
            .expect("a weightless item is valid");
        let some = parse(json!({"class": "tool", "size": [1, 1], "weight": 2.5}))
            .expect("a positive weight is valid");

        assert_eq!(none.weight, 0.0);
        assert_eq!(some.weight, 2.5);
    }

    #[test]
    fn a_backpack_section_needs_class_gear() {
        for class in ["weapon", "consumable", "tool"] {
            let text = error_text(json!({"class": class, "size": [1, 1], "backpack": {}}));

            assert!(text.contains("backpack"), "{class}: {text}");
            assert!(text.contains(class), "{class}: {text}");
        }
        let item = parse(json!({"class": "gear", "size": [3, 3], "backpack": {}}))
            .expect("gear with a backpack section loads");

        assert!(
            matches!(item.kind, ItemKind::Backpack(_)),
            "{:?}",
            item.kind
        );
    }

    #[test]
    fn a_backpack_section_with_a_key_is_refused() {
        let text = error_text(json!({
            "class": "gear", "size": [3, 3], "backpack": {"slots": 4}
        }));

        assert!(text.contains("slots"), "{text}");
    }

    fn rig_spec_of(slots: Value) -> RigSpec {
        let item = parse(json!({
            "class": "gear", "size": [3, 2], "rig": {"magazine_slots": slots}
        }))
        .expect("gear with a rig section loads");
        let ItemKind::Rig(spec) = item.kind else {
            panic!("expected a rig kind, got {:?}", item.kind);
        };
        spec
    }

    #[test]
    fn a_rig_lists_slots_by_kind() {
        let spec = rig_spec_of(json!({"rifle": 3, "pistol": 1}));

        let mut rig = crate::rig::Rig::new(ItemId::new("rig"), &spec);

        assert_eq!(rig.slots().len(), 4);
        let pistol = crate::test_support::mag_in_slot("p", "pistol", "pistol");
        let rifle = |name| crate::test_support::mag_in_slot(name, "rifle", "rifle");
        assert_eq!(rig.stow(pistol.clone()), Ok(0), "pistol sorts before rifle");
        assert_eq!(
            rig.stow(pistol),
            Err(crate::test_support::mag_in_slot("p", "pistol", "pistol"))
        );
        assert_eq!(rig.stow(rifle("a")), Ok(1));
        assert_eq!(rig.stow(rifle("b")), Ok(2));
        assert_eq!(rig.stow(rifle("c")), Ok(3));
    }

    #[test]
    fn a_kind_left_out_of_the_rig_has_no_slots() {
        let spec = rig_spec_of(json!({"rifle": 2}));

        let mut rig = crate::rig::Rig::new(ItemId::new("rig"), &spec);

        assert_eq!(rig.slots().len(), 2);
        let pistol = crate::test_support::mag_in_slot("p", "pistol", "pistol");
        assert_eq!(rig.stow(pistol.clone()), Err(pistol));
    }

    #[test]
    fn a_rig_with_an_empty_slot_table_has_no_slots_and_refuses_every_magazine() {
        let spec = rig_spec_of(json!({}));
        let mut rig = crate::rig::Rig::new(ItemId::new("rig"), &spec);
        let rifle = crate::test_support::mag_in_slot("m", "rifle", "rifle");

        assert!(rig.slots().is_empty());
        assert_eq!(rig.stow(rifle.clone()), Err(rifle));
    }

    #[test]
    fn a_rig_with_a_bare_slot_count_is_refused() {
        let result = parse(json!({
            "class": "gear", "size": [3, 2], "rig": {"magazine_slots": 3}
        }));

        assert!(result.is_err(), "{result:?}");
    }

    #[test]
    fn a_magazine_section_loads_the_kind_of_slot_it_takes() {
        let item = parse(json!({
            "class": "gear", "size": [1, 2],
            "magazine": {"well": "rifle", "caliber": "5.56x45", "capacity": 30, "slot": "belt"}
        }))
        .expect("a magazine naming a kind no rig defines still loads");
        let ItemKind::Magazine(spec) = item.kind else {
            panic!("expected a magazine kind, got {:?}", item.kind);
        };

        let magazine = crate::magazine::Magazine::empty(ItemId::new("m"), &spec);
        let mut rig = crate::rig::Rig::new(
            ItemId::new("rig"),
            &rig_spec_of(json!({"rifle": 1, "pistol": 1})),
        );

        assert_eq!(rig.stow(magazine.clone()), Err(magazine), "it fits no slot");
    }

    #[test]
    fn a_magazine_without_a_slot_kind_is_refused() {
        let text = error_text(json!({
            "class": "gear", "size": [1, 2],
            "magazine": {"well": "rifle", "caliber": "5.56x45", "capacity": 30}
        }));

        assert!(text.contains("slot"), "{text}");
    }

    fn pack_with_stats(stats: Value) -> Value {
        json!({"class": "gear", "size": [3, 3], "backpack": {}, "stats": stats})
    }

    #[test]
    fn a_stats_entry_loads_its_stat_and_verb() {
        let item = parse(pack_with_stats(json!([
            {"stat": "carry_capacity", "add": 10.0},
            {"stat": "carry_capacity", "scale": 1.2},
            {"stat": "movement_speed", "cap": 0.5},
        ])))
        .expect("each entry names a stat and one verb");

        assert_eq!(
            item.stats,
            [
                ItemStat {
                    stat: Stat::CarryCapacity,
                    verb: Verb::Add(10.0)
                },
                ItemStat {
                    stat: Stat::CarryCapacity,
                    verb: Verb::Scale(1.2)
                },
                ItemStat {
                    stat: Stat::MovementSpeed,
                    verb: Verb::Cap(0.5)
                },
            ]
        );
    }

    #[test]
    fn an_entry_with_no_verb_or_two_verbs_is_refused_naming_the_stat() {
        let entries = [
            (json!({"stat": "carry_capacity"}), "carry"),
            (
                json!({"stat": "stamina", "add": 1.0, "scale": 2.0}),
                "stamina",
            ),
        ];
        for (entry, named) in entries {
            let text = error_text(pack_with_stats(json!([entry])));

            assert!(text.contains(named), "{entry}: {text}");
        }
    }

    #[test]
    fn a_non_finite_add_scale_or_cap_is_refused_naming_the_stat() {
        for key in ["add", "scale", "cap"] {
            for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let text = stat_error_text("movement_speed", key, value);

                assert!(text.contains("movement"), "{key} {value}: {text}");
            }
        }
    }

    #[test]
    fn a_negative_scale_or_cap_is_refused_and_a_negative_add_is_kept() {
        for entry in [
            json!({"stat": "movement_speed", "scale": -0.5}),
            json!({"stat": "movement_speed", "cap": -1.0}),
        ] {
            let result = parse(pack_with_stats(json!([entry])));

            assert!(result.is_err(), "{entry} was accepted");
        }
        let item = parse(pack_with_stats(json!([
            {"stat": "movement_speed", "add": -0.1}
        ])))
        .expect("a penalty is a negative add");

        assert_eq!(item.stats[0].verb, Verb::Add(-0.1));
    }

    #[test]
    fn an_unknown_stat_or_key_in_an_entry_is_refused() {
        let stat = error_text(pack_with_stats(json!([{"stat": "luck", "add": 1.0}])));
        let key = error_text(pack_with_stats(json!([
            {"stat": "stamina", "add": 1.0, "mul": 2.0}
        ])));

        assert!(stat.contains("luck"), "{stat}");
        assert!(key.contains("mul"), "{key}");
    }

    #[test]
    fn a_round_without_box_size_or_with_0_is_refused_naming_the_field() {
        let missing = round_error(json!({
            "caliber": "5.56x45", "muzzle_velocity": 940.0, "drag": 1.0, "damage": 30
        }));
        let zero = round_error(json!({
            "caliber": "5.56x45", "muzzle_velocity": 940.0, "drag": 1.0, "damage": 30,
            "box_size": 0
        }));

        assert!(missing.contains("box_size"), "{missing}");
        assert!(zero.contains("box_size"), "{zero}");
        assert!(zero.contains("at least 1"), "{zero}");
    }

    #[test]
    fn a_round_section_loads_its_box_size() {
        for box_size in [1, 20] {
            let item = parse(json!({
                "class": "consumable", "size": [1, 1],
                "round": {
                    "caliber": "5.56x45", "muzzle_velocity": 940.0, "drag": 1.0, "damage": 30,
                    "box_size": box_size
                }
            }))
            .unwrap_or_else(|e| panic!("a round with box_size {box_size} loads: {e}"));

            let ItemKind::Round(spec) = item.kind else {
                panic!("expected a round kind, got {:?}", item.kind);
            };
            assert_eq!(spec.box_size, box_size);
        }
    }

    #[test]
    fn an_item_without_a_name_is_refused() {
        let result = serde_json::from_value::<ItemDef>(
            json!({"class": "tool", "size": [1, 1], "weight": 1.0}),
        );

        let text = result
            .expect_err("an item with no name is refused")
            .to_string();
        assert!(text.contains("name"), "{text}");
    }

    #[test]
    fn a_blank_name_is_refused() {
        for name in ["", "   ", "\t"] {
            let result = parse(json!({"name": name, "class": "tool", "size": [1, 1]}));

            let text = result
                .expect_err("a blank name is refused")
                .to_string()
                .to_lowercase();
            assert!(text.contains("name"), "{name:?}: {text}");
        }
    }

    #[test]
    fn a_name_keeps_its_inner_spacing() {
        let item = parse(json!({"name": " Small  backpack ", "class": "tool", "size": [1, 1]}))
            .expect("a name with inner spaces is valid");

        assert_eq!(item.name, "Small  backpack");
    }

    #[test]
    fn a_name_of_only_unicode_whitespace_is_refused_as_blank() {
        for name in ["\u{00A0}", "\u{2003}\u{3000}", "\u{00A0} \t"] {
            let result = parse(json!({"name": name, "class": "tool", "size": [1, 1]}));

            let text = result
                .expect_err("a blank name is refused")
                .to_string()
                .to_lowercase();
            assert!(text.contains("name"), "{name:?}: {text}");
        }
    }

    #[test]
    fn a_name_is_kept_trimmed() {
        let item = parse(json!({"name": "  Chest rig ", "class": "tool", "size": [1, 1]}))
            .expect("a padded name is valid");

        assert_eq!(item.name, "Chest rig");
    }

    fn uses(count: u32) -> Wear {
        Wear::Uses(NonZeroU32::new(count).expect("a test uses count is not zero"))
    }

    #[test]
    fn a_lifecycle_has_a_full_wear() {
        let unchanging = Lifecycle::Unchanging.full();
        let new_condition = Lifecycle::Condition(100).full();
        let three_uses = Lifecycle::Uses(NonZeroU32::new(3).unwrap()).full();
        let one_use = Lifecycle::Uses(NonZeroU32::MIN).full();

        assert_eq!(unchanging, None);
        assert_eq!(new_condition, Some(Wear::Condition(100)));
        assert_eq!(three_uses, Some(uses(3)));
        assert_eq!(one_use, Some(uses(1)));
    }

    #[test]
    fn a_wear_is_within_its_full_value_up_to_the_boundary_and_never_across_kinds() {
        assert!(Wear::Condition(100).within(Wear::Condition(100)));
        assert!(Wear::Condition(0).within(Wear::Condition(100)));
        assert!(!Wear::Condition(101).within(Wear::Condition(100)));
        assert!(uses(3).within(uses(3)));
        assert!(uses(1).within(uses(3)));
        assert!(!uses(4).within(uses(3)));
        assert!(!Wear::Condition(1).within(uses(3)));
        assert!(!uses(1).within(Wear::Condition(100)));
    }

    fn any_wear() -> impl proptest::strategy::Strategy<Value = Wear> {
        use proptest::strategy::Strategy;
        proptest::prop_oneof![
            proptest::prelude::any::<u8>().prop_map(Wear::Condition),
            (1..=u32::MAX).prop_map(uses),
        ]
    }

    proptest::proptest! {
        #[test]
        fn wear_within_full_is_total(a in any_wear(), b in any_wear(), c in any_wear()) {
            let same_kind = std::mem::discriminant(&a) == std::mem::discriminant(&b);

            proptest::prop_assert!(a.within(a));
            if same_kind {
                proptest::prop_assert!(a.within(b) || b.within(a));
            } else {
                proptest::prop_assert!(!a.within(b));
                proptest::prop_assert!(!b.within(a));
            }
            if a.within(b) && b.within(c) {
                proptest::prop_assert!(a.within(c));
            }
        }
    }
}
