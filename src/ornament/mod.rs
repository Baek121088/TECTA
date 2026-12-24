//! Ornaments: the made parts of a building that have settings of their own,
//! as spires, flying buttresses, rib vaults and tracery windows. One is a
//! mass that keeps its settings, as a stair does: it comes from the asset
//! library, and its panel edits the selected one, rebuilding the solid. A
//! direct face edit turns it into a free mass.
//!
//! Every part is made of closed pieces. Pieces may run into each other
//! (ribs at a springing, bars of tracery), as the stones they stand for are
//! cut from one block.

use bevy::prelude::*;

use crate::history::{Change, History, HistoryRequest, Transaction};
use crate::mass::{FaceRef, Mass, MassEdit, Target};
use crate::modules::MirrorAxis;
use crate::scene::ObjectId;
use crate::selection::Selected;
use crate::solid::Solid;
use crate::walls::EditorTool;

mod balcony;
mod buttress;
mod carving;
mod dome;
mod french;
pub mod joinery;
mod kit;
mod picture;
pub(crate) mod place;
mod shape;
mod shop;
mod skyline;
mod spire;
#[cfg(test)]
mod tests;
mod vault;
mod window;

pub use balcony::{Balcony, BalconyStyle};
pub use buttress::FlyingButtress;
pub use carving::{Console, Cornice, Garland};
pub use dome::SlateDome;
pub use french::{Dormer, FrenchWindow};
pub(crate) use place::{Carried, Carry, carry};
pub use shop::{Awning, ShopArch, SignBand};
pub use skyline::{ChimneyStack, Clock};
pub use spire::Spire;
pub use vault::RibVault;
pub use window::{Tracery, TraceryKind};

/// How a setting is shown and rounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Metres,
    Degrees,
    /// A plain ratio.
    Ratio,
    Count,
    Switch,
    Choice(&'static [&'static str]),
}

/// One setting of a part: the bar, the project file and scripts all go by
/// this table. Keys are saved in projects: never rename one.
#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub kind: Kind,
    pub min: f32,
    pub max: f32,
}

trait Value: Copy {
    fn number(self) -> f32;
    fn of(number: f32) -> Self;
}
impl Value for f32 {
    fn number(self) -> f32 {
        self
    }
    fn of(number: f32) -> Self {
        number
    }
}
impl Value for u32 {
    fn number(self) -> f32 {
        self as f32
    }
    fn of(number: f32) -> Self {
        number.round() as u32
    }
}
impl Value for bool {
    fn number(self) -> f32 {
        f32::from(u8::from(self))
    }
    fn of(number: f32) -> Self {
        number >= 0.5
    }
}

/// A settings struct with its defaults and its table of [`Param`]s.
macro_rules! part {
    ($(#[$meta:meta])* $name:ident {
        $($field:ident: $ty:ty = $default:expr, $kind:expr, $min:literal..=$max:literal, $label:literal, $hint:literal;)+
    }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $name {
            $(#[doc = $hint] pub $field: $ty,)+
        }
        impl Default for $name {
            fn default() -> Self {
                Self { $($field: $default,)+ }
            }
        }
        impl $name {
            pub const PARAMS: &'static [$crate::ornament::Param] = &[
                $($crate::ornament::Param {
                    key: stringify!($field),
                    label: $label,
                    hint: $hint,
                    kind: $kind,
                    min: $min as f32,
                    max: $max as f32,
                },)+
            ];
            pub(super) fn numbers(&self) -> Vec<f32> {
                vec![$($crate::ornament::Value::number(self.$field),)+]
            }
            /// Settings from numbers in table order, each put in its range.
            pub(super) fn from_numbers(numbers: &[f32]) -> Self {
                let mut at = Self::PARAMS
                    .iter()
                    .zip(numbers)
                    .map(|(p, v)| v.clamp(p.min, p.max));
                let old = Self::default();
                Self { $($field: at.next().map_or(old.$field, $crate::ornament::Value::of),)+ }
            }
        }
    };
}
use part;

/// The colour that leaves a material as it is.
const PLAIN: [f32; 4] = [1.0; 4];

/// One closed piece of a part.
struct Piece {
    solid: Solid,
    /// Set on pieces that take the second material, with the colour they
    /// show over it; `None` for the first.
    second: Option<[f32; 4]>,
}

impl Piece {
    fn stone(solid: Solid) -> Self {
        Self {
            solid,
            second: None,
        }
    }
}

macro_rules! parts {
    ($($case:ident($ty:ident), $label:literal;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum OrnamentKind { $($case,)+ }

        impl OrnamentKind {
            pub const ALL: [Self; [$($label),+].len()] = [$(Self::$case,)+];
            pub fn label(self) -> &'static str {
                match self { $(Self::$case => $label,)+ }
            }
            /// The name projects and scripts use; never rename one.
            pub fn key(self) -> &'static str {
                match self { $(Self::$case => stringify!($case),)+ }
            }
            pub fn params(self) -> &'static [Param] {
                match self { $(Self::$case => <$ty>::PARAMS,)+ }
            }
            pub fn part(self) -> Ornament {
                match self { $(Self::$case => Ornament::$case(<$ty>::default()),)+ }
            }
        }

        /// An ornament's settings.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum Ornament { $($case($ty),)+ }

        impl Ornament {
            pub fn kind(&self) -> OrnamentKind {
                match self { $(Self::$case(_) => OrnamentKind::$case,)+ }
            }
            /// The settings as numbers, in the order of [`OrnamentKind::params`].
            pub fn numbers(&self) -> Vec<f32> {
                match self { $(Self::$case(p) => p.numbers(),)+ }
            }
            pub fn from_numbers(kind: OrnamentKind, numbers: &[f32]) -> Self {
                match kind { $(OrnamentKind::$case => Self::$case(<$ty>::from_numbers(numbers)),)+ }
            }
            fn pieces(&self) -> Vec<Piece> {
                match self { $(Self::$case(p) => p.pieces(),)+ }
            }
            /// Its outline in plan and its height, for the drawing preview.
            pub fn footprint(&self) -> (Vec<Vec2>, f32) {
                match self { $(Self::$case(p) => p.footprint(),)+ }
            }
            /// Resized to a drag of `d` over the floor: how far its origin
            /// lies along the drag (0 start, 1 end) and its turn about +Y.
            fn dragged(self, d: Vec2) -> (Self, f32, f32) {
                match self { $(Self::$case(p) => {
                    let (p, at, turn) = p.dragged(d);
                    (Self::$case(p), at, turn)
                })+ }
            }
        }
        $(impl From<$ty> for Ornament {
            fn from(part: $ty) -> Self {
                Self::$case(part)
            }
        })+
    };
}
parts! {
    Spire(Spire), "Spire";
    Buttress(FlyingButtress), "Flying buttress";
    Vault(RibVault), "Rib vault";
    Window(Tracery), "Tracery window";
    Balcony(Balcony), "Balcony";
    FrenchWindow(FrenchWindow), "French window";
    Dormer(Dormer), "Stone dormer";
    Dome(SlateDome), "Slate dome";
    Cornice(Cornice), "Cornice";
    Console(Console), "Console";
    Garland(Garland), "Garland";
    ShopArch(ShopArch), "Shop arch";
    Awning(Awning), "Awning";
    SignBand(SignBand), "Sign band";
    Chimney(ChimneyStack), "Chimney stack";
    Clock(Clock), "Clock";
}

impl Ornament {
    /// The part with every setting inside its range.
    pub fn clamped(self) -> Self {
        Self::from_numbers(self.kind(), &self.numbers())
    }

    /// Changes one setting by its key; `false` if there is no such setting.
    pub fn set(&mut self, key: &str, number: f32) -> bool {
        let params = self.kind().params();
        let Some(i) = params.iter().position(|p| p.key == key) else {
            return false;
        };
        let mut numbers = self.numbers();
        numbers[i] = number;
        *self = Self::from_numbers(self.kind(), &numbers);
        true
    }

    /// The part as a mass on `level`. Its origin is where it stands: the
    /// centre of a spire's foot, the foot of the wall a flying buttress
    /// leans on (it reaches along +Z), the middle of a vault at springing
    /// height, the middle of a window's sill (it faces along Z).
    pub fn build(self, level: u64) -> Mass {
        let part = self.clamped();
        let mut mass = Mass {
            level,
            ornament: Some(part),
            ..default()
        };
        for piece in part.pieces() {
            let base = mass.vertices.len() as u32;
            let (vertices, faces) = piece.solid;
            mass.vertices.extend(vertices);
            mass.faces.extend(
                faces
                    .into_iter()
                    .map(|f| f.into_iter().map(|i| i + base).collect()),
            );
        }
        mass
    }

    /// What the second material is for, in the parts that have one.
    pub fn second(&self) -> Option<&'static str> {
        match self {
            Self::Window(w) if w.glass => Some("Glass"),
            Self::Balcony(b) if b.style == BalconyStyle::Iron => Some("Iron"),
            Self::FrenchWindow(w) if w.glass => Some("Glass"),
            Self::Dormer(d) if d.glass => Some("Glass"),
            Self::Dome(_) => Some("Lead"),
            Self::ShopArch(a) if a.glass => Some("Glass"),
            Self::Awning(a) if a.striped() => Some("Stripes"),
            Self::SignBand(_) => Some("Board"),
            Self::Chimney(c) if c.pots > 0 => Some("Pots"),
            Self::Clock(_) => Some("Clock face"),
            _ => None,
        }
    }

    /// For the parts with a second material, its first face (its pieces come
    /// last) and the colour every face shows over its material.
    pub(crate) fn second_from(&self) -> Option<(usize, Vec<[f32; 4]>)> {
        self.second()?;
        let mut from = None;
        let mut colours = Vec::new();
        for piece in self.pieces() {
            if piece.second.is_some() {
                from.get_or_insert(colours.len());
            }
            let colour = piece.second.unwrap_or(PLAIN);
            colours.extend(std::iter::repeat_n(colour, piece.solid.1.len()));
        }
        Some((from?, colours))
    }

    /// [`Self::second_from`] for `mass`, which has these settings but may
    /// have been saved by a build that cut it into other faces. Then only a
    /// window's panes are found, from the end; `None` if they do not match.
    pub(crate) fn second_in(&self, mass: &Mass) -> Option<(usize, Vec<[f32; 4]>)> {
        let (from, mut colours) = self.second_from()?;
        if colours.len() == mass.faces.len() {
            return Some((from, colours));
        }
        if !matches!(self, Self::Window(_)) {
            return None;
        }
        let panes = colours.split_off(from);
        let found = mass
            .faces
            .iter()
            .rev()
            .take_while(|f| {
                f.iter()
                    .all(|&i| window::on_pane(mass.vertices[i as usize]))
            })
            .count();
        if found != panes.len() {
            return None;
        }
        let from = mass.faces.len() - found;
        let mut colours = vec![PLAIN; from];
        colours.extend(panes);
        Some((from, colours))
    }

    /// Drawn from `start` to `end` on the floor: where its origin goes, its
    /// turn about +Y and its settings. A click keeps the sizes; angles snap
    /// to 15 degrees and sizes to 5 cm unless `free`.
    pub(crate) fn drawn(self, start: Vec2, end: Vec2, free: bool) -> (Vec2, f32, Self) {
        let mut d = end - start;
        if d.length() < 0.3 {
            return (start, 0.0, self);
        }
        let round = |v: f32, step: f32| if free { v } else { (v / step).round() * step };
        if self.kind() == OrnamentKind::Vault {
            d = Vec2::new(round(d.x, 0.05), round(d.y, 0.05));
            if d.abs().min_element() < 0.5 {
                return (start, 0.0, self);
            }
        } else {
            let angle = round(d.y.atan2(d.x), 15f32.to_radians());
            d = Vec2::from_angle(angle) * round(d.length(), 0.05);
        }
        let (part, at, turn) = self.dragged(d);
        (start + d * at, turn, part.clamped())
    }

    /// Every part is alike left and right, so its reflection across X is
    /// itself, and across Z itself turned half round about +Y.
    pub(crate) fn mirrored(axis: MirrorAxis) -> bool {
        axis == MirrorAxis::Z
    }

    pub(crate) fn save(&self) -> Saved {
        Saved {
            kind: self.kind().key().to_owned(),
            settings: self
                .kind()
                .params()
                .iter()
                .zip(self.numbers())
                .map(|(p, value)| Setting {
                    key: p.key.to_owned(),
                    value,
                })
                .collect(),
        }
    }

    /// The saved part, unless a newer TECTA saved a kind or setting this
    /// one doesn't know. Settings added since the save take their defaults.
    pub(crate) fn load(saved: &Saved) -> Option<Self> {
        let kind = OrnamentKind::ALL
            .into_iter()
            .find(|k| k.key() == saved.kind)?;
        let mut part = kind.part();
        saved
            .settings
            .iter()
            .all(|s| part.set(&s.key, s.value))
            .then_some(part)
    }
}

/// A part's settings by name, as projects store them.
pub(crate) struct Saved {
    pub kind: String,
    pub settings: Vec<Setting>,
}
pub(crate) struct Setting {
    pub key: String,
    pub value: f32,
}

/// Identifies a mass's exact shape, to tell whether a mesh in a project is
/// still the one its settings were saved with.
pub(crate) fn fingerprint(mass: &Mass) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |v: u32| {
        for b in v.to_le_bytes() {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for v in &mass.vertices {
        v.to_array().into_iter().for_each(|c| add(c.to_bits()));
    }
    for f in &mass.faces {
        add(f.len() as u32);
        f.iter().for_each(|&i| add(i));
    }
    hash
}

/// What the Ornament panel asks for.
#[derive(Clone, Copy, Debug)]
pub enum OrnamentRequest {
    /// New settings for a part, applied live.
    Set(Entity, Ornament),
    /// Another height or size, applied live.
    Place(Entity, Transform),
    /// The settings are final: record the edit.
    Commit,
}

#[derive(Resource, Default)]
pub struct OrnamentEdit {
    pub requests: Vec<OrnamentRequest>,
    /// The part as it was before the panel's live edit began.
    pending: Option<(Entity, ObjectId, Transform, Mass)>,
}

pub struct OrnamentPlugin;

impl Plugin for OrnamentPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OrnamentEdit>()
            .init_resource::<Carried>()
            .init_resource::<place::Sliding>()
            .add_systems(Update, apply_requests)
            .add_systems(
                Update,
                (carry, place::slide).in_set(crate::walls::WallInputSystems),
            );
    }
}

type Parts<'w, 's> = Query<'w, 's, (&'static ObjectId, &'static mut Transform, &'static mut Mass)>;

fn commit(edit: &mut OrnamentEdit, masses: &Parts, history: &mut History) {
    if let Some((entity, id, at, before)) = edit.pending.take()
        && let Ok((_, transform, mass)) = masses.get(entity)
    {
        let mut changes = Vec::new();
        if *transform != at {
            changes.push(Change::Transform {
                id,
                before: at,
                after: *transform,
            });
        }
        if *mass != before {
            changes.push(Change::Mass {
                id,
                before,
                after: mass.clone(),
            });
        }
        history.record(Transaction::new("Edit ornament", changes));
    }
}

fn apply_requests(
    mut edit: ResMut<OrnamentEdit>,
    mut mass_edit: ResMut<MassEdit>,
    tool: Res<EditorTool>,
    mut history: ResMut<History>,
    mut history_requests: MessageReader<HistoryRequest>,
    mut masses: Parts,
    selected: Query<(), With<Selected>>,
) {
    if history_requests.read().count() > 0 {
        edit.pending = None;
    }
    let left = edit
        .pending
        .as_ref()
        .is_some_and(|p| *tool == EditorTool::Select && !selected.contains(p.0));
    if tool.is_changed() || left {
        commit(&mut edit, &masses, &mut history);
    }
    for request in std::mem::take(&mut edit.requests) {
        match request {
            OrnamentRequest::Set(entity, _) | OrnamentRequest::Place(entity, _) => {
                if edit.pending.as_ref().is_some_and(|p| p.0 != entity) {
                    commit(&mut edit, &masses, &mut history);
                }
                let Ok((id, mut transform, mut mass)) = masses.get_mut(entity) else {
                    continue;
                };
                if mass.ornament.is_none() {
                    continue;
                }
                if edit.pending.is_none() {
                    edit.pending = Some((entity, *id, *transform, mass.clone()));
                }
                match request {
                    OrnamentRequest::Set(_, part) if mass.ornament != Some(part) => {
                        *mass = part.build(mass.level);
                        // The faces were rebuilt: keep the pick on one that
                        // exists.
                        if *tool == EditorTool::Mass {
                            mass_edit.picked = Some(Target::Mass(FaceRef { entity, face: 0 }));
                        }
                    }
                    OrnamentRequest::Place(_, to) => {
                        transform.set_if_neq(to);
                    }
                    _ => {}
                }
            }
            OrnamentRequest::Commit => commit(&mut edit, &masses, &mut history),
        }
    }
}
