//! Turns platform-free input events into per-tick action frames.

use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::time::Duration;

use winit::event::{DeviceEvent, ElementState, WindowEvent};

use crate::bindings::{
    Action, ActionBindings, ActionMode, ActionState, Binding, Input, Modifiers, Trigger,
};
use crate::filter::{DeadzoneFilter, MouseSmoothing};
use crate::key::{Key, MouseButton};
use crate::pad::{PadButton, PadInput, Stick, StickAxis, StickDir};

/// An axis reading at or past this magnitude holds its stick direction.
pub const STICK_DIRECTION_THRESHOLD: f32 = 0.5;

/// Degrees one mouse count turns at sensitivity 1.0, as in Source games.
pub const SOURCE_DEGREES_PER_COUNT: f32 = 0.022;

/// Radians one mouse count turns at a Source-scale `sensitivity`.
pub const fn source_look_per_count(sensitivity: f32) -> f32 {
    (SOURCE_DEGREES_PER_COUNT * sensitivity).to_radians()
}

/// Look units a fully deflected right stick adds per second, before sensitivity.
///
/// A half turn per second at the default sensitivity of 3.0.
pub const PAD_LOOK_PER_SECOND: f32 = std::f32::consts::PI / source_look_per_count(3.0);

const STICK_LOOK_DEAD_ZONE: f32 = 0.15;

/// How raw mouse counts become look: the turn per count, and whether to smooth.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LookSettings {
    pub look_per_count: f32,
    pub smoothing: bool,
    /// Negates the mouse's Y counts; the stick is unaffected.
    pub invert_y: bool,
    /// Extra look units per count for each count per millisecond of mouse speed; 0 is off.
    ///
    /// Linear in speed like Source's `m_customaccel 1` with exponent 1; the speed is the
    /// smoothed counts' length over the frame duration. The stick is unaffected.
    pub acceleration: f32,
}

impl LookSettings {
    /// Unsmoothed, non-inverted look at `look_per_count`.
    pub fn raw(look_per_count: f32) -> Self {
        Self {
            look_per_count,
            smoothing: false,
            invert_y: false,
            acceleration: 0.0,
        }
    }
}

/// What the actions did over one tick.
///
/// Plain data: masks are indexed by position in `A::ALL`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ActionFrame<A: Action> {
    held: u64,
    pressed: u64,
    released: u64,
    look: (f32, f32),
    pointer: Option<(f32, f32)>,
    press_pointer: Option<(f32, f32)>,
    actions: PhantomData<A>,
}

fn bit<A: Action>(action: A) -> u64 {
    A::ALL
        .iter()
        .position(|&a| a == action)
        .map_or(0, |index| 1 << index)
}

impl<A: Action> ActionFrame<A> {
    /// Down at the end of the tick.
    pub fn held(&self, action: A) -> bool {
        self.held & bit(action) != 0
    }

    /// Went from not held to held at any point during the tick, or was tapped: released
    /// quickly from an input that also carries a `Hold` binding.
    pub fn pressed(&self, action: A) -> bool {
        self.pressed & bit(action) != 0
    }

    /// Went from held to not held at any point during the tick, or was tapped.
    pub fn released(&self, action: A) -> bool {
        self.released & bit(action) != 0
    }

    /// Look for the tick: scaled (and, if enabled, smoothed) mouse counts plus the stick.
    pub fn look(&self) -> (f32, f32) {
        self.look
    }

    /// Pointer position in physical pixels at the end of the tick, `None` when outside the window.
    pub fn pointer(&self) -> Option<(f32, f32)> {
        self.pointer
    }

    /// Pointer position at the last mouse press in the tick, else `None`.
    pub fn press_pointer(&self) -> Option<(f32, f32)> {
        self.press_pointer
    }
}

#[derive(Copy, Clone, Debug)]
struct Down {
    ticks: u32,
    /// Fixed at the press and not re-read until release.
    modifiers: Modifiers,
    /// The second press of a double: it already fired, so neither its press nor its hold does.
    spent: bool,
    /// Actions live at the press and in every state since: all this input may drive.
    live: u64,
    /// Whether some live action bound `Hold` on this input and modifier set at the press.
    holds: bool,
    /// Whether some live action bound `Double` on this input and modifier set at the press.
    doubles: bool,
}

/// Inputs bound with one trigger, per modifier set.
type SplitSet = HashSet<(Input, Modifiers)>;

/// An input released inside its double-press window, waiting for a second press.
#[derive(Copy, Clone, Debug)]
struct Awaiting {
    /// Ticks since the first press.
    age: u32,
    /// Fixed at the first press; the second press acts under it.
    modifiers: Modifiers,
    /// The actions the first press could drive; the double and the closing tap reach only these.
    live: u64,
}

/// Collects input events; frames sample look, and each tick reports it with the edges.
#[derive(Debug)]
pub struct ActionMap<A: Action> {
    bindings: ActionBindings<A>,
    /// The state whose actions are live.
    state: A::State,
    /// Mask of the actions whose `states()` contain `state`; resolution reads only these.
    live: u64,
    /// Inputs now down, each with the ticks it has been down and the modifier set its press
    /// resolved to.
    down: HashMap<Input, Down>,
    /// Inputs some live action binds with `Hold`, per modifier set. Together with `doubles`
    /// these are the split inputs: their `Press` bindings with that set wait to see which kind
    /// the input turns out to be. Consulted at press time only.
    holds: SplitSet,
    /// Inputs some live action binds with `Double`, per modifier set.
    doubles: SplitSet,
    /// Inputs released inside their window, waiting for a second press.
    awaiting: HashMap<Input, Awaiting>,
    /// Actions in toggle mode, fixed at construction.
    toggled: u64,
    /// Held mask resolved from the inputs, before toggle actions are latched.
    raw_held: u64,
    /// Toggle-mode actions currently latched on.
    latched: u64,
    held: u64,
    pressed: u64,
    released: u64,
    look_accumulator: (f64, f64),
    /// Look sampled by frames and not yet consumed by a tick.
    pending: (f32, f32),
    /// Left and right stick `(x, y)`, Y up.
    sticks: [(f32, f32); 2],
    look: LookSettings,
    smoothing: MouseSmoothing,
    pointer: Option<(f32, f32)>,
    press_pointer: Option<(f32, f32)>,
}

/// Caller-owned storage that `ActionMap::peek_tick` reuses, so previewing allocates nothing
/// once warm.
#[derive(Debug)]
pub struct TickPreview<A: Action> {
    copy: Option<ActionMap<A>>,
}

impl<A: Action> Default for TickPreview<A> {
    fn default() -> Self {
        Self { copy: None }
    }
}

impl<A: Action> ActionMap<A> {
    /// Raw look: no smoothing.
    pub fn new(bindings: ActionBindings<A>, look_per_count: f32) -> Self {
        const { assert!(A::ALL.len() <= 64, "frame masks hold at most 64 actions") };
        const { assert!(A::HOLD_TICKS >= 1, "a hold lasts at least one tick") };
        const { assert!(A::DOUBLE_TICKS >= 1, "a window lasts at least one tick") };
        const {
            assert!(
                !<A::State as ActionState>::ALL.is_empty(),
                "a game has at least one state"
            );
        };
        let state = <A::State as ActionState>::ALL[0];
        let live = Self::live_mask(state);
        let (holds, doubles) = Self::split_sets(&bindings, live);
        let toggled = A::ALL
            .iter()
            .filter(|&&action| bindings.mode(action) == ActionMode::Toggle)
            .fold(0, |mask, &action| mask | bit(action));
        Self {
            bindings,
            state,
            live,
            down: HashMap::new(),
            holds,
            doubles,
            awaiting: HashMap::new(),
            toggled,
            raw_held: 0,
            latched: 0,
            held: 0,
            pressed: 0,
            released: 0,
            look_accumulator: (0.0, 0.0),
            pending: (0.0, 0.0),
            sticks: [(0.0, 0.0); 2],
            look: LookSettings::raw(look_per_count),
            smoothing: MouseSmoothing::new(),
            pointer: None,
            press_pointer: None,
        }
    }

    /// Mask of the actions that act in `state`.
    fn live_mask(state: A::State) -> u64 {
        A::ALL
            .iter()
            .enumerate()
            .filter(|&(_, &action)| action.states().contains(&state))
            .map(|(index, _)| 1u64 << index)
            .sum()
    }

    /// The actions whose bit is set in `live`.
    fn live_actions(live: u64) -> impl Iterator<Item = A> {
        A::ALL
            .iter()
            .enumerate()
            .filter(move |&(index, _)| (live >> index) & 1 == 1)
            .map(|(_, &action)| action)
    }

    /// The `Hold` and `Double` input sets of the actions in `live`.
    fn split_sets(bindings: &ActionBindings<A>, live: u64) -> (SplitSet, SplitSet) {
        let bound = |trigger| -> SplitSet {
            Self::live_actions(live)
                .flat_map(|action| bindings.get(action))
                .filter(|binding| binding.trigger == trigger)
                .map(|binding| (binding.input, binding.modifiers))
                .collect()
        };
        (bound(Trigger::Hold), bound(Trigger::Double))
    }

    pub fn bindings(&self) -> &ActionBindings<A> {
        &self.bindings
    }

    /// The state whose actions are live.
    pub fn state(&self) -> A::State {
        self.state
    }

    /// Makes `state` the live one; only its actions fire from now on.
    ///
    /// The same state is a no-op. Otherwise every held action no longer live reports a
    /// `released` edge this tick, its toggle latch clears, and a pending double is dropped. An
    /// action live in both states stays held, and an input held through the change keeps
    /// driving only the actions live since its press. Edges already recorded this tick stay.
    pub fn set_state(&mut self, state: A::State) {
        if state == self.state {
            return;
        }
        self.state = state;
        self.live = Self::live_mask(state);
        (self.holds, self.doubles) = Self::split_sets(&self.bindings, self.live);
        self.awaiting.clear();
        self.latched &= self.live;
        for down in self.down.values_mut() {
            down.live &= self.live;
        }
        self.refresh_held(0);
    }

    pub fn key(&mut self, key: Key, down: bool) {
        self.set_down(Input::Key(key), down);
    }

    pub fn mouse_button(&mut self, button: MouseButton, down: bool) {
        if down {
            self.press_pointer = self.pointer;
        }
        self.set_down(Input::Mouse(button), down);
    }

    /// Adds to the motion reported by the next `end_tick`.
    pub fn mouse_motion(&mut self, dx: f64, dy: f64) {
        self.look_accumulator.0 += dx;
        self.look_accumulator.1 += dy;
    }

    /// Records the pointer at `(x, y)` physical pixels.
    pub fn pointer_moved(&mut self, x: f32, y: f32) {
        self.pointer = Some((x, y));
    }

    /// Forgets the pointer: it left the window.
    pub fn pointer_left(&mut self) {
        self.pointer = None;
    }

    pub fn pad_button(&mut self, button: PadButton, down: bool) {
        self.set_down(Input::Pad(PadInput::Button(button)), down);
    }

    /// `value` is in `-1.0..=1.0` with positive Y up.
    pub fn pad_axis(&mut self, stick: Stick, axis: StickAxis, value: f32) {
        let slot = &mut self.sticks[stick as usize];
        match axis {
            StickAxis::X => slot.0 = value,
            StickAxis::Y => slot.1 = value,
        }
        self.sync_stick_directions(stick);
    }

    /// Releases pad bindings only and zeroes stored stick axes.
    pub fn pad_disconnected(&mut self) {
        self.sticks = [(0.0, 0.0); 2];
        self.down.retain(|input, _| !input.is_pad());
        self.awaiting.retain(|input, _| !input.is_pad());
        self.refresh_held(0);
    }

    /// Releases every held action, e.g. when the window loses focus.
    pub fn release_all(&mut self) {
        self.sticks = [(0.0, 0.0); 2];
        self.down.clear();
        self.awaiting.clear();
        self.latched = 0;
        self.refresh_held(0);
    }

    /// Discards unsampled motion, the pending look and smoothing state so a camera jump
    /// cannot follow.
    pub fn reset_look(&mut self) {
        self.look_accumulator = (0.0, 0.0);
        self.pending = (0.0, 0.0);
        self.smoothing.reset();
    }

    /// Applies new look settings; turning smoothing off drops its carry.
    pub fn set_look(&mut self, settings: LookSettings) {
        if !settings.smoothing {
            self.smoothing.reset();
        }
        self.look = settings;
    }

    /// Samples the raw counts and right stick since the last sample into the pending look.
    ///
    /// The stick adds `PAD_LOOK_PER_SECOND` times its deflection over `frame_dt`.
    pub fn sample_frame(&mut self, frame_dt: Duration) {
        let (x, y) = self.sample_look(frame_dt);
        self.pending.0 += x;
        self.pending.1 += y;
    }

    /// Look sampled by frames but not yet consumed by a tick.
    pub fn pending_look(&self) -> (f32, f32) {
        self.pending
    }

    /// The frame `end_tick` would return now; consumes nothing.
    ///
    /// Runs the real `end_tick` on a copy of this map held in `preview`. The first call
    /// allocates that copy; later calls refill it in place, so a warm `preview` allocates
    /// nothing while it keeps previewing the same map. The first preview after switching to
    /// a map with other bindings, or after this map's tables grow, allocates once.
    pub fn peek_tick(&self, preview: &mut TickPreview<A>) -> ActionFrame<A> {
        let copy = match &mut preview.copy {
            Some(copy) => {
                self.copy_into(copy);
                copy
            }
            empty => empty.insert(self.fork()),
        };
        copy.end_tick()
    }

    /// An independent copy of every field.
    fn fork(&self) -> Self {
        Self {
            bindings: self.bindings.clone(),
            state: self.state,
            live: self.live,
            down: self.down.clone(),
            holds: self.holds.clone(),
            doubles: self.doubles.clone(),
            awaiting: self.awaiting.clone(),
            toggled: self.toggled,
            raw_held: self.raw_held,
            latched: self.latched,
            held: self.held,
            pressed: self.pressed,
            released: self.released,
            look_accumulator: self.look_accumulator,
            pending: self.pending,
            sticks: self.sticks,
            look: self.look,
            smoothing: self.smoothing.clone(),
            pointer: self.pointer,
            press_pointer: self.press_pointer,
        }
    }

    /// Makes `copy` equal to this map, reusing its tables. The destructure is exhaustive so
    /// a new field cannot be forgotten.
    fn copy_into(&self, copy: &mut Self) {
        let Self {
            bindings,
            state,
            live,
            down,
            holds,
            doubles,
            awaiting,
            toggled,
            raw_held,
            latched,
            held,
            pressed,
            released,
            look_accumulator,
            pending,
            sticks,
            look,
            smoothing,
            pointer,
            press_pointer,
        } = self;
        if copy.bindings != *bindings {
            copy.bindings.clone_from(bindings);
        }
        copy.state = *state;
        copy.live = *live;
        copy.down.clone_from(down);
        copy.holds.clone_from(holds);
        copy.doubles.clone_from(doubles);
        copy.awaiting.clone_from(awaiting);
        copy.toggled = *toggled;
        copy.raw_held = *raw_held;
        copy.latched = *latched;
        copy.held = *held;
        copy.pressed = *pressed;
        copy.released = *released;
        copy.look_accumulator = *look_accumulator;
        copy.pending = *pending;
        copy.sticks = *sticks;
        copy.look = *look;
        copy.smoothing.clone_from(smoothing);
        copy.pointer = *pointer;
        copy.press_pointer = *press_pointer;
    }

    /// Forgets this tick's presses and releases; held actions and the pending look stay.
    pub fn discard_edges(&mut self) {
        self.pressed = 0;
        self.released = 0;
        self.press_pointer = None;
    }

    /// The only read: reports this tick's edges and look, then starts the next tick.
    pub fn end_tick(&mut self) -> ActionFrame<A> {
        for down in self.down.values_mut() {
            down.ticks = down.ticks.saturating_add(1);
        }
        for waiting in self.awaiting.values_mut() {
            waiting.age = waiting.age.saturating_add(1);
        }
        let bindings = &self.bindings;
        let mut taps = 0;
        self.awaiting.retain(|&input, waiting| {
            if waiting.age < A::DOUBLE_TICKS {
                return true;
            }
            // `set_state` clears `awaiting`, so `waiting.live` is still within the live set.
            taps |= Self::actions_for_in(
                bindings,
                waiting.live,
                input,
                waiting.modifiers,
                Trigger::Press,
            );
            false
        });
        self.refresh_held(taps);
        let frame = ActionFrame {
            held: self.held,
            pressed: self.pressed,
            released: self.released,
            look: std::mem::take(&mut self.pending),
            pointer: self.pointer,
            press_pointer: self.press_pointer,
            actions: PhantomData,
        };
        self.discard_edges();
        frame
    }

    fn set_down(&mut self, input: Input, down: bool) {
        if let Some(taps) = self.apply(input, down) {
            self.refresh_held(taps);
        }
    }

    /// Records the change; `None` if nothing changed (OS key repeat), else the actions that
    /// press and release in this tick: the `Press` actions of an input released before its
    /// hold matured and with no window to wait out, or the `Double` actions of a second press.
    fn apply(&mut self, input: Input, down: bool) -> Option<u64> {
        if down {
            if self.down.contains_key(&input) {
                return None;
            }
            if let Some(Awaiting {
                modifiers, live, ..
            }) = self.awaiting.remove(&input)
            {
                self.press(input, modifiers, true, live);
                return Some(self.actions_for(input, modifiers, Trigger::Double) & live);
            }
            let modifiers = self.resolve_modifiers(input);
            self.press(input, modifiers, false, self.live);
            return Some(0);
        }
        let Down {
            ticks,
            modifiers,
            spent,
            live,
            holds,
            doubles,
        } = self.down.remove(&input)?;
        if spent || (holds && ticks >= A::HOLD_TICKS) {
            return Some(0);
        }
        if doubles && ticks < A::DOUBLE_TICKS {
            self.awaiting.insert(
                input,
                Awaiting {
                    age: ticks,
                    modifiers,
                    live,
                },
            );
            return Some(0);
        }
        Some(if holds {
            self.actions_for(input, modifiers, Trigger::Press) & live
        } else {
            0
        })
    }

    /// Records `input` down under `modifiers`, with the split it presses under now.
    fn press(&mut self, input: Input, modifiers: Modifiers, spent: bool, live: u64) {
        let set = (input, modifiers);
        self.down.insert(
            input,
            Down {
                ticks: 0,
                modifiers,
                spent,
                live,
                holds: self.holds.contains(&set),
                doubles: self.doubles.contains(&set),
            },
        );
    }

    /// The bound modifier set that `input` pressed now acts under: of the sets bound on it
    /// that are held, the highest ranked; `NONE` when no chord matches.
    fn resolve_modifiers(&self, input: Input) -> Modifiers {
        if input.is_pad() {
            return Modifiers::NONE;
        }
        let held = self.down.keys().filter(|&&other| other != input).fold(
            Modifiers::NONE,
            |set, &other| match other {
                Input::Key(key) => set.and(Modifiers::of_key(key)),
                Input::Mouse(_) | Input::Pad(_) => set,
            },
        );
        Self::live_actions(self.live)
            .flat_map(|action| self.bindings.get(action))
            .filter(|b| b.input == input && held.contains(b.modifiers))
            .map(|b| b.modifiers)
            .max_by_key(|modifiers| modifiers.rank())
            .unwrap_or(Modifiers::NONE)
    }

    fn actions_for(&self, input: Input, modifiers: Modifiers, trigger: Trigger) -> u64 {
        Self::actions_for_in(&self.bindings, self.live, input, modifiers, trigger)
    }

    /// `actions_for` over `bindings` and the `live` mask alone, for callers holding a borrow
    /// of another field.
    fn actions_for_in(
        bindings: &ActionBindings<A>,
        live: u64,
        input: Input,
        modifiers: Modifiers,
        trigger: Trigger,
    ) -> u64 {
        Self::actions_in(bindings, live, |_, b| {
            b.input == input && b.modifiers == modifiers && b.trigger == trigger
        })
    }

    /// Mask of the live actions with a binding that `matches`, given the action's own bit.
    fn actions_where(&self, matches: impl Fn(u64, &Binding) -> bool) -> u64 {
        Self::actions_in(&self.bindings, self.live, matches)
    }

    /// Mask of the actions in `live` with a binding in `bindings` that `matches`, given the
    /// action's own bit.
    fn actions_in(
        bindings: &ActionBindings<A>,
        live: u64,
        matches: impl Fn(u64, &Binding) -> bool,
    ) -> u64 {
        A::ALL
            .iter()
            .enumerate()
            .filter(|&(index, _)| (live >> index) & 1 == 1)
            .filter(|&(index, &action)| bindings.get(action).iter().any(|b| matches(1 << index, b)))
            .fold(0, |mask, (index, _)| mask | 1 << index)
    }

    fn binding_down(&self, bit: u64, binding: &Binding) -> bool {
        self.down.get(&binding.input).is_some_and(|down| {
            down.live & bit != 0
                && down.modifiers == binding.modifiers
                && match binding.trigger {
                    Trigger::Press => {
                        !(down.holds || down.doubles) || (!down.spent && Self::window_closed(down))
                    }
                    Trigger::Hold => !down.spent && down.ticks >= A::HOLD_TICKS,
                    Trigger::Double => false,
                }
        })
    }

    /// A key with a double binding and no hold binding that is still down once its window
    /// closes: its `Press` actions are held until it is released.
    fn window_closed(down: &Down) -> bool {
        down.doubles && !down.holds && down.ticks >= A::DOUBLE_TICKS
    }

    /// Recomputes the held mask; `taps` are actions that press and release in this tick.
    ///
    /// A toggle-mode action's reported bit is its latch, flipped by a rising edge or a tap
    /// of the resolved mask, so its edges come from the latch changing.
    fn refresh_held(&mut self, taps: u64) {
        let raw = self.actions_where(|bit, b| self.binding_down(bit, b));
        let taps = taps & !raw;
        let rising = raw & !self.raw_held;
        self.latched ^= (rising | taps) & self.toggled;
        self.raw_held = raw;
        let held = (raw & !self.toggled) | self.latched;
        let plain_taps = taps & !self.toggled;
        self.pressed |= (held & !self.held) | plain_taps;
        self.released |= (self.held & !held) | plain_taps;
        self.held = held;
    }

    fn sync_stick_directions(&mut self, stick: Stick) {
        let (x, y) = self.sticks[stick as usize];
        let directions = [
            (StickDir::Up, y >= STICK_DIRECTION_THRESHOLD),
            (StickDir::Down, y <= -STICK_DIRECTION_THRESHOLD),
            (StickDir::Left, x <= -STICK_DIRECTION_THRESHOLD),
            (StickDir::Right, x >= STICK_DIRECTION_THRESHOLD),
        ];
        let mut changes = None;
        for (dir, active) in directions {
            let input = Input::Pad(PadInput::Stick(stick, dir));
            if let Some(taps) = self.apply(input, active) {
                changes = Some(changes.unwrap_or(0) | taps);
            }
        }
        if let Some(taps) = changes {
            self.refresh_held(taps);
        }
    }

    fn sample_look(&mut self, frame_dt: Duration) -> (f32, f32) {
        let (dx, dy) = std::mem::take(&mut self.look_accumulator);
        let dy = if self.look.invert_y { -dy } else { dy };
        let counts = (dx as f32, dy as f32);
        let counts = if self.look.smoothing {
            self.smoothing.apply(counts)
        } else {
            counts
        };
        let frame_ms = frame_dt.as_secs_f32() * 1000.0;
        let speed = if frame_ms > 0.0 {
            counts.0.hypot(counts.1) / frame_ms
        } else {
            0.0
        };
        let per_count = self.look.look_per_count + self.look.acceleration * speed;
        let mouse = (counts.0 * per_count, counts.1 * per_count);
        let (stick_x, stick_y) = self.stick_look(frame_dt);
        (mouse.0 + stick_x, mouse.1 + stick_y)
    }

    /// Right-stick look over `frame_dt`; stick up looks up, and mouse dy is down-positive.
    fn stick_look(&self, frame_dt: Duration) -> (f32, f32) {
        let (x, y) = DeadzoneFilter::new(STICK_LOOK_DEAD_ZONE)
            .apply(self.sticks[Stick::RightStick as usize]);
        let scale = PAD_LOOK_PER_SECOND * frame_dt.as_secs_f32() * self.look.look_per_count;
        (x * scale, -y * scale)
    }
}

/// Feeds a window event to the map.
pub fn handle_window_event<A: Action>(map: &mut ActionMap<A>, event: &WindowEvent) {
    match event {
        WindowEvent::KeyboardInput { event, .. } => {
            if let Some(key) = Key::from_winit(event.physical_key) {
                map.key(key, event.state == ElementState::Pressed);
            }
        }
        WindowEvent::MouseInput { state, button, .. } => {
            if let Some(button) = MouseButton::from_winit(*button) {
                map.mouse_button(button, *state == ElementState::Pressed);
            }
        }
        WindowEvent::CursorMoved { position, .. } => {
            map.pointer_moved(position.x as f32, position.y as f32);
        }
        WindowEvent::CursorLeft { .. } => map.pointer_left(),
        WindowEvent::Focused(false) => map.release_all(),
        _ => {}
    }
}

/// Feeds a device event to the map.
pub fn handle_device_event<A: Action>(map: &mut ActionMap<A>, event: &DeviceEvent) {
    if let DeviceEvent::MouseMotion { delta } = event {
        map.mouse_motion(delta.0, delta.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::{ActionMode, Binding, Modifiers};
    use std::collections::BTreeMap;
    use winit::keyboard::{KeyCode, PhysicalKey};

    /// A power-of-two fraction of a second, so stick arithmetic is exact in f32.
    const FRAME: Duration = Duration::from_micros(15_625);

    fn stick_per_frame() -> f32 {
        PAD_LOOK_PER_SECOND * FRAME.as_secs_f32()
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum TestAction {
        MoveForward,
        Jump,
        Fire,
    }

    impl Action for TestAction {
        type State = ();

        const ALL: &'static [Self] = &[TestAction::MoveForward, TestAction::Jump, TestAction::Fire];

        fn name(self) -> &'static str {
            match self {
                TestAction::MoveForward => "move_forward",
                TestAction::Jump => "jump",
                TestAction::Fire => "fire",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                TestAction::MoveForward => &[
                    const { Binding::key(Key::W) },
                    const { Binding::key(Key::ArrowUp) },
                ],
                TestAction::Jump => const { &[Binding::key(Key::Space)] },
                TestAction::Fire => const { &[Binding::mouse(MouseButton::Left)] },
            }
        }
    }

    use crate::pad::{PadInput, StickDir};

    fn pad_map(sensitivity: f32) -> ActionMap<TestAction> {
        let (mut bindings, _) = ActionBindings::<TestAction>::load(&BTreeMap::new());
        bindings.set(
            TestAction::Jump,
            vec![Binding::pad(PadInput::Button(PadButton::South))],
        );
        bindings.set(
            TestAction::MoveForward,
            vec![Binding::pad(PadInput::Stick(
                Stick::LeftStick,
                StickDir::Up,
            ))],
        );
        ActionMap::new(bindings, sensitivity)
    }

    #[test]
    fn pad_button_drives_bound_action() {
        let mut map = pad_map(1.0);

        map.pad_button(PadButton::South, true);
        let frame = map.end_tick();
        let next = map.end_tick();

        assert!(frame.pressed(TestAction::Jump));
        assert!(frame.held(TestAction::Jump));
        assert!(next.held(TestAction::Jump));
        assert!(!next.pressed(TestAction::Jump));
        assert!(!frame.held(TestAction::MoveForward));

        map.pad_button(PadButton::South, false);
        let up = map.end_tick();
        assert!(up.released(TestAction::Jump));
        assert!(!up.held(TestAction::Jump));
    }

    #[test]
    fn unbound_pad_button_changes_nothing() {
        let mut map = pad_map(1.0);

        map.pad_button(PadButton::East, true);
        let frame = map.end_tick();

        for &a in TestAction::ALL {
            assert!(!frame.held(a) && !frame.pressed(a), "{a:?}");
        }
    }

    #[test]
    fn stick_direction_held_past_threshold() {
        let cases = [
            (0.0, false),
            (0.3, false),
            (0.49, false),
            (0.5, true),
            (0.6, true),
            (1.0, true),
            (-0.9, false),
        ];

        for (y, held) in cases {
            let mut map = pad_map(1.0);

            map.pad_axis(Stick::LeftStick, StickAxis::Y, y);
            let frame = map.end_tick();

            assert_eq!(frame.held(TestAction::MoveForward), held, "y = {y}");
            assert_eq!(frame.pressed(TestAction::MoveForward), held, "y = {y}");
        }
    }

    #[test]
    fn stick_direction_releases_when_axis_returns_inside_threshold() {
        let mut map = pad_map(1.0);
        map.pad_axis(Stick::LeftStick, StickAxis::Y, 0.8);
        map.end_tick();

        map.pad_axis(Stick::LeftStick, StickAxis::Y, 0.1);
        let frame = map.end_tick();

        assert!(frame.released(TestAction::MoveForward));
        assert!(!frame.held(TestAction::MoveForward));
    }

    #[test]
    fn each_stick_direction_reads_its_own_axis_and_sign() {
        let cases = [
            (StickDir::Up, StickAxis::Y, 0.8),
            (StickDir::Down, StickAxis::Y, -0.8),
            (StickDir::Left, StickAxis::X, -0.8),
            (StickDir::Right, StickAxis::X, 0.8),
        ];
        let wrong = [
            (StickDir::Up, StickAxis::Y, -0.8),
            (StickDir::Down, StickAxis::Y, 0.8),
            (StickDir::Left, StickAxis::X, 0.8),
            (StickDir::Right, StickAxis::X, -0.8),
            (StickDir::Up, StickAxis::X, 0.8),
            (StickDir::Right, StickAxis::Y, 0.8),
        ];

        for (cases, expected) in [(&cases[..], true), (&wrong[..], false)] {
            for &(dir, axis, value) in cases {
                for stick in [Stick::LeftStick, Stick::RightStick] {
                    let (mut bindings, _) = ActionBindings::<TestAction>::load(&BTreeMap::new());
                    bindings.set(
                        TestAction::Fire,
                        vec![Binding::pad(PadInput::Stick(stick, dir))],
                    );
                    let mut map = ActionMap::new(bindings, 1.0);

                    map.pad_axis(stick, axis, value);
                    let frame = map.end_tick();

                    assert_eq!(
                        frame.held(TestAction::Fire),
                        expected,
                        "{stick:?} {dir:?} {axis:?} {value}"
                    );
                }
            }
        }
    }

    #[test]
    fn right_stick_adds_look_per_sampled_frame() {
        for smoothing in [true, false] {
            let mut map = pad_map(2.0);
            map.set_look(LookSettings {
                look_per_count: 2.0,
                smoothing,
                invert_y: false,
                acceleration: 0.0,
            });

            map.pad_axis(Stick::RightStick, StickAxis::X, 1.0);
            map.sample_frame(FRAME);
            let first = map.end_tick().look();
            map.sample_frame(FRAME);
            let second = map.end_tick().look();

            let expected = stick_per_frame() * 2.0;
            assert_close(first, (expected, 0.0));
            assert_close(second, (expected, 0.0));
        }
    }

    #[test]
    fn right_stick_up_looks_up_and_scales_with_deflection() {
        let mut map = pad_map(1.0);

        map.pad_axis(Stick::RightStick, StickAxis::Y, 0.5);
        map.sample_frame(FRAME);
        let look = map.end_tick().look();

        assert_close(look, (0.0, -0.5 * stick_per_frame()));
    }

    #[test]
    fn right_stick_inside_dead_zone_adds_no_look() {
        let mut map = pad_map(1.0);

        map.pad_axis(Stick::RightStick, StickAxis::X, 0.1);
        map.pad_axis(Stick::RightStick, StickAxis::Y, 0.1);
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (0.0, 0.0));
    }

    #[test]
    fn right_stick_dead_zone_is_radial_not_per_axis() {
        let mut map = pad_map(1.0);

        map.pad_axis(Stick::RightStick, StickAxis::X, 0.12);
        map.pad_axis(Stick::RightStick, StickAxis::Y, 0.12);
        map.sample_frame(FRAME);
        let look = map.end_tick().look();

        assert_close(look, (0.12 * stick_per_frame(), -0.12 * stick_per_frame()));
    }

    #[test]
    fn left_stick_does_not_add_look() {
        let mut map = pad_map(1.0);

        map.pad_axis(Stick::LeftStick, StickAxis::X, 1.0);
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (0.0, 0.0));
    }

    #[test]
    fn release_all_stops_stick_look() {
        let mut map = pad_map(1.0);
        map.pad_axis(Stick::RightStick, StickAxis::X, 1.0);
        map.sample_frame(FRAME);
        assert_close(map.end_tick().look(), (stick_per_frame(), 0.0));

        map.release_all();
        map.sample_frame(FRAME);
        let frame = map.end_tick();
        map.sample_frame(FRAME);
        let next = map.end_tick();

        assert_eq!(frame.look(), (0.0, 0.0));
        assert_eq!(next.look(), (0.0, 0.0));
    }

    #[test]
    fn resting_or_slightly_deflected_stick_holds_no_direction() {
        for stick in [Stick::LeftStick, Stick::RightStick] {
            for value in [0.0, 0.3, -0.3] {
                let (mut bindings, _) = ActionBindings::<TestAction>::load(&BTreeMap::new());
                let actions = [TestAction::MoveForward, TestAction::Jump, TestAction::Fire];
                bindings.set(
                    TestAction::MoveForward,
                    vec![Binding::pad(PadInput::Stick(stick, StickDir::Up))],
                );
                bindings.set(
                    TestAction::Jump,
                    vec![
                        Binding::pad(PadInput::Stick(stick, StickDir::Down)),
                        Binding::pad(PadInput::Stick(stick, StickDir::Left)),
                    ],
                );
                bindings.set(
                    TestAction::Fire,
                    vec![Binding::pad(PadInput::Stick(stick, StickDir::Right))],
                );
                let mut map = ActionMap::new(bindings, 1.0);

                map.pad_axis(stick, StickAxis::X, value);
                map.pad_axis(stick, StickAxis::Y, value);
                let frame = map.end_tick();

                for action in actions {
                    assert!(!frame.held(action), "{stick:?} at {value}: {action:?}");
                }
            }
        }
    }

    #[test]
    fn pad_disconnect_releases_pad_bindings() {
        let mut map = pad_map(1.0);
        map.pad_button(PadButton::South, true);
        map.pad_axis(Stick::LeftStick, StickAxis::Y, 1.0);
        map.pad_axis(Stick::RightStick, StickAxis::X, 1.0);
        map.end_tick();

        map.pad_disconnected();
        map.sample_frame(FRAME);
        let frame = map.end_tick();
        map.sample_frame(FRAME);
        let next = map.end_tick();

        assert!(frame.released(TestAction::Jump));
        assert!(frame.released(TestAction::MoveForward));
        assert!(!frame.held(TestAction::Jump));
        assert!(!frame.held(TestAction::MoveForward));
        assert_eq!(frame.look(), (0.0, 0.0));
        assert_eq!(next.look(), (0.0, 0.0));
        assert!(!next.released(TestAction::Jump));
    }

    #[test]
    fn pad_disconnect_leaves_a_held_key_on_the_same_action() {
        let (mut bindings, _) = ActionBindings::<TestAction>::load(&BTreeMap::new());
        bindings.set(
            TestAction::Jump,
            vec![
                Binding::key(Key::Space),
                Binding::pad(PadInput::Button(PadButton::South)),
            ],
        );
        let mut map = ActionMap::new(bindings, 1.0);
        map.key(Key::Space, true);
        map.pad_button(PadButton::South, true);
        map.end_tick();

        map.pad_disconnected();
        let frame = map.end_tick();

        assert!(frame.held(TestAction::Jump));
        assert!(!frame.released(TestAction::Jump));

        map.key(Key::Space, false);
        let done = map.end_tick();
        assert!(!done.held(TestAction::Jump));
        assert!(done.released(TestAction::Jump));
    }

    fn map(sensitivity: f32) -> ActionMap<TestAction> {
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        ActionMap::new(bindings, sensitivity)
    }

    #[test]
    fn held_key_holds_action_and_presses_once() {
        let mut map = map(1.0);

        map.key(Key::W, true);
        let first = map.end_tick();
        let second = map.end_tick();

        assert!(first.held(TestAction::MoveForward));
        assert!(second.held(TestAction::MoveForward));
        assert!(first.pressed(TestAction::MoveForward));
        assert!(!second.pressed(TestAction::MoveForward));
        assert!(!first.released(TestAction::MoveForward));
        assert!(!first.held(TestAction::Jump));
    }

    #[test]
    fn tap_inside_one_tick_reports_press_and_release() {
        let mut map = map(1.0);

        map.key(Key::Space, true);
        map.key(Key::Space, false);
        let frame = map.end_tick();
        let next = map.end_tick();

        assert!(frame.pressed(TestAction::Jump));
        assert!(frame.released(TestAction::Jump));
        assert!(!frame.held(TestAction::Jump));
        assert!(!next.pressed(TestAction::Jump));
        assert!(!next.released(TestAction::Jump));
    }

    #[test]
    fn release_edge_reported_on_the_tick_the_key_goes_up() {
        let mut map = map(1.0);
        map.key(Key::Space, true);
        map.end_tick();

        map.key(Key::Space, false);
        let frame = map.end_tick();

        assert!(frame.released(TestAction::Jump));
        assert!(!frame.held(TestAction::Jump));
        assert!(!frame.pressed(TestAction::Jump));
    }

    #[test]
    fn mouse_button_drives_bound_action() {
        let mut map = map(1.0);

        map.mouse_button(MouseButton::Left, true);
        let frame = map.end_tick();

        assert!(frame.pressed(TestAction::Fire));
        assert!(frame.held(TestAction::Fire));
        assert!(!frame.pressed(TestAction::Jump));
    }

    #[test]
    fn unbound_key_and_button_change_nothing() {
        let mut map = map(1.0);

        map.key(Key::Q, true);
        map.mouse_button(MouseButton::Right, true);
        let frame = map.end_tick();

        for &a in TestAction::ALL {
            assert!(!frame.held(a) && !frame.pressed(a), "{a:?}");
        }
    }

    #[test]
    fn look_is_scaled_motion_since_previous_tick() {
        let mut map = map(2.0);

        map.mouse_motion(1.0, 0.0);
        map.mouse_motion(2.0, 1.0);
        map.sample_frame(FRAME);
        let frame = map.end_tick();
        map.sample_frame(FRAME);
        let next = map.end_tick();

        assert_eq!(frame.look(), (6.0, 2.0));
        assert_eq!(next.look(), (0.0, 0.0));
    }

    #[test]
    fn set_look_changes_later_look() {
        let mut map = map(1.0);
        map.set_look(LookSettings::raw(3.0));

        map.mouse_motion(1.0, 2.0);
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (3.0, 6.0));
    }

    #[test]
    fn reset_look_discards_pending_motion() {
        let mut map = map(1.0);
        map.mouse_motion(5.0, 5.0);

        map.reset_look();
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (0.0, 0.0));
    }

    fn smoothed(look_per_count: f32) -> ActionMap<TestAction> {
        let mut map = map(look_per_count);
        map.set_look(LookSettings {
            look_per_count,
            smoothing: true,
            invert_y: false,
            acceleration: 0.0,
        });
        map
    }

    #[test]
    fn mouse_counts_turn_in_proportion_at_any_speed() {
        let rows = [(1u32, 1u32), (4, 4), (300, 1), (300, 60)];

        for (counts, ticks) in rows {
            let mut map = map(0.5);
            let per_tick = f64::from(counts / ticks);
            let expected_tick = (per_tick as f32 * 0.5, -(per_tick as f32) * 0.5);
            let mut total = (0.0f32, 0.0f32);

            for tick in 0..ticks {
                map.mouse_motion(per_tick, -per_tick);
                map.sample_frame(FRAME);
                let look = map.end_tick().look();
                assert_eq!(
                    look, expected_tick,
                    "{counts} counts over {ticks} ticks, tick {tick}"
                );
                total = (total.0 + look.0, total.1 + look.1);
            }

            let expected = counts as f32 * 0.5;
            assert_eq!(
                total,
                (expected, -expected),
                "{counts} counts over {ticks} ticks"
            );
        }
    }

    #[test]
    fn motion_smaller_than_one_count_still_turns() {
        let mut map = map(1.0);

        map.mouse_motion(0.005, 0.0);
        map.mouse_motion(0.0, 0.005);
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (0.005, 0.005));
    }

    #[test]
    fn smoothing_spreads_a_motion_without_losing_any() {
        let mut map = smoothed(0.5);

        map.mouse_motion(100.0, -100.0);
        map.sample_frame(FRAME);
        let first = map.end_tick().look();
        map.sample_frame(FRAME);
        let second = map.end_tick().look();
        map.sample_frame(FRAME);
        let third = map.end_tick().look();

        assert!(first.0 > 0.0 && first.0 < 50.0, "first = {first:?}");
        assert!(first.1 < 0.0 && first.1 > -50.0, "first = {first:?}");
        assert_eq!(first.0 + second.0 + third.0, 50.0);
        assert_eq!(first.1 + second.1 + third.1, -50.0);
    }

    #[test]
    fn smoothing_scales_the_smoothed_counts_by_look_per_count() {
        let mut map = smoothed(2.0);

        map.mouse_motion(10.0, 4.0);
        map.sample_frame(FRAME);
        let first = map.end_tick().look();
        map.sample_frame(FRAME);
        let second = map.end_tick().look();

        assert_eq!(first, (10.0, 4.0));
        assert_eq!(second, (10.0, 4.0));
    }

    #[test]
    fn stick_look_is_added_after_the_smoothed_mouse() {
        let mut map = pad_map(1.0);
        map.set_look(LookSettings {
            look_per_count: 1.0,
            smoothing: true,
            invert_y: false,
            acceleration: 0.0,
        });
        map.pad_axis(Stick::RightStick, StickAxis::X, 1.0);
        map.mouse_motion(2.0, 0.0);
        map.sample_frame(FRAME);

        let look = map.end_tick().look();

        assert_close(look, (1.0 + stick_per_frame(), 0.0));
    }

    #[test]
    fn reset_look_discards_the_smoothing_carry() {
        let mut map = smoothed(1.0);
        map.mouse_motion(10.0, 10.0);
        map.sample_frame(FRAME);
        map.end_tick();

        map.reset_look();
        map.sample_frame(FRAME);
        let after = map.end_tick().look();

        assert_eq!(after, (0.0, 0.0));
    }

    #[test]
    fn turning_smoothing_off_drops_the_carry() {
        let mut map = smoothed(1.0);
        map.mouse_motion(10.0, 10.0);
        map.sample_frame(FRAME);
        map.end_tick();

        map.set_look(LookSettings::raw(1.0));
        map.set_look(LookSettings {
            look_per_count: 1.0,
            smoothing: true,
            invert_y: false,
            acceleration: 0.0,
        });
        map.sample_frame(FRAME);
        let after = map.end_tick().look();

        assert_eq!(after, (0.0, 0.0));
    }

    #[test]
    fn turning_smoothing_off_makes_look_raw_again() {
        let mut map = smoothed(1.0);
        map.mouse_motion(10.0, 0.0);
        map.sample_frame(FRAME);
        map.end_tick();

        map.set_look(LookSettings::raw(1.0));
        map.mouse_motion(3.0, 0.0);
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (3.0, 0.0));
    }

    #[test]
    fn changing_sensitivity_while_smoothing_keeps_the_carry() {
        let mut map = smoothed(1.0);
        map.mouse_motion(10.0, 0.0);
        map.sample_frame(FRAME);
        map.end_tick();

        map.set_look(LookSettings {
            look_per_count: 2.0,
            smoothing: true,
            invert_y: false,
            acceleration: 0.0,
        });
        map.sample_frame(FRAME);
        let after = map.end_tick().look();

        assert_eq!(after, (10.0, 0.0));
    }

    #[test]
    fn release_all_releases_held_actions() {
        let mut map = map(1.0);
        map.key(Key::W, true);
        map.end_tick();

        map.release_all();
        let frame = map.end_tick();

        assert!(frame.released(TestAction::MoveForward));
        assert!(!frame.held(TestAction::MoveForward));
        assert!(!map.end_tick().released(TestAction::MoveForward));
    }

    #[test]
    fn key_up_after_release_all_does_not_rerelease() {
        let mut map = map(1.0);
        map.key(Key::W, true);
        map.end_tick();
        map.release_all();
        map.end_tick();

        map.key(Key::W, false);
        let frame = map.end_tick();

        assert!(!frame.released(TestAction::MoveForward));
        assert!(!frame.held(TestAction::MoveForward));
    }

    #[test]
    fn one_key_bound_to_two_actions_drives_both() {
        let (mut bindings, _) = ActionBindings::<TestAction>::load(&BTreeMap::new());
        bindings.set(TestAction::Jump, vec![Binding::key(Key::W)]);
        let mut map = ActionMap::new(bindings, 1.0);

        map.key(Key::W, true);
        let frame = map.end_tick();

        assert!(frame.held(TestAction::MoveForward));
        assert!(frame.held(TestAction::Jump));
        assert!(!frame.held(TestAction::Fire));
    }

    #[test]
    fn action_held_while_any_binding_is_down() {
        let mut map = map(1.0);
        map.key(Key::W, true);
        map.key(Key::ArrowUp, true);
        map.end_tick();

        map.key(Key::W, false);
        let still = map.end_tick();
        map.key(Key::ArrowUp, false);
        let done = map.end_tick();

        assert!(still.held(TestAction::MoveForward));
        assert!(!still.released(TestAction::MoveForward));
        assert!(!done.held(TestAction::MoveForward));
        assert!(done.released(TestAction::MoveForward));
    }

    #[test]
    fn second_binding_down_does_not_press_again() {
        let mut map = map(1.0);
        map.key(Key::W, true);
        map.end_tick();

        map.key(Key::ArrowUp, true);
        let frame = map.end_tick();

        assert!(frame.held(TestAction::MoveForward));
        assert!(!frame.pressed(TestAction::MoveForward));
    }

    #[test]
    fn frame_masks_index_by_action_position() {
        let keys = [Key::W, Key::Space, Key::Q];
        let expected = [TestAction::MoveForward, TestAction::Jump, TestAction::Fire];

        for subset in 0u8..8 {
            let mut map = map(1.0);
            let mut want = Vec::new();
            for (i, &action) in expected.iter().enumerate() {
                if subset & (1 << i) == 0 {
                    continue;
                }
                match action {
                    TestAction::Fire => map.mouse_button(MouseButton::Left, true),
                    _ => map.key(keys[i], true),
                }
                want.push(action);
            }

            let frame = map.end_tick();

            for &a in TestAction::ALL {
                assert_eq!(frame.held(a), want.contains(&a), "{subset:03b} {a:?}");
                assert_eq!(frame.pressed(a), want.contains(&a), "{subset:03b} {a:?}");
            }
        }
    }

    #[test]
    fn focus_lost_event_releases_all() {
        let mut map = map(1.0);
        map.key(Key::W, true);
        map.end_tick();

        handle_window_event(&mut map, &WindowEvent::Focused(false));
        let frame = map.end_tick();

        assert!(frame.released(TestAction::MoveForward));
        assert!(!frame.held(TestAction::MoveForward));
    }

    #[test]
    fn focus_gained_event_leaves_held_actions() {
        let mut map = map(1.0);
        map.key(Key::W, true);
        map.end_tick();

        handle_window_event(&mut map, &WindowEvent::Focused(true));
        let frame = map.end_tick();

        assert!(frame.held(TestAction::MoveForward));
    }

    #[test]
    fn mouse_motion_device_event_feeds_look() {
        let mut map = map(1.0);

        handle_device_event(&mut map, &DeviceEvent::MouseMotion { delta: (3.0, -1.0) });
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (3.0, -1.0));
    }

    #[test]
    fn unfiltered_horizontal_only_motion_scales_x_and_leaves_y_zero() {
        let mut map = map(2.0);

        map.mouse_motion(3.0, 0.0);
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (6.0, 0.0));
    }

    #[test]
    fn unfiltered_vertical_only_motion_scales_y_and_leaves_x_zero() {
        let mut map = map(2.0);

        map.mouse_motion(0.0, 3.0);
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (0.0, 6.0));
    }

    #[test]
    fn pointer_moves_reach_the_next_frame() {
        let mut map = map(1.0);

        map.pointer_moved(10.0, 20.0);
        map.pointer_moved(30.5, 40.5);
        let frame = map.end_tick();
        let next = map.end_tick();
        map.pointer_left();
        let gone = map.end_tick();

        assert_eq!(frame.pointer(), Some((30.5, 40.5)));
        assert_eq!(next.pointer(), Some((30.5, 40.5)));
        assert_eq!(gone.pointer(), None);
    }

    #[test]
    fn press_records_the_pointer_at_the_press() {
        let mut map = map(1.0);

        map.pointer_moved(100.0, 200.0);
        map.mouse_button(MouseButton::Left, true);
        map.pointer_moved(300.0, 400.0);
        map.mouse_button(MouseButton::Left, false);
        map.pointer_moved(500.0, 600.0);
        map.mouse_button(MouseButton::Left, true);
        map.pointer_moved(700.0, 800.0);
        map.mouse_button(MouseButton::Left, false);
        map.pointer_moved(900.0, 1000.0);
        let frame = map.end_tick();

        assert_eq!(frame.press_pointer(), Some((500.0, 600.0)));
        assert_eq!(frame.pointer(), Some((900.0, 1000.0)));
    }

    #[test]
    fn press_without_a_pointer_has_no_press_pointer() {
        let mut before_any_move = map(1.0);
        before_any_move.mouse_button(MouseButton::Left, true);
        let mut after_leaving = map(1.0);
        after_leaving.pointer_moved(10.0, 20.0);
        after_leaving.pointer_left();
        after_leaving.mouse_button(MouseButton::Left, true);

        let first = before_any_move.end_tick();
        let second = after_leaving.end_tick();

        assert!(first.pressed(TestAction::Fire));
        assert!(second.pressed(TestAction::Fire));
        assert_eq!(first.press_pointer(), None);
        assert_eq!(second.press_pointer(), None);

        after_leaving.pointer_moved(30.0, 40.0);
        let later = after_leaving.end_tick();
        assert_eq!(later.pointer(), Some((30.0, 40.0)));
        assert_eq!(later.press_pointer(), None);
    }

    #[test]
    fn no_press_means_no_press_pointer() {
        let mut map = map(1.0);

        map.pointer_moved(5.0, 6.0);
        map.key(Key::W, true);
        let frame = map.end_tick();
        map.mouse_button(MouseButton::Left, true);
        map.end_tick();
        let later = map.end_tick();

        assert_eq!(frame.pointer(), Some((5.0, 6.0)));
        assert_eq!(frame.press_pointer(), None);
        assert_eq!(later.press_pointer(), None);
    }

    fn assert_close(actual: (f32, f32), expected: (f32, f32)) {
        assert!(
            (actual.0 - expected.0).abs() < 1e-6 && (actual.1 - expected.1).abs() < 1e-6,
            "expected {expected:?}, got {actual:?}"
        );
    }

    #[test]
    fn test_input_accumulation() {
        let mut map = map(1.0);

        map.mouse_motion(1.0, 0.0);
        map.mouse_motion(1.0, 1.0);
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (2.0, 1.0));
        assert_eq!(map.end_tick().look(), (0.0, 0.0));
    }

    #[test]
    fn test_sensitivity_scaling() {
        let mut map = map(2.0);

        map.mouse_motion(1.0, 3.0);
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (2.0, 6.0));
    }

    #[test]
    fn reset_look_discards_accumulated_delta() {
        let mut dirty = map(1.0);
        dirty.mouse_motion(1.0, 0.0);
        dirty.sample_frame(FRAME);
        dirty.end_tick();
        dirty.mouse_motion(5.0, 5.0);
        dirty.reset_look();
        let mut fresh = map(1.0);

        dirty.mouse_motion(1.0, 0.0);
        fresh.mouse_motion(1.0, 0.0);
        dirty.sample_frame(FRAME);
        fresh.sample_frame(FRAME);

        assert_eq!(dirty.end_tick().look(), fresh.end_tick().look());
    }

    #[test]
    fn stick_look_grows_with_each_frame() {
        let mut map = pad_map(1.0);
        map.pad_axis(Stick::RightStick, StickAxis::X, 1.0);
        let mut yaws = Vec::new();

        for _ in 0..4 {
            map.sample_frame(FRAME);
            yaws.push(map.pending_look().0);
        }

        assert!(yaws.windows(2).all(|pair| pair[1] > pair[0]), "{yaws:?}");
        // `PAD_LOOK_PER_SECOND` look units per second for 4 frames of 15.625 ms at sensitivity 1.
        assert_close((yaws[3], 0.0), (PAD_LOOK_PER_SECOND * 0.0625, 0.0));
    }

    #[test]
    fn stick_look_scales_with_frame_time() {
        let mut slow = pad_map(1.0);
        let mut fast = pad_map(1.0);
        slow.pad_axis(Stick::RightStick, StickAxis::X, 1.0);
        fast.pad_axis(Stick::RightStick, StickAxis::X, 1.0);

        slow.sample_frame(FRAME * 2);
        fast.sample_frame(FRAME);

        assert_close(slow.pending_look(), (2.0 * fast.pending_look().0, 0.0));
        assert!(fast.pending_look().0 > 0.0);
    }

    #[test]
    fn pending_look_is_zero_before_any_sample() {
        let mut map = map(1.0);

        map.mouse_motion(4.0, 4.0);

        assert_eq!(map.pending_look(), (0.0, 0.0));
    }

    #[test]
    fn frames_without_a_tick_accumulate_pending_look() {
        let mut map = map(2.0);

        map.mouse_motion(1.0, 2.0);
        map.sample_frame(FRAME);
        let first = map.pending_look();
        map.mouse_motion(3.0, 4.0);
        map.sample_frame(FRAME);

        assert_eq!(first, (2.0, 4.0));
        assert_eq!(map.pending_look(), (8.0, 12.0));
    }

    #[test]
    fn end_tick_consumes_exactly_the_pending_look() {
        let mut map = map(2.0);
        map.mouse_motion(1.0, 1.0);
        map.sample_frame(FRAME);
        map.mouse_motion(2.0, 0.0);
        map.sample_frame(FRAME);
        let shown = map.pending_look();

        let frame = map.end_tick();

        assert_eq!(frame.look(), shown);
        assert_eq!(frame.look(), (6.0, 2.0));
        assert_eq!(map.pending_look(), (0.0, 0.0));
    }

    #[test]
    fn end_tick_consumes_exactly_the_pending_look_with_smoothing() {
        let mut map = smoothed(0.5);
        map.mouse_motion(100.0, -40.0);
        map.sample_frame(FRAME);
        map.sample_frame(FRAME);
        map.mouse_motion(7.0, 3.0);
        map.sample_frame(FRAME);
        let shown = map.pending_look();

        let frame = map.end_tick();

        assert_eq!(frame.look(), shown);
        assert!(shown.0 > 0.0);
    }

    #[test]
    fn motion_after_the_last_frame_waits_for_the_next_frame() {
        let mut map = map(1.0);
        map.mouse_motion(2.0, 0.0);
        map.sample_frame(FRAME);
        map.mouse_motion(5.0, 0.0);

        let tick = map.end_tick();
        map.sample_frame(FRAME);
        let next = map.end_tick();

        assert_eq!(tick.look(), (2.0, 0.0));
        assert_eq!(next.look(), (5.0, 0.0));
    }

    #[test]
    fn catch_up_ticks_after_the_first_get_no_look() {
        let mut map = map(1.0);
        map.mouse_motion(3.0, 1.0);
        map.sample_frame(FRAME);

        let first = map.end_tick();
        let second = map.end_tick();
        let third = map.end_tick();

        assert_eq!(first.look(), (3.0, 1.0));
        assert_eq!(second.look(), (0.0, 0.0));
        assert_eq!(third.look(), (0.0, 0.0));
    }

    #[test]
    fn reset_look_discards_pending_look() {
        let mut map = map(1.0);
        map.mouse_motion(5.0, 5.0);
        map.sample_frame(FRAME);
        map.mouse_motion(1.0, 1.0);

        map.reset_look();

        assert_eq!(map.pending_look(), (0.0, 0.0));
        map.sample_frame(FRAME);
        assert_eq!(map.end_tick().look(), (0.0, 0.0));
    }

    #[test]
    fn source_sensitivity_turns_like_source() {
        let rows = [
            (1.0f32, 1000.0f64, 22.0f32),
            (3.0, 1000.0, 66.0),
            (2.5, 400.0, 22.0),
        ];

        for (sensitivity, counts, degrees) in rows {
            let mut map = map(source_look_per_count(sensitivity));

            map.mouse_motion(counts, 0.0);
            map.sample_frame(FRAME);
            let (yaw, pitch) = map.end_tick().look();

            let turned = yaw.to_degrees();
            assert!(
                (turned - degrees).abs() < 1e-3,
                "sensitivity {sensitivity}, {counts} counts: turned {turned} degrees, want {degrees}"
            );
            assert_eq!(pitch, 0.0, "sensitivity {sensitivity}");
        }
    }

    #[test]
    fn source_sensitivity_scales_vertical_counts_the_same() {
        let mut map = map(source_look_per_count(3.0));

        map.mouse_motion(0.0, 1000.0);
        map.sample_frame(FRAME);
        let (yaw, pitch) = map.end_tick().look();

        assert_eq!(yaw, 0.0);
        assert!((pitch.to_degrees() - 66.0).abs() < 1e-3, "pitch {pitch}");
    }

    #[test]
    fn source_degrees_per_count_is_point_zero_two_two() {
        assert_eq!(SOURCE_DEGREES_PER_COUNT, 0.022);
        assert!((source_look_per_count(1.0).to_degrees() - 0.022).abs() < 1e-6);
    }

    fn inverted_map(look_per_count: f32) -> ActionMap<TestAction> {
        let mut map = pad_map(look_per_count);
        map.set_look(LookSettings {
            invert_y: true,
            acceleration: 0.0,
            ..LookSettings::raw(look_per_count)
        });
        map
    }

    #[test]
    fn invert_y_flips_mouse_pitch() {
        let mut normal = map(1.0);
        let mut inverted = inverted_map(1.0);
        for map in [&mut normal, &mut inverted] {
            map.mouse_motion(2.0, -10.0);
            map.sample_frame(FRAME);
        }

        let normal_look = normal.end_tick().look();
        let inverted_look = inverted.end_tick().look();

        assert_eq!(normal_look, (2.0, -10.0), "mouse up pitches up by default");
        assert_eq!(inverted_look, (2.0, 10.0), "mouse up pitches down inverted");
    }

    #[test]
    fn invert_y_flips_mouse_down_to_pitch_up() {
        let mut map = inverted_map(2.0);

        map.mouse_motion(0.0, 3.0);
        map.sample_frame(FRAME);

        assert_eq!(map.end_tick().look(), (0.0, -6.0));
    }

    #[test]
    fn invert_y_flips_smoothed_mouse_pitch_on_every_tick() {
        let mut normal = smoothed(0.5);
        let mut inverted = smoothed(0.5);
        inverted.set_look(LookSettings {
            look_per_count: 0.5,
            smoothing: true,
            invert_y: true,
            acceleration: 0.0,
        });
        for map in [&mut normal, &mut inverted] {
            map.mouse_motion(40.0, -100.0);
        }

        for _ in 0..3 {
            normal.sample_frame(FRAME);
            inverted.sample_frame(FRAME);
            let want = normal.end_tick().look();
            let got = inverted.end_tick().look();
            assert_eq!(got, (want.0, -want.1));
        }
    }

    #[test]
    fn invert_y_leaves_stick_pitch() {
        let mut map = inverted_map(1.0);

        map.pad_axis(Stick::RightStick, StickAxis::Y, 0.5);
        map.sample_frame(FRAME);
        let look = map.end_tick().look();

        assert_close(look, (0.0, -0.5 * stick_per_frame()));
    }

    #[test]
    fn invert_y_flips_only_the_mouse_share_of_mixed_look() {
        let mut map = inverted_map(1.0);

        map.pad_axis(Stick::RightStick, StickAxis::Y, 1.0);
        map.mouse_motion(0.0, -10.0);
        map.sample_frame(FRAME);
        let look = map.end_tick().look();

        assert_close(look, (0.0, 10.0 - stick_per_frame()));
    }

    #[test]
    fn invert_y_off_by_default_in_raw_settings() {
        assert!(!LookSettings::raw(1.0).invert_y);
    }

    #[test]
    fn full_stick_turns_half_a_turn_per_second_at_default_sensitivity() {
        let mut map = pad_map(source_look_per_count(3.0));
        map.pad_axis(Stick::RightStick, StickAxis::X, 1.0);

        // 64 frames of 15.625 ms make exactly one second.
        for _ in 0..64 {
            map.sample_frame(FRAME);
        }
        let (yaw, _) = map.end_tick().look();

        assert!(
            (yaw - std::f32::consts::PI).abs() < 0.01,
            "turned {} degrees in one second",
            yaw.to_degrees()
        );
    }

    const TEN_MS: Duration = Duration::from_millis(10);

    fn accelerated(look_per_count: f32, acceleration: f32) -> ActionMap<TestAction> {
        let mut map = pad_map(look_per_count);
        map.set_look(LookSettings {
            acceleration,
            ..LookSettings::raw(look_per_count)
        });
        map
    }

    fn assert_near(actual: (f32, f32), expected: (f32, f32)) {
        let near = |a: f32, e: f32| (a - e).abs() <= 1e-4 * e.abs().max(1.0);
        assert!(
            near(actual.0, expected.0) && near(actual.1, expected.1),
            "expected {expected:?}, got {actual:?}"
        );
    }

    /// Total yaw of `counts_per_frame` fed over `frames` frames of `dt` each.
    fn total_yaw(
        mut map: ActionMap<TestAction>,
        counts_per_frame: f64,
        frames: usize,
        dt: Duration,
    ) -> f32 {
        let mut total = 0.0;
        for _ in 0..frames {
            map.mouse_motion(counts_per_frame, 0.0);
            map.sample_frame(dt);
            total += map.end_tick().look().0;
        }
        total
    }

    #[test]
    fn without_acceleration_speed_does_not_change_the_turn() {
        let fast = total_yaw(map(1.0), 100.0, 1, TEN_MS);
        let slow = total_yaw(map(1.0), 10.0, 10, TEN_MS);

        assert_eq!(fast, 100.0);
        assert_eq!(slow, 100.0);
    }

    #[test]
    fn acceleration_turns_a_fast_motion_further() {
        let fast = total_yaw(accelerated(1.0, 0.5), 100.0, 1, TEN_MS);
        let slow = total_yaw(accelerated(1.0, 0.5), 10.0, 10, TEN_MS);

        assert!(fast > slow, "fast {fast}, slow {slow}");
        assert_near((fast, slow), (600.0, 150.0));
    }

    #[test]
    fn zero_strength_acceleration_matches_off() {
        let mut off = pad_map(0.7);
        let mut zero = accelerated(0.7, 0.0);
        for map in [&mut off, &mut zero] {
            map.mouse_motion(123.0, -45.0);
            map.sample_frame(TEN_MS);
        }

        assert_eq!(zero.end_tick().look(), off.end_tick().look());
    }

    #[test]
    fn zero_frame_dt_sample_is_not_accelerated() {
        let mut map = accelerated(2.0, 1000.0);

        map.mouse_motion(10.0, -5.0);
        map.sample_frame(Duration::ZERO);

        assert_eq!(map.end_tick().look(), (20.0, -10.0));
    }

    #[test]
    fn acceleration_speed_is_the_diagonal_counts_per_millisecond() {
        let mut map = accelerated(2.0, 0.1);

        map.mouse_motion(-30.0, 40.0);
        map.sample_frame(TEN_MS);

        // hypot(30, 40) = 50 counts over 10 ms is 5 counts/ms: 2 + 0.1 * 5 per count.
        assert_near(map.end_tick().look(), (-75.0, 100.0));
    }

    #[test]
    fn acceleration_uses_the_smoothed_counts() {
        let mut map = map(1.0);
        map.set_look(LookSettings {
            smoothing: true,
            acceleration: 0.5,
            ..LookSettings::raw(1.0)
        });

        map.mouse_motion(10.0, 4.0);
        map.sample_frame(TEN_MS);

        // Smoothing releases (5, 2) in the first frame.
        let factor = 1.0 + 0.5 * (5.0f32.hypot(2.0) / 10.0);
        assert_near(map.end_tick().look(), (5.0 * factor, 2.0 * factor));
    }

    #[test]
    fn acceleration_scales_with_the_frame_duration() {
        let mut short = accelerated(1.0, 0.5);
        let mut long = accelerated(1.0, 0.5);

        short.mouse_motion(100.0, 0.0);
        short.sample_frame(Duration::from_millis(5));
        long.mouse_motion(100.0, 0.0);
        long.sample_frame(Duration::from_millis(20));

        assert_near(short.end_tick().look(), (100.0 * (1.0 + 0.5 * 20.0), 0.0));
        assert_near(long.end_tick().look(), (100.0 * (1.0 + 0.5 * 5.0), 0.0));
    }

    #[test]
    fn stick_is_not_accelerated() {
        let mut off = pad_map(1.0);
        let mut on = accelerated(1.0, 5.0);
        for map in [&mut off, &mut on] {
            map.pad_axis(Stick::RightStick, StickAxis::X, 1.0);
            map.pad_axis(Stick::RightStick, StickAxis::Y, -0.5);
            map.sample_frame(FRAME);
        }

        assert_eq!(on.end_tick().look(), off.end_tick().look());
    }

    #[test]
    fn acceleration_applies_only_to_the_mouse_share_of_mixed_look() {
        let mut map = accelerated(1.0, 0.5);

        map.pad_axis(Stick::RightStick, StickAxis::X, 1.0);
        map.mouse_motion(100.0, 0.0);
        map.sample_frame(TEN_MS);
        let stick = PAD_LOOK_PER_SECOND * TEN_MS.as_secs_f32();

        assert_near(map.end_tick().look(), (600.0 + stick, 0.0));
    }

    mod proptests {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #[test]
            fn acceleration_never_reduces_the_turn(
                dx in -500i32..500,
                dy in -500i32..500,
                dt_micros in 0u64..50_000,
                acceleration in 0.0f32..2.0,
                look_per_count in 0.001f32..3.0,
            ) {
                let dt = Duration::from_micros(dt_micros);
                let mut plain = map(look_per_count);
                let mut fast = accelerated(look_per_count, acceleration);
                for map in [&mut plain, &mut fast] {
                    map.mouse_motion(f64::from(dx), f64::from(dy));
                    map.sample_frame(dt);
                }

                let plain = plain.end_tick().look();
                let fast = fast.end_tick().look();

                prop_assert!(fast.0.abs() >= plain.0.abs(), "yaw {fast:?} vs {plain:?}");
                prop_assert!(fast.1.abs() >= plain.1.abs(), "pitch {fast:?} vs {plain:?}");
            }

            #[test]
            fn prop_turn_total_is_independent_of_frame_split(
                counts in proptest::collection::vec(-40i32..40, 1..24),
                frames_per_tick in proptest::collection::vec(1usize..5, 1..6),
            ) {
                let mut whole = map(1.0);
                for &count in &counts {
                    whole.mouse_motion(f64::from(count), 0.0);
                }
                whole.sample_frame(FRAME);
                let expected = whole.end_tick().look();

                let mut split = map(1.0);
                let mut total = (0.0f32, 0.0f32);
                let mut feed = counts.iter();
                for &frames in &frames_per_tick {
                    for _ in 0..frames {
                        if let Some(&count) = feed.next() {
                            split.mouse_motion(f64::from(count), 0.0);
                        }
                        split.sample_frame(FRAME);
                    }
                    let look = split.end_tick().look();
                    total = (total.0 + look.0, total.1 + look.1);
                }
                for &count in feed {
                    split.mouse_motion(f64::from(count), 0.0);
                }
                split.sample_frame(FRAME);
                let look = split.end_tick().look();
                total = (total.0 + look.0, total.1 + look.1);

                prop_assert_eq!(total, expected);
            }
        }
    }

    #[test]
    fn discard_edges_keeps_held_and_pending_look() {
        let mut map = map(2.0);
        map.key(Key::W, true);
        map.key(Key::ArrowUp, true);
        map.key(Key::ArrowUp, false);
        map.key(Key::Space, true);
        map.key(Key::Space, false);
        map.pointer_moved(10.0, 20.0);
        map.mouse_button(MouseButton::Left, true);
        map.mouse_motion(3.0, -1.0);
        map.sample_frame(FRAME);
        let pending = map.pending_look();

        map.discard_edges();
        let frame = map.end_tick();

        assert_eq!(pending, (6.0, -2.0));
        for action in [TestAction::MoveForward, TestAction::Jump, TestAction::Fire] {
            assert!(!frame.pressed(action), "{action:?} pressed");
            assert!(!frame.released(action), "{action:?} released");
        }
        assert!(frame.held(TestAction::MoveForward), "W is still down");
        assert!(
            frame.held(TestAction::Fire),
            "the mouse button is still down"
        );
        assert!(!frame.held(TestAction::Jump));
        assert_eq!(frame.look(), pending);
        assert_eq!(frame.press_pointer(), None);
        assert_eq!(frame.pointer(), Some((10.0, 20.0)));
    }

    use proptest::prelude::*;

    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Weapon {
        Reload,
        Check,
    }

    impl Action for Weapon {
        type State = ();

        const ALL: &'static [Self] = &[Weapon::Reload, Weapon::Check];

        fn name(self) -> &'static str {
            match self {
                Weapon::Reload => "reload",
                Weapon::Check => "check",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                Weapon::Reload => const { &[Binding::key(Key::R)] },
                Weapon::Check => const { &[Binding::key(Key::R).held()] },
            }
        }
    }

    /// Same shape as `Weapon`, with a longer hold threshold.
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Slow {
        Reload,
        Check,
    }

    impl Action for Slow {
        type State = ();

        const ALL: &'static [Self] = &[Slow::Reload, Slow::Check];
        const HOLD_TICKS: u32 = 30;

        fn name(self) -> &'static str {
            match self {
                Slow::Reload => "reload",
                Slow::Check => "check",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                Slow::Reload => const { &[Binding::key(Key::R)] },
                Slow::Check => const { &[Binding::key(Key::R).held()] },
            }
        }
    }

    const HOLD: usize = crate::bindings::DEFAULT_HOLD_TICKS as usize;

    fn weapon_map() -> ActionMap<Weapon> {
        let (bindings, warnings) = ActionBindings::<Weapon>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        ActionMap::new(bindings, 1.0)
    }

    fn ticks<A: Action>(map: &mut ActionMap<A>, count: usize) -> Vec<ActionFrame<A>> {
        (0..count).map(|_| map.end_tick()).collect()
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Mover {
        Sprint,
        Jump,
        Check,
    }

    impl Action for Mover {
        type State = ();

        const ALL: &'static [Self] = &[Mover::Sprint, Mover::Jump, Mover::Check];

        fn name(self) -> &'static str {
            match self {
                Mover::Sprint => "sprint",
                Mover::Jump => "jump",
                Mover::Check => "check",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                Mover::Sprint => const { &[Binding::key(Key::Shift)] },
                Mover::Jump => const { &[Binding::key(Key::Space)] },
                Mover::Check => const { &[Binding::key(Key::R).held()] },
            }
        }

        fn toggleable(self) -> bool {
            self == Mover::Sprint
        }
    }

    fn mover_map(mode: ActionMode) -> ActionMap<Mover> {
        let (mut bindings, _) = ActionBindings::<Mover>::load(&BTreeMap::new());
        bindings.set_mode(Mover::Sprint, mode);
        ActionMap::new(bindings, 1.0)
    }

    #[test]
    fn toggle_mode_latches_on_press() {
        let mut map = mover_map(ActionMode::Toggle);

        map.key(Key::Shift, true);
        let down = map.end_tick();
        map.key(Key::Shift, false);
        let up = map.end_tick();
        let later = map.end_tick();

        assert!(down.held(Mover::Sprint));
        assert!(down.pressed(Mover::Sprint));
        assert!(up.held(Mover::Sprint), "still held after the release");
        assert!(!up.released(Mover::Sprint));
        assert!(!up.pressed(Mover::Sprint));
        assert!(later.held(Mover::Sprint));
        assert!(!later.released(Mover::Sprint));
    }

    #[test]
    fn toggle_mode_latches_a_press_and_release_in_one_tick() {
        let mut map = mover_map(ActionMode::Toggle);

        map.key(Key::Shift, true);
        map.key(Key::Shift, false);
        let frame = map.end_tick();
        let next = map.end_tick();

        assert!(frame.held(Mover::Sprint));
        assert!(frame.pressed(Mover::Sprint));
        assert!(next.held(Mover::Sprint));
    }

    #[test]
    fn toggle_mode_leaves_other_actions_following_their_keys() {
        let mut map = mover_map(ActionMode::Toggle);

        map.key(Key::Space, true);
        let down = map.end_tick();
        map.key(Key::Space, false);
        let up = map.end_tick();

        assert!(down.held(Mover::Jump));
        assert!(!down.held(Mover::Sprint));
        assert!(!up.held(Mover::Jump));
        assert!(up.released(Mover::Jump));
    }

    #[test]
    fn second_press_clears_the_toggle() {
        let mut map = mover_map(ActionMode::Toggle);
        map.key(Key::Shift, true);
        map.key(Key::Shift, false);
        map.end_tick();

        map.key(Key::Shift, true);
        let second = map.end_tick();
        map.key(Key::Shift, false);
        let up = map.end_tick();
        let later = map.end_tick();

        assert!(second.released(Mover::Sprint), "released in that tick");
        assert!(!second.held(Mover::Sprint));
        assert!(!second.pressed(Mover::Sprint));
        assert!(!up.held(Mover::Sprint));
        assert!(!up.released(Mover::Sprint));
        assert!(!later.held(Mover::Sprint));
    }

    #[test]
    fn third_press_latches_again() {
        let mut map = mover_map(ActionMode::Toggle);

        for _ in 0..2 {
            map.key(Key::Shift, true);
            map.end_tick();
            map.key(Key::Shift, false);
            map.end_tick();
        }
        map.key(Key::Shift, true);
        let third = map.end_tick();
        map.key(Key::Shift, false);
        let up = map.end_tick();

        assert!(third.held(Mover::Sprint));
        assert!(third.pressed(Mover::Sprint));
        assert!(up.held(Mover::Sprint), "latched again past the release");
    }

    #[test]
    fn os_key_repeat_does_not_flip_the_toggle() {
        let mut map = mover_map(ActionMode::Toggle);

        map.key(Key::Shift, true);
        map.end_tick();
        map.key(Key::Shift, true);
        let repeat = map.end_tick();
        map.key(Key::Shift, false);
        let up = map.end_tick();

        assert!(repeat.held(Mover::Sprint));
        assert!(!repeat.released(Mover::Sprint));
        assert!(up.held(Mover::Sprint), "one press latched once");
    }

    #[test]
    fn release_all_clears_the_toggle() {
        type Interrupt = fn(&mut ActionMap<Mover>);
        let interruptions: [(&str, Interrupt); 2] = [
            ("focus lost", |map| {
                handle_window_event(map, &WindowEvent::Focused(false));
            }),
            ("release_all", |map| map.release_all()),
        ];

        for (name, interrupt) in interruptions {
            let mut map = mover_map(ActionMode::Toggle);
            map.key(Key::Shift, true);
            map.key(Key::Shift, false);
            map.end_tick();

            interrupt(&mut map);
            let frame = map.end_tick();
            let next = map.end_tick();

            assert!(!frame.held(Mover::Sprint), "{name}");
            assert!(frame.released(Mover::Sprint), "{name}");
            assert!(!next.held(Mover::Sprint), "{name}");
            assert!(!next.released(Mover::Sprint), "{name}");
        }
    }

    #[test]
    fn a_press_after_release_all_latches_again() {
        let mut map = mover_map(ActionMode::Toggle);
        map.key(Key::Shift, true);
        map.key(Key::Shift, false);
        map.end_tick();
        map.release_all();
        map.end_tick();

        map.key(Key::Shift, true);
        let frame = map.end_tick();

        assert!(frame.held(Mover::Sprint));
        assert!(frame.pressed(Mover::Sprint));
    }

    #[test]
    fn pad_disconnect_keeps_the_toggle() {
        let (mut bindings, _) = ActionBindings::<Mover>::load(&BTreeMap::new());
        bindings.set_mode(Mover::Sprint, ActionMode::Toggle);
        bindings.set(
            Mover::Sprint,
            vec![Binding::pad(PadInput::Button(PadButton::LeftThumb))],
        );
        let mut map = ActionMap::new(bindings, 1.0);
        map.pad_button(PadButton::LeftThumb, true);
        map.pad_button(PadButton::LeftThumb, false);
        map.end_tick();

        map.pad_disconnected();
        let frame = map.end_tick();

        assert!(frame.held(Mover::Sprint));
        assert!(!frame.released(Mover::Sprint));
    }

    #[test]
    fn hold_mode_follows_the_key() {
        let (untouched, _) = ActionBindings::<Mover>::load(&BTreeMap::new());
        let maps = [
            ("explicit hold", mover_map(ActionMode::Hold)),
            ("default", ActionMap::new(untouched, 1.0)),
        ];

        for (mode, mut map) in maps {
            map.key(Key::Shift, true);
            let down = map.end_tick();
            map.key(Key::Shift, false);
            let up = map.end_tick();

            assert!(down.held(Mover::Sprint), "{mode:?}");
            assert!(down.pressed(Mover::Sprint), "{mode:?}");
            assert!(!up.held(Mover::Sprint), "{mode:?}");
            assert!(up.released(Mover::Sprint), "{mode:?}");
        }
    }

    #[test]
    fn toggle_mode_latches_the_resolved_chord_and_hold_mask() {
        let chord = Modifiers::CTRL.and(Modifiers::SHIFT);
        let mapped = |binding: Binding| {
            let (mut bindings, _) = ActionBindings::<Mover>::load(&BTreeMap::new());
            bindings.set_mode(Mover::Sprint, ActionMode::Toggle);
            bindings.set(Mover::Sprint, vec![binding]);
            ActionMap::new(bindings, 1.0)
        };

        let mut map = mapped(Binding::key(Key::Q).with(chord));
        map.key(Key::Q, true);
        map.key(Key::Q, false);
        let bare = map.end_tick();
        map.key(Key::Shift, true);
        map.key(Key::Q, true);
        map.key(Key::Q, false);
        let partial = map.end_tick();
        map.key(Key::Ctrl, true);
        map.key(Key::Q, true);
        let full = map.end_tick();
        map.key(Key::Q, false);
        map.key(Key::Ctrl, false);
        map.key(Key::Shift, false);
        let released = map.end_tick();
        let later = map.end_tick();

        assert!(!bare.held(Mover::Sprint), "Q alone is not the chord");
        assert!(!partial.held(Mover::Sprint), "Shift+Q is not the chord");
        assert!(full.held(Mover::Sprint) && full.pressed(Mover::Sprint));
        assert!(released.held(Mover::Sprint), "latched past the release");
        assert!(later.held(Mover::Sprint));

        let mut map = mapped(Binding::key(Key::Space).held());
        map.key(Key::Space, true);
        let waiting = ticks(&mut map, HOLD - 1);
        let matured = map.end_tick();
        map.key(Key::Space, false);
        let up = map.end_tick();

        assert!(waiting.iter().all(|f| !f.held(Mover::Sprint)));
        assert!(matured.held(Mover::Sprint) && matured.pressed(Mover::Sprint));
        assert!(up.held(Mover::Sprint), "latched past the release");
        assert!(!up.released(Mover::Sprint));
    }

    #[test]
    fn tap_on_a_split_key_flips_the_toggle() {
        let (mut bindings, _) = ActionBindings::<Mover>::load(&BTreeMap::new());
        bindings.set_mode(Mover::Sprint, ActionMode::Toggle);
        bindings.set(Mover::Sprint, vec![Binding::key(Key::R)]);
        let mut map = ActionMap::new(bindings, 1.0);
        map.key(Key::R, true);
        let down = ticks(&mut map, 5);

        map.key(Key::R, false);
        let first = map.end_tick();
        let after = map.end_tick();
        map.key(Key::R, true);
        map.key(Key::R, false);
        let second = map.end_tick();
        let end = map.end_tick();

        assert!(down.iter().all(|f| !f.held(Mover::Sprint)));
        assert!(first.held(Mover::Sprint), "the tap latches the toggle");
        assert!(first.pressed(Mover::Sprint));
        assert!(after.held(Mover::Sprint));
        assert!(!second.held(Mover::Sprint), "the next tap clears it");
        assert!(second.released(Mover::Sprint));
        assert!(!end.held(Mover::Sprint));
    }

    #[test]
    fn tap_on_a_split_key_presses_on_release() {
        for down_ticks in [5, 17] {
            let mut map = weapon_map();
            map.key(Key::R, true);
            let down = ticks(&mut map, down_ticks);

            map.key(Key::R, false);
            let up = map.end_tick();

            for (index, frame) in down.iter().enumerate() {
                for action in Weapon::ALL {
                    assert!(
                        !frame.held(*action),
                        "{action:?} held in tick {index} of {down_ticks}"
                    );
                    assert!(
                        !frame.pressed(*action),
                        "{action:?} pressed in tick {index} of {down_ticks}"
                    );
                }
            }
            assert!(up.pressed(Weapon::Reload), "{down_ticks} ticks down");
            assert!(up.released(Weapon::Reload), "{down_ticks} ticks down");
            assert!(!up.held(Weapon::Reload), "{down_ticks} ticks down");
            assert!(!up.pressed(Weapon::Check), "{down_ticks} ticks down");
            assert!(!up.held(Weapon::Check), "{down_ticks} ticks down");
        }
    }

    #[test]
    fn release_in_the_tick_after_maturing_does_not_tap() {
        let mut map = weapon_map();
        map.key(Key::R, true);
        let down = ticks(&mut map, 18);

        map.key(Key::R, false);
        let up = map.end_tick();

        assert!(down[17].pressed(Weapon::Check), "pressed in tick 18");
        assert!(up.released(Weapon::Check));
        assert!(!up.held(Weapon::Check));
        assert!(!up.pressed(Weapon::Reload));
        assert!(!up.released(Weapon::Reload));
    }

    #[test]
    fn press_and_release_in_one_tick_still_taps() {
        let mut map = weapon_map();

        map.key(Key::R, true);
        map.key(Key::R, false);
        let frame = map.end_tick();
        let next = map.end_tick();

        assert!(frame.pressed(Weapon::Reload));
        assert!(frame.released(Weapon::Reload));
        assert!(!frame.held(Weapon::Reload));
        assert!(!frame.pressed(Weapon::Check));
        assert!(!next.pressed(Weapon::Reload));
        assert!(!next.released(Weapon::Reload));
    }

    #[test]
    fn hold_presses_in_the_tick_it_matures() {
        assert_eq!(HOLD, 18, "the engine default threshold");
        let mut map = weapon_map();
        map.key(Key::R, true);

        let frames = ticks(&mut map, HOLD + 1);

        for (index, frame) in frames.iter().enumerate() {
            let tick = index + 1;
            assert_eq!(frame.pressed(Weapon::Check), tick == HOLD, "tick {tick}");
            assert_eq!(frame.held(Weapon::Check), tick >= HOLD, "tick {tick}");
            assert!(!frame.pressed(Weapon::Reload), "tick {tick}");
            assert!(!frame.held(Weapon::Reload), "tick {tick}");
        }
    }

    #[test]
    fn hold_action_stays_held_until_release() {
        let mut map = weapon_map();
        map.key(Key::R, true);
        let frames = ticks(&mut map, 30);

        map.key(Key::R, false);
        let up = map.end_tick();

        for (index, frame) in frames.iter().enumerate() {
            let tick = index + 1;
            assert_eq!(frame.held(Weapon::Check), tick >= HOLD, "tick {tick}");
            assert!(!frame.pressed(Weapon::Reload), "tick {tick}");
            assert!(!frame.released(Weapon::Check), "tick {tick}");
        }
        assert!(up.released(Weapon::Check));
        assert!(!up.held(Weapon::Check));
        assert!(!up.pressed(Weapon::Reload), "a matured hold is not a tap");
        assert!(!up.released(Weapon::Reload));
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum StickWeapon {
        Reload,
        Check,
    }

    impl Action for StickWeapon {
        type State = ();

        const ALL: &'static [Self] = &[StickWeapon::Reload, StickWeapon::Check];

        fn name(self) -> &'static str {
            match self {
                StickWeapon::Reload => "reload",
                StickWeapon::Check => "check",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            const UP: PadInput = PadInput::Stick(Stick::LeftStick, StickDir::Up);
            match self {
                StickWeapon::Reload => const { &[Binding::pad(UP)] },
                StickWeapon::Check => const { &[Binding::pad(UP).held()] },
            }
        }
    }

    #[test]
    fn hold_works_on_a_stick_direction() {
        let (bindings, warnings) = ActionBindings::<StickWeapon>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        let mut map = ActionMap::new(bindings, 1.0);

        map.pad_axis(Stick::LeftStick, StickAxis::Y, 1.0);
        let held = ticks(&mut map, HOLD);
        map.pad_axis(Stick::LeftStick, StickAxis::Y, 0.0);
        let up = map.end_tick();
        map.pad_axis(Stick::LeftStick, StickAxis::Y, 1.0);
        let tap_down = ticks(&mut map, 3);
        map.pad_axis(Stick::LeftStick, StickAxis::Y, 0.0);
        let tap_up = map.end_tick();

        for (index, frame) in held.iter().enumerate() {
            let tick = index + 1;
            assert_eq!(
                frame.pressed(StickWeapon::Check),
                tick == HOLD,
                "tick {tick}"
            );
            assert!(!frame.pressed(StickWeapon::Reload), "tick {tick}");
        }
        assert!(up.released(StickWeapon::Check));
        assert!(
            !up.pressed(StickWeapon::Reload),
            "a matured hold is not a tap"
        );
        for frame in &tap_down {
            assert!(!frame.pressed(StickWeapon::Reload));
            assert!(!frame.pressed(StickWeapon::Check));
        }
        assert!(tap_up.pressed(StickWeapon::Reload));
        assert!(tap_up.released(StickWeapon::Reload));
        assert!(!tap_up.held(StickWeapon::Reload));
        assert!(!tap_up.pressed(StickWeapon::Check));
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Reload {
        Reload,
    }

    impl Action for Reload {
        type State = ();

        const ALL: &'static [Self] = &[Reload::Reload];

        fn name(self) -> &'static str {
            "reload"
        }

        fn default_bindings(self) -> &'static [Binding] {
            const { &[Binding::key(Key::R), Binding::key(Key::R).held()] }
        }
    }

    #[test]
    fn one_action_on_a_key_and_its_hold() {
        let (bindings, warnings) = ActionBindings::<Reload>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        let mut map = ActionMap::new(bindings, 1.0);

        map.key(Key::R, true);
        let tap_down = ticks(&mut map, 3);
        map.key(Key::R, false);
        let tap_up = map.end_tick();
        map.key(Key::R, true);
        let hold_down = ticks(&mut map, HOLD + 2);
        map.key(Key::R, false);
        let hold_up = map.end_tick();

        for frame in &tap_down {
            assert!(!frame.pressed(Reload::Reload));
            assert!(!frame.held(Reload::Reload));
        }
        assert!(tap_up.pressed(Reload::Reload));
        assert!(tap_up.released(Reload::Reload));
        assert!(!tap_up.held(Reload::Reload));
        for (index, frame) in hold_down.iter().enumerate() {
            let tick = index + 1;
            assert_eq!(frame.pressed(Reload::Reload), tick == HOLD, "tick {tick}");
            assert_eq!(frame.held(Reload::Reload), tick >= HOLD, "tick {tick}");
            assert!(!frame.released(Reload::Reload), "tick {tick}");
        }
        assert!(hold_up.released(Reload::Reload));
        assert!(!hold_up.held(Reload::Reload));
        assert!(
            !hold_up.pressed(Reload::Reload),
            "no extra press on release"
        );
    }

    #[test]
    fn repress_in_the_release_tick_starts_a_new_hold() {
        let mut map = weapon_map();
        map.key(Key::R, true);
        ticks(&mut map, 10);

        map.key(Key::R, false);
        map.key(Key::R, true);
        let repress = map.end_tick();
        let rest = ticks(&mut map, HOLD - 1);

        assert!(repress.pressed(Weapon::Reload));
        assert!(repress.released(Weapon::Reload));
        assert!(!repress.pressed(Weapon::Check));
        assert!(!repress.held(Weapon::Check));
        for (index, frame) in rest.iter().enumerate() {
            let tick = index + 2;
            assert_eq!(frame.pressed(Weapon::Check), tick == HOLD, "tick {tick}");
            assert_eq!(frame.held(Weapon::Check), tick >= HOLD, "tick {tick}");
            assert!(!frame.pressed(Weapon::Reload), "tick {tick}");
        }
    }

    #[test]
    fn pressed_while_paused_edges_are_discarded_but_counter_waits_for_ticks() {
        let mut map = weapon_map();
        map.key(Key::R, true);
        let before = ticks(&mut map, 5);

        map.discard_edges();
        map.discard_edges();
        map.discard_edges();
        let after = ticks(&mut map, HOLD - 5);

        for frame in &before {
            assert!(!frame.pressed(Weapon::Check));
        }
        let (last, early) = after.split_last().expect("some ticks after the pause");
        for frame in early {
            assert!(!frame.pressed(Weapon::Check));
            assert!(!frame.held(Weapon::Check));
        }
        assert!(last.pressed(Weapon::Check), "matures on the 18th end_tick");
        assert!(last.held(Weapon::Check));
    }

    /// `Weapon`'s split R beside a plain Jump on Space.
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum WeaponAndJump {
        Reload,
        Check,
        Jump,
    }

    impl Action for WeaponAndJump {
        type State = ();

        const ALL: &'static [Self] = &[
            WeaponAndJump::Reload,
            WeaponAndJump::Check,
            WeaponAndJump::Jump,
        ];

        fn name(self) -> &'static str {
            match self {
                WeaponAndJump::Reload => "reload",
                WeaponAndJump::Check => "check",
                WeaponAndJump::Jump => "jump",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                WeaponAndJump::Reload => const { &[Binding::key(Key::R)] },
                WeaponAndJump::Check => const { &[Binding::key(Key::R).held()] },
                WeaponAndJump::Jump => const { &[Binding::key(Key::Space)] },
            }
        }
    }

    #[test]
    fn key_without_a_hold_binding_presses_on_press() {
        let (bindings, warnings) = ActionBindings::<WeaponAndJump>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        let mut map = ActionMap::new(bindings, 1.0);

        map.key(Key::Space, true);
        let frame = map.end_tick();

        assert!(frame.pressed(WeaponAndJump::Jump));
        assert!(frame.held(WeaponAndJump::Jump));
        assert!(!frame.pressed(WeaponAndJump::Reload));
        assert!(!frame.pressed(WeaponAndJump::Check));
    }

    #[test]
    fn hold_works_on_every_input_kind() {
        type Press = fn(&mut ActionMap<Weapon>, bool);
        let cases: [(&str, Binding, Press); 3] = [
            ("R", Binding::key(Key::R), |m, down| m.key(Key::R, down)),
            (
                "Mouse Right",
                Binding::mouse(MouseButton::Right),
                |m, down| m.mouse_button(MouseButton::Right, down),
            ),
            (
                "Pad West",
                Binding::pad(PadInput::Button(PadButton::West)),
                |m, down| m.pad_button(PadButton::West, down),
            ),
        ];

        for (name, plain, press) in cases {
            let (mut bindings, _) = ActionBindings::<Weapon>::load(&BTreeMap::new());
            bindings.set(Weapon::Reload, vec![plain]);
            bindings.set(Weapon::Check, vec![plain.held()]);
            let mut map = ActionMap::new(bindings, 1.0);
            press(&mut map, true);

            let frames = ticks(&mut map, HOLD);

            let matured = frames.last().unwrap();
            assert!(matured.pressed(Weapon::Check), "{name}");
            assert!(matured.held(Weapon::Check), "{name}");
            for frame in &frames {
                assert!(!frame.pressed(Weapon::Reload), "{name}");
                assert!(!frame.held(Weapon::Reload), "{name}");
            }
            assert!(!frames[HOLD - 2].pressed(Weapon::Check), "{name}");
        }
    }

    #[test]
    fn game_threshold_overrides_the_default() {
        let (bindings, _) = ActionBindings::<Slow>::load(&BTreeMap::new());
        let mut tapped = ActionMap::new(bindings.clone(), 1.0);
        tapped.key(Key::R, true);
        let down = ticks(&mut tapped, 20);
        tapped.key(Key::R, false);
        let up = tapped.end_tick();
        let mut held = ActionMap::new(bindings, 1.0);
        held.key(Key::R, true);

        let frames = ticks(&mut held, 30);

        for frame in &down {
            assert!(!frame.pressed(Slow::Check));
            assert!(!frame.held(Slow::Check));
        }
        assert!(up.pressed(Slow::Reload));
        assert!(!up.pressed(Slow::Check));
        assert!(!frames[28].pressed(Slow::Check), "29th tick");
        assert!(frames[29].pressed(Slow::Check), "30th tick");
    }

    #[test]
    fn release_all_mid_hold_fires_nothing() {
        let mut map = weapon_map();
        map.key(Key::R, true);
        let down = ticks(&mut map, 10);

        map.release_all();
        let lost = map.end_tick();
        map.key(Key::R, false);
        let after = map.end_tick();

        for frame in down.iter().chain([&lost, &after]) {
            for action in Weapon::ALL {
                assert!(!frame.pressed(*action), "{action:?}");
                assert!(!frame.held(*action), "{action:?}");
            }
        }
    }

    #[test]
    fn frame_samples_do_not_advance_a_hold() {
        let mut map = weapon_map();
        map.key(Key::R, true);

        let frames: Vec<_> = (0..HOLD)
            .map(|_| {
                map.sample_frame(FRAME);
                map.end_tick()
            })
            .collect();

        assert!(!frames[HOLD - 2].held(Weapon::Check));
        assert!(frames[HOLD - 1].pressed(Weapon::Check));
        assert!(frames[HOLD - 1].held(Weapon::Check));
    }

    #[test]
    fn pad_disconnected_mid_hold_fires_nothing() {
        let west = Binding::pad(PadInput::Button(PadButton::West));
        let (mut bindings, _) = ActionBindings::<Weapon>::load(&BTreeMap::new());
        bindings.set(Weapon::Reload, vec![west]);
        bindings.set(Weapon::Check, vec![west.held()]);
        let mut map = ActionMap::new(bindings, 1.0);
        map.pad_button(PadButton::West, true);
        let down = ticks(&mut map, 10);

        map.pad_disconnected();
        let lost = map.end_tick();
        let next = map.end_tick();
        map.pad_button(PadButton::West, false);
        let after = map.end_tick();

        for frame in down.iter().chain([&lost, &next, &after]) {
            for action in Weapon::ALL {
                assert!(!frame.pressed(*action), "{action:?}");
                assert!(!frame.released(*action), "{action:?}");
                assert!(!frame.held(*action), "{action:?}");
            }
        }
    }

    #[test]
    fn pad_disconnected_drops_a_pending_pad_window_without_firing() {
        let west = Binding::pad(PadInput::Button(PadButton::West));
        let (mut bindings, _) = ActionBindings::<Weapon>::load(&BTreeMap::new());
        bindings.set(Weapon::Reload, vec![west]);
        bindings.set(Weapon::Check, vec![west.doubled()]);
        let mut map = ActionMap::new(bindings, 1.0);
        map.pad_button(PadButton::West, true);
        map.pad_button(PadButton::West, false);
        let tapped = map.end_tick();

        map.pad_disconnected();
        let after = ticks(&mut map, DOUBLE + 2);

        for frame in std::iter::once(&tapped).chain(&after) {
            for action in Weapon::ALL {
                assert!(!frame.pressed(*action), "{action:?}");
                assert!(!frame.released(*action), "{action:?}");
                assert!(!frame.held(*action), "{action:?}");
            }
        }
    }

    /// The window of a key survives a pad disconnect: only pad bindings are released.
    #[test]
    fn pad_disconnected_keeps_a_pending_key_window() {
        let mut map = inspector_map();
        tap(&mut map, Key::Y);
        let first = map.end_tick();

        map.pad_disconnected();
        tap(&mut map, Key::Y);
        let second = map.end_tick();

        assert!(!first.pressed(Inspector::Inspect));
        assert!(second.pressed(Inspector::Inspect));
        assert!(!second.pressed(Inspector::Reload));
    }

    /// `Weapon` with the hold action first, so the tapped action is not at index 0.
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum HoldFirst {
        Check,
        Reload,
    }

    impl Action for HoldFirst {
        type State = ();

        const ALL: &'static [Self] = &[HoldFirst::Check, HoldFirst::Reload];

        fn name(self) -> &'static str {
            match self {
                HoldFirst::Check => "check",
                HoldFirst::Reload => "reload",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                HoldFirst::Check => const { &[Binding::key(Key::R).held()] },
                HoldFirst::Reload => const { &[Binding::key(Key::R)] },
            }
        }
    }

    #[test]
    fn a_tap_presses_only_the_tapped_action() {
        let (bindings, warnings) = ActionBindings::<HoldFirst>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        let mut map = ActionMap::new(bindings, 1.0);

        map.key(Key::R, true);
        ticks(&mut map, 3);
        map.key(Key::R, false);
        let up = map.end_tick();

        assert!(up.pressed(HoldFirst::Reload));
        assert!(up.released(HoldFirst::Reload));
        assert!(!up.pressed(HoldFirst::Check));
        assert!(!up.released(HoldFirst::Check));
    }

    #[test]
    fn tap_does_not_press_an_action_already_held() {
        let (mut bindings, _) = ActionBindings::<Weapon>::load(&BTreeMap::new());
        bindings.set(
            Weapon::Reload,
            vec![Binding::key(Key::R), Binding::key(Key::T)],
        );
        bindings.set(Weapon::Check, vec![Binding::key(Key::R).held()]);
        let mut map = ActionMap::new(bindings, 1.0);
        map.key(Key::T, true);
        let press = map.end_tick();
        map.key(Key::R, true);
        ticks(&mut map, 3);

        map.key(Key::R, false);
        let up = map.end_tick();

        assert!(press.pressed(Weapon::Reload));
        assert!(up.held(Weapon::Reload), "T keeps reload held");
        assert!(!up.pressed(Weapon::Reload));
        assert!(!up.released(Weapon::Reload));
    }

    #[test]
    fn key_repeat_does_not_restart_a_hold() {
        let mut map = weapon_map();
        map.key(Key::R, true);

        let frames: Vec<_> = (0..HOLD)
            .map(|_| {
                map.key(Key::R, true);
                map.end_tick()
            })
            .collect();

        assert!(!frames[HOLD - 2].held(Weapon::Check));
        assert!(frames[HOLD - 1].pressed(Weapon::Check));
        assert!(frames.iter().all(|f| !f.pressed(Weapon::Reload)));
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Gun {
        Reload,
        Unjam,
        Check,
        Fire,
        Bash,
        Descend,
        Sprint,
    }

    impl Action for Gun {
        type State = ();

        const ALL: &'static [Self] = &[
            Gun::Reload,
            Gun::Unjam,
            Gun::Check,
            Gun::Fire,
            Gun::Bash,
            Gun::Descend,
            Gun::Sprint,
        ];

        fn name(self) -> &'static str {
            match self {
                Gun::Reload => "reload",
                Gun::Unjam => "unjam",
                Gun::Check => "check",
                Gun::Fire => "fire",
                Gun::Bash => "bash",
                Gun::Descend => "descend",
                Gun::Sprint => "sprint",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            &[]
        }
    }

    const CTRL: Modifiers = Modifiers::CTRL;
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const ALT: Modifiers = Modifiers::ALT;

    fn gun_map(bound: &[(Gun, Vec<Binding>)]) -> ActionMap<Gun> {
        let (mut bindings, warnings) = ActionBindings::<Gun>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        for (action, list) in bound {
            bindings.set(*action, list.clone());
        }
        ActionMap::new(bindings, 1.0)
    }

    fn reload_and_unjam(unjam: Binding) -> ActionMap<Gun> {
        gun_map(&[
            (Gun::Reload, vec![Binding::key(Key::R)]),
            (Gun::Unjam, vec![unjam]),
        ])
    }

    fn physical(code: KeyCode) -> Key {
        Key::from_winit(PhysicalKey::Code(code)).expect("a named key")
    }

    #[test]
    fn chord_fires_instead_of_the_plain_action() {
        let rows = [
            ("left Ctrl", CTRL, physical(KeyCode::ControlLeft)),
            ("right Ctrl", CTRL, physical(KeyCode::ControlRight)),
            ("Shift", SHIFT, Key::Shift),
            ("Alt", ALT, Key::Alt),
        ];

        for (name, modifiers, modifier_key) in rows {
            let mut map = reload_and_unjam(Binding::key(Key::R).with(modifiers));

            map.key(modifier_key, true);
            map.key(Key::R, true);
            let frame = map.end_tick();

            assert!(frame.pressed(Gun::Unjam), "{name}");
            assert!(frame.held(Gun::Unjam), "{name}");
            assert!(!frame.pressed(Gun::Reload), "{name}");
            assert!(!frame.held(Gun::Reload), "{name}");
        }
    }

    #[test]
    fn chord_works_on_a_mouse_button() {
        let mut map = gun_map(&[
            (Gun::Fire, vec![Binding::mouse(MouseButton::Left)]),
            (
                Gun::Bash,
                vec![Binding::mouse(MouseButton::Left).with(CTRL)],
            ),
        ]);

        map.key(Key::Ctrl, true);
        map.mouse_button(MouseButton::Left, true);
        let frame = map.end_tick();

        assert!(frame.pressed(Gun::Bash));
        assert!(frame.held(Gun::Bash));
        assert!(!frame.pressed(Gun::Fire));
        assert!(!frame.held(Gun::Fire));
    }

    #[test]
    fn unbound_chord_falls_through_to_the_plain_action() {
        let mut map = reload_and_unjam(Binding::key(Key::R).with(CTRL));

        map.key(Key::Shift, true);
        map.key(Key::R, true);
        let frame = map.end_tick();
        map.key(Key::R, false);
        let up = map.end_tick();

        assert!(frame.pressed(Gun::Reload));
        assert!(frame.held(Gun::Reload));
        assert!(!frame.pressed(Gun::Unjam));
        assert!(!frame.held(Gun::Unjam));
        assert!(up.released(Gun::Reload));
        assert!(!up.held(Gun::Reload));
    }

    #[test]
    fn modifier_keeps_its_own_action_during_a_chord() {
        let mut map = gun_map(&[
            (Gun::Descend, vec![Binding::key(Key::Ctrl)]),
            (Gun::Unjam, vec![Binding::key(Key::R).with(CTRL)]),
            (Gun::Reload, vec![Binding::key(Key::R)]),
        ]);

        map.key(Key::Ctrl, true);
        map.key(Key::R, true);
        let frame = map.end_tick();
        let next = map.end_tick();

        assert!(frame.held(Gun::Descend));
        assert!(next.held(Gun::Descend));
        assert!(frame.pressed(Gun::Unjam));
        assert!(frame.held(Gun::Unjam));
        assert!(!frame.pressed(Gun::Reload));
    }

    #[test]
    fn releasing_the_modifier_first_does_not_refire() {
        let mut map = reload_and_unjam(Binding::key(Key::R).with(CTRL));

        map.key(Key::Ctrl, true);
        map.key(Key::R, true);
        let both_down = map.end_tick();
        map.key(Key::Ctrl, false);
        map.key(Key::R, true);
        let ctrl_up = map.end_tick();
        map.key(Key::R, false);
        let r_up = map.end_tick();
        let after = map.end_tick();

        let frames = [&both_down, &ctrl_up, &r_up, &after];
        let unjam_presses = frames.iter().filter(|f| f.pressed(Gun::Unjam)).count();
        assert_eq!(unjam_presses, 1);
        assert!(both_down.pressed(Gun::Unjam));
        assert!(ctrl_up.held(Gun::Unjam), "unjam outlives its modifier");
        assert!(!ctrl_up.released(Gun::Unjam));
        assert!(r_up.released(Gun::Unjam));
        assert!(!r_up.held(Gun::Unjam));
        for frame in frames {
            assert!(!frame.pressed(Gun::Reload));
            assert!(!frame.held(Gun::Reload));
        }
    }

    #[test]
    fn most_specific_bound_chord_wins() {
        let plain = Binding::key(Key::R);
        let on = |modifiers: Modifiers| Binding::key(Key::R).with(modifiers);
        let ctrl_shift = CTRL.and(SHIFT);
        let ctrl_alt = CTRL.and(ALT);
        let shift_alt = SHIFT.and(ALT);
        let both = [Key::Ctrl, Key::Shift];
        let both_reversed = [Key::Shift, Key::Ctrl];
        let shift_alt_keys = [Key::Shift, Key::Alt];
        let alt_shift_keys = [Key::Alt, Key::Shift];
        let all_three = [Key::Ctrl, Key::Shift, Key::Alt];
        let all_three_reversed = [Key::Alt, Key::Shift, Key::Ctrl];
        // (name, binding that should lose, binding that should win, modifier keys held in order)
        let cases = [
            ("Ctrl+R over R", plain, on(CTRL), both.as_slice()),
            (
                "Ctrl+Shift+R over Ctrl+R",
                on(CTRL),
                on(ctrl_shift),
                both.as_slice(),
            ),
            (
                "Ctrl+Shift+R over Ctrl+R, modifiers held in the other order",
                on(CTRL),
                on(ctrl_shift),
                both_reversed.as_slice(),
            ),
            (
                "Ctrl+R over Shift+R, Ctrl first",
                on(SHIFT),
                on(CTRL),
                both.as_slice(),
            ),
            (
                "Ctrl+R over Shift+R, Shift first",
                on(SHIFT),
                on(CTRL),
                both_reversed.as_slice(),
            ),
            (
                "Shift+R over Alt+R, Shift first",
                on(ALT),
                on(SHIFT),
                shift_alt_keys.as_slice(),
            ),
            (
                "Shift+R over Alt+R, Alt first",
                on(ALT),
                on(SHIFT),
                alt_shift_keys.as_slice(),
            ),
            (
                "Ctrl+Alt+R over Shift+Alt+R, Ctrl first",
                on(shift_alt),
                on(ctrl_alt),
                all_three.as_slice(),
            ),
            (
                "Ctrl+Alt+R over Shift+Alt+R, Alt first",
                on(shift_alt),
                on(ctrl_alt),
                all_three_reversed.as_slice(),
            ),
        ];

        for (name, loser, winner, held) in cases {
            for winner_is_earlier in [false, true] {
                let (earlier, later, winning, losing) = if winner_is_earlier {
                    (winner, loser, Gun::Reload, Gun::Unjam)
                } else {
                    (loser, winner, Gun::Unjam, Gun::Reload)
                };
                let mut map = gun_map(&[(Gun::Reload, vec![earlier]), (Gun::Unjam, vec![later])]);
                for &key in held {
                    map.key(key, true);
                }

                map.key(Key::R, true);
                let frame = map.end_tick();

                let label =
                    format!("{name}, winner earlier in the action list: {winner_is_earlier}");
                assert!(frame.pressed(winning), "{label}");
                assert!(frame.held(winning), "{label}");
                assert!(!frame.pressed(losing), "{label}");
                assert!(!frame.held(losing), "{label}");
            }
        }
    }

    #[test]
    fn modifier_pressed_after_the_key_does_not_rechord() {
        let mut map = reload_and_unjam(Binding::key(Key::R).with(CTRL));

        map.key(Key::R, true);
        let first = map.end_tick();
        map.key(Key::Ctrl, true);
        let second = map.end_tick();
        map.key(Key::Ctrl, false);
        let third = map.end_tick();

        assert!(first.pressed(Gun::Reload));
        for frame in [&first, &second, &third] {
            assert!(frame.held(Gun::Reload));
            assert!(!frame.held(Gun::Unjam));
            assert!(!frame.pressed(Gun::Unjam));
        }
        assert!(!second.pressed(Gun::Reload));
    }

    #[test]
    fn hold_of_a_chord_is_its_own_binding() {
        let chord = Binding::key(Key::R).with(CTRL);
        let bound = [
            (Gun::Reload, vec![Binding::key(Key::R)]),
            (Gun::Unjam, vec![chord]),
            (Gun::Check, vec![chord.held()]),
        ];

        let mut tapped = gun_map(&bound);
        tapped.key(Key::Ctrl, true);
        tapped.key(Key::R, true);
        let tap_down = ticks(&mut tapped, 3);
        tapped.key(Key::R, false);
        let tap_up = tapped.end_tick();

        let mut held = gun_map(&bound);
        held.key(Key::Ctrl, true);
        held.key(Key::R, true);
        let hold_down = ticks(&mut held, HOLD);
        held.key(Key::R, false);
        let hold_up = held.end_tick();

        let mut plain = gun_map(&bound);
        plain.key(Key::R, true);
        let plain_down = plain.end_tick();
        let plain_steady = ticks(&mut plain, 3);
        plain.key(Key::R, false);
        let plain_up = plain.end_tick();
        let plain_after = plain.end_tick();

        for frame in &tap_down {
            assert!(!frame.pressed(Gun::Unjam) && !frame.held(Gun::Unjam));
        }
        assert!(tap_up.pressed(Gun::Unjam), "a quick release taps the chord");
        assert!(tap_up.released(Gun::Unjam));
        assert!(!tap_up.pressed(Gun::Check));
        assert!(!tap_up.pressed(Gun::Reload));
        let matured = hold_down.last().unwrap();
        assert!(matured.pressed(Gun::Check));
        assert!(matured.held(Gun::Check));
        assert!(hold_down.iter().all(|f| !f.pressed(Gun::Unjam)));
        assert!(hold_down.iter().all(|f| !f.pressed(Gun::Reload)));
        assert!(hold_up.released(Gun::Check));
        assert!(!hold_up.pressed(Gun::Unjam), "a matured hold is not a tap");
        assert!(
            plain_down.pressed(Gun::Reload),
            "the plain key is not split by the chord's hold"
        );
        assert!(plain_down.held(Gun::Reload));
        assert!(plain_steady.iter().all(|f| f.held(Gun::Reload)));
        assert!(plain_steady.iter().all(|f| !f.pressed(Gun::Reload)));
        assert!(plain_up.released(Gun::Reload));
        assert!(!plain_up.held(Gun::Reload));
        assert!(
            !plain_up.pressed(Gun::Reload) && !plain_after.pressed(Gun::Reload),
            "releasing the plain key is not a second press"
        );
        let plain_frames = [&plain_down, &plain_up, &plain_after];
        assert!(
            plain_frames
                .into_iter()
                .chain(&plain_steady)
                .all(|f| !f.pressed(Gun::Check) && !f.held(Gun::Check)),
            "the chord's hold never fires on the plain key"
        );
    }

    #[test]
    fn pads_ignore_held_modifiers() {
        let west = PadInput::Button(PadButton::West);
        let mut map = gun_map(&[
            (Gun::Descend, vec![Binding::key(Key::Ctrl)]),
            (Gun::Fire, vec![Binding::pad(west)]),
            (Gun::Bash, vec![Binding::pad(west).with(CTRL)]),
        ]);

        map.key(Key::Ctrl, true);
        map.pad_button(PadButton::West, true);
        let frame = map.end_tick();

        assert!(frame.pressed(Gun::Fire));
        assert!(frame.held(Gun::Fire));
        assert!(!frame.pressed(Gun::Bash));
        assert!(!frame.held(Gun::Bash));
    }

    #[test]
    fn tap_of_a_split_chord_uses_the_set_from_press_time() {
        let chord = Binding::key(Key::R).with(CTRL);
        let mut map = gun_map(&[
            (Gun::Reload, vec![Binding::key(Key::R)]),
            (Gun::Unjam, vec![chord]),
            (Gun::Check, vec![chord.held()]),
        ]);

        map.key(Key::Ctrl, true);
        map.key(Key::R, true);
        let down = map.end_tick();
        map.key(Key::Ctrl, false);
        let ctrl_up = map.end_tick();
        map.key(Key::R, false);
        let r_up = map.end_tick();
        let after = map.end_tick();

        let frames = [&down, &ctrl_up, &r_up, &after];
        let unjam_presses = frames.iter().filter(|f| f.pressed(Gun::Unjam)).count();
        assert_eq!(unjam_presses, 1);
        assert!(r_up.pressed(Gun::Unjam), "the tap lands on release");
        for frame in frames {
            assert!(!frame.pressed(Gun::Reload));
            assert!(!frame.held(Gun::Reload));
            assert!(!frame.pressed(Gun::Check));
            assert!(!frame.held(Gun::Check));
        }
    }

    #[test]
    fn a_modifier_key_can_carry_a_chord() {
        let mut map = gun_map(&[
            (Gun::Sprint, vec![Binding::key(Key::Shift)]),
            (Gun::Descend, vec![Binding::key(Key::Ctrl)]),
            (Gun::Bash, vec![Binding::key(Key::Ctrl).with(SHIFT)]),
        ]);

        map.key(Key::Shift, true);
        map.key(Key::Ctrl, true);
        let frame = map.end_tick();
        let next = map.end_tick();

        assert!(frame.pressed(Gun::Bash));
        assert!(frame.held(Gun::Bash));
        assert!(!frame.pressed(Gun::Descend));
        assert!(!frame.held(Gun::Descend));
        assert!(frame.held(Gun::Sprint));
        assert!(next.held(Gun::Sprint));
    }

    /// The spec's rules for one split key, written independently of `ActionMap`.
    #[derive(Default)]
    struct Model {
        down: bool,
        ticks_down: usize,
        check_held: bool,
        check_pressed: bool,
        check_released: bool,
        reload_tapped: bool,
    }

    impl Model {
        fn settle(&mut self) {
            let held = self.down && self.ticks_down >= HOLD;
            self.check_pressed |= held && !self.check_held;
            self.check_released |= self.check_held && !held;
            self.check_held = held;
        }

        fn event(&mut self, down: bool) {
            if down == self.down {
                return;
            }
            if !down && self.ticks_down < HOLD {
                self.reload_tapped = true;
            }
            self.down = down;
            self.ticks_down = 0;
            self.settle();
        }

        fn end_tick(&mut self) -> (bool, bool, bool, bool) {
            if self.down {
                self.ticks_down += 1;
            }
            self.settle();
            let frame = (
                self.check_held,
                self.check_pressed,
                self.check_released,
                self.reload_tapped,
            );
            self.check_pressed = false;
            self.check_released = false;
            self.reload_tapped = false;
            frame
        }
    }

    fn tick_script() -> impl Strategy<Value = Vec<Vec<bool>>> {
        let tick = prop_oneof![
            6 => Just(Vec::new()),
            1 => proptest::collection::vec(any::<bool>(), 1..4),
        ];
        proptest::collection::vec(tick, 1..120)
    }

    proptest! {
        #[test]
        fn frames_depend_only_on_events_per_tick(
            script in tick_script(),
            reads in proptest::collection::vec(0usize..4, 120),
        ) {
            let mut plain = weapon_map();
            let mut batched = weapon_map();
            let mut model = Model::default();

            for (tick, events) in script.iter().enumerate() {
                for &down in events {
                    plain.key(Key::R, down);
                    batched.sample_frame(FRAME);
                    batched.key(Key::R, down);
                    model.event(down);
                }
                for _ in 0..reads[tick] {
                    batched.sample_frame(FRAME);
                }
                let a = plain.end_tick();
                let b = batched.end_tick();
                let (held, pressed, released, tapped) = model.end_tick();

                for action in Weapon::ALL {
                    prop_assert_eq!(a.held(*action), b.held(*action));
                    prop_assert_eq!(a.pressed(*action), b.pressed(*action));
                    prop_assert_eq!(a.released(*action), b.released(*action));
                }
                prop_assert_eq!(a.held(Weapon::Check), held, "tick {}", tick);
                prop_assert_eq!(a.pressed(Weapon::Check), pressed, "tick {}", tick);
                prop_assert_eq!(a.released(Weapon::Check), released, "tick {}", tick);
                prop_assert_eq!(a.pressed(Weapon::Reload), tapped, "tick {}", tick);
                prop_assert_eq!(a.released(Weapon::Reload), tapped, "tick {}", tick);
                prop_assert!(!a.held(Weapon::Reload), "tick {}", tick);
            }
        }
    }

    const DOUBLE: usize = crate::bindings::DEFAULT_DOUBLE_TICKS as usize;

    /// Reload on `Y`, check on `Hold Y` and inspect on `Double Y`, with jump on Space.
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Inspector {
        Reload,
        Check,
        Inspect,
        Jump,
    }

    impl Action for Inspector {
        type State = ();

        const ALL: &'static [Self] = &[
            Inspector::Reload,
            Inspector::Check,
            Inspector::Inspect,
            Inspector::Jump,
        ];

        fn name(self) -> &'static str {
            match self {
                Inspector::Reload => "reload",
                Inspector::Check => "check",
                Inspector::Inspect => "inspect",
                Inspector::Jump => "jump",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                Inspector::Reload => const { &[Binding::key(Key::Y)] },
                Inspector::Check => const { &[Binding::key(Key::Y).held()] },
                Inspector::Inspect => const { &[Binding::key(Key::Y).doubled()] },
                Inspector::Jump => const { &[Binding::key(Key::Space)] },
            }
        }
    }

    fn inspector_map() -> ActionMap<Inspector> {
        let (bindings, warnings) = ActionBindings::<Inspector>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        ActionMap::new(bindings, 1.0)
    }

    /// `Inspector` with no `Hold Y`, so a key held past the window has nothing to wait for.
    fn inspector_map_without_hold() -> ActionMap<Inspector> {
        let (mut bindings, _) = ActionBindings::<Inspector>::load(&BTreeMap::new());
        bindings.set(Inspector::Check, vec![]);
        ActionMap::new(bindings, 1.0)
    }

    fn tap<A: Action>(map: &mut ActionMap<A>, key: Key) {
        map.key(key, true);
        map.key(key, false);
    }

    fn where_frame<A: Action>(
        frames: &[ActionFrame<A>],
        test: impl Fn(&ActionFrame<A>) -> bool,
    ) -> Vec<usize> {
        frames
            .iter()
            .enumerate()
            .filter(|&(_, frame)| test(frame))
            .map(|(index, _)| index)
            .collect()
    }

    fn pressed_at<A: Action>(frames: &[ActionFrame<A>], action: A) -> Vec<usize> {
        where_frame(frames, |frame| frame.pressed(action))
    }

    fn released_at<A: Action>(frames: &[ActionFrame<A>], action: A) -> Vec<usize> {
        where_frame(frames, |frame| frame.released(action))
    }

    fn held_at<A: Action>(frames: &[ActionFrame<A>], action: A) -> Vec<usize> {
        where_frame(frames, |frame| frame.held(action))
    }

    #[test]
    fn taps_once_and_waits_out_the_window_presses_in_tick_15() {
        let mut map = inspector_map();

        map.key(Key::Y, true);
        let mut frames = vec![map.end_tick()];
        map.key(Key::Y, false);
        frames.extend(ticks(&mut map, DOUBLE + 4));

        assert_eq!(pressed_at(&frames, Inspector::Reload), [DOUBLE - 1]);
        assert_eq!(released_at(&frames, Inspector::Reload), [DOUBLE - 1]);
        assert_eq!(held_at(&frames, Inspector::Reload), Vec::<usize>::new());
        for other in [Inspector::Check, Inspector::Inspect, Inspector::Jump] {
            assert_eq!(pressed_at(&frames, other), Vec::<usize>::new(), "{other:?}");
            assert_eq!(held_at(&frames, other), Vec::<usize>::new(), "{other:?}");
        }
    }

    #[test]
    fn holding_past_the_threshold_fires_only_the_hold() {
        let mut map = inspector_map();

        map.key(Key::Y, true);
        let mut frames = ticks(&mut map, HOLD + 3);
        map.key(Key::Y, false);
        let released = frames.len();
        frames.extend(ticks(&mut map, DOUBLE + 5));

        assert_eq!(pressed_at(&frames, Inspector::Check), [HOLD - 1]);
        assert_eq!(
            held_at(&frames, Inspector::Check),
            (HOLD - 1..released).collect::<Vec<_>>()
        );
        assert_eq!(released_at(&frames, Inspector::Check), [released]);
        for other in [Inspector::Reload, Inspector::Inspect] {
            assert_eq!(pressed_at(&frames, other), Vec::<usize>::new(), "{other:?}");
            assert_eq!(held_at(&frames, other), Vec::<usize>::new(), "{other:?}");
        }
    }

    #[test]
    fn two_taps_inside_the_window_fire_only_the_double_in_the_second_taps_tick() {
        let mut map = inspector_map();

        tap(&mut map, Key::Y);
        let mut frames = ticks(&mut map, 3);
        tap(&mut map, Key::Y);
        frames.extend(ticks(&mut map, DOUBLE + 5));

        assert_eq!(pressed_at(&frames, Inspector::Inspect), [3]);
        assert_eq!(released_at(&frames, Inspector::Inspect), [3]);
        assert_eq!(held_at(&frames, Inspector::Inspect), Vec::<usize>::new());
        for other in [Inspector::Reload, Inspector::Check] {
            assert_eq!(pressed_at(&frames, other), Vec::<usize>::new(), "{other:?}");
            assert_eq!(held_at(&frames, other), Vec::<usize>::new(), "{other:?}");
        }
    }

    #[test]
    fn second_press_at_age_14_is_a_double_at_age_15_it_is_a_new_first_press() {
        let mut inside = inspector_map();
        tap(&mut inside, Key::Y);
        let mut inside_frames = ticks(&mut inside, DOUBLE - 1);
        tap(&mut inside, Key::Y);
        inside_frames.extend(ticks(&mut inside, DOUBLE + 5));
        let mut outside = inspector_map();
        tap(&mut outside, Key::Y);
        let mut outside_frames = ticks(&mut outside, DOUBLE);
        tap(&mut outside, Key::Y);
        outside_frames.extend(ticks(&mut outside, DOUBLE + 5));

        assert_eq!(pressed_at(&inside_frames, Inspector::Inspect), [DOUBLE - 1]);
        assert_eq!(
            pressed_at(&inside_frames, Inspector::Reload),
            Vec::<usize>::new()
        );
        assert_eq!(
            pressed_at(&outside_frames, Inspector::Inspect),
            Vec::<usize>::new()
        );
        assert_eq!(
            pressed_at(&outside_frames, Inspector::Reload),
            [DOUBLE - 1, 2 * DOUBLE - 1]
        );
    }

    #[test]
    fn second_press_then_hold_adds_nothing() {
        let mut map = inspector_map();

        tap(&mut map, Key::Y);
        let mut frames = vec![map.end_tick()];
        map.key(Key::Y, true);
        frames.extend(ticks(&mut map, HOLD + DOUBLE + 3));
        map.key(Key::Y, false);
        frames.extend(ticks(&mut map, DOUBLE + 3));

        assert_eq!(pressed_at(&frames, Inspector::Inspect), [1]);
        assert_eq!(held_at(&frames, Inspector::Inspect), Vec::<usize>::new());
        for other in [Inspector::Reload, Inspector::Check] {
            assert_eq!(pressed_at(&frames, other), Vec::<usize>::new(), "{other:?}");
            assert_eq!(held_at(&frames, other), Vec::<usize>::new(), "{other:?}");
        }
    }

    #[test]
    fn inputs_without_a_double_binding_are_unaffected_when_another_input_has_one() {
        let mut map = inspector_map();

        map.key(Key::Space, true);
        let down = map.end_tick();
        let later = ticks(&mut map, 3);
        map.key(Key::Space, false);
        let up = map.end_tick();
        tap(&mut map, Key::Space);
        let again = map.end_tick();
        tap(&mut map, Key::Space);
        let third = map.end_tick();

        assert!(down.pressed(Inspector::Jump));
        assert!(down.held(Inspector::Jump));
        assert!(
            later
                .iter()
                .all(|f| f.held(Inspector::Jump) && !f.pressed(Inspector::Jump))
        );
        assert!(up.released(Inspector::Jump));
        assert!(!up.held(Inspector::Jump));
        assert!(again.pressed(Inspector::Jump));
        assert!(again.released(Inspector::Jump));
        assert!(third.pressed(Inspector::Jump));
        for frame in [down, up, again, third] {
            assert!(!frame.pressed(Inspector::Inspect));
            assert!(!frame.pressed(Inspector::Reload));
        }
    }

    #[test]
    fn double_modifiers_are_fixed_at_the_first_press() {
        let bound = [
            (Gun::Reload, vec![Binding::key(Key::Y)]),
            (Gun::Check, vec![Binding::key(Key::Y).doubled()]),
            (Gun::Unjam, vec![Binding::key(Key::Y).with(CTRL)]),
            (Gun::Bash, vec![Binding::key(Key::Y).with(CTRL).doubled()]),
        ];
        let mut chorded = gun_map(&bound);
        let mut plain = gun_map(&bound);

        chorded.key(Key::Ctrl, true);
        chorded.key(Key::Y, true);
        let mut chorded_frames = vec![chorded.end_tick()];
        chorded.key(Key::Y, false);
        chorded.key(Key::Ctrl, false);
        chorded_frames.push(chorded.end_tick());
        chorded.key(Key::Y, true);
        chorded_frames.push(chorded.end_tick());
        chorded.key(Key::Y, false);
        chorded_frames.extend(ticks(&mut chorded, DOUBLE + 5));
        tap(&mut plain, Key::Y);
        let mut plain_frames = vec![plain.end_tick()];
        plain.key(Key::Ctrl, true);
        plain.key(Key::Y, true);
        plain_frames.push(plain.end_tick());
        plain.key(Key::Y, false);
        plain.key(Key::Ctrl, false);
        plain_frames.extend(ticks(&mut plain, DOUBLE + 5));

        assert_eq!(pressed_at(&chorded_frames, Gun::Bash), [2]);
        assert_eq!(pressed_at(&plain_frames, Gun::Check), [1]);
        for other in [Gun::Reload, Gun::Check, Gun::Unjam] {
            assert_eq!(
                pressed_at(&chorded_frames, other),
                Vec::<usize>::new(),
                "chorded first press: {other:?}"
            );
        }
        for other in [Gun::Reload, Gun::Unjam, Gun::Bash] {
            assert_eq!(
                pressed_at(&plain_frames, other),
                Vec::<usize>::new(),
                "plain first press: {other:?}"
            );
        }
    }

    #[test]
    fn another_key_inside_the_window_does_not_cancel_the_double() {
        let mut map = inspector_map();

        tap(&mut map, Key::Y);
        let mut frames = vec![map.end_tick()];
        tap(&mut map, Key::Space);
        frames.push(map.end_tick());
        tap(&mut map, Key::Y);
        frames.extend(ticks(&mut map, DOUBLE + 5));

        assert_eq!(pressed_at(&frames, Inspector::Jump), [1]);
        assert_eq!(pressed_at(&frames, Inspector::Inspect), [2]);
        assert_eq!(pressed_at(&frames, Inspector::Reload), Vec::<usize>::new());
    }

    #[test]
    fn held_past_the_window_with_no_hold_binding_presses_at_window_close_and_releases_with_the_key()
    {
        let mut map = inspector_map_without_hold();

        map.key(Key::Y, true);
        let mut frames = ticks(&mut map, DOUBLE + 3);
        map.key(Key::Y, false);
        let up = map.end_tick();
        frames.extend(ticks(&mut map, DOUBLE + 3));

        assert_eq!(pressed_at(&frames, Inspector::Reload), [DOUBLE - 1]);
        assert_eq!(
            held_at(&frames, Inspector::Reload),
            (DOUBLE - 1..DOUBLE + 3).collect::<Vec<_>>()
        );
        assert!(up.released(Inspector::Reload));
        assert!(!up.held(Inspector::Reload));
        assert!(!up.pressed(Inspector::Reload), "no second tap on release");
        assert_eq!(pressed_at(&frames, Inspector::Inspect), Vec::<usize>::new());
    }

    #[test]
    fn release_after_the_window_closed_but_before_hold_taps_at_the_release() {
        let mut map = inspector_map();

        map.key(Key::Y, true);
        let mut frames = ticks(&mut map, DOUBLE + 1);
        map.key(Key::Y, false);
        frames.extend(ticks(&mut map, DOUBLE + 5));

        assert_eq!(pressed_at(&frames, Inspector::Reload), [DOUBLE + 1]);
        assert_eq!(released_at(&frames, Inspector::Reload), [DOUBLE + 1]);
        assert_eq!(held_at(&frames, Inspector::Reload), Vec::<usize>::new());
        for other in [Inspector::Check, Inspector::Inspect] {
            assert_eq!(pressed_at(&frames, other), Vec::<usize>::new(), "{other:?}");
        }
    }

    #[test]
    fn release_all_drops_a_pending_window_without_firing() {
        let mut map = inspector_map_without_hold();

        tap(&mut map, Key::Y);
        let mut frames = vec![map.end_tick()];
        map.release_all();
        frames.push(map.end_tick());
        map.key(Key::Y, true);
        let fresh = ticks(&mut map, DOUBLE);

        for action in [Inspector::Reload, Inspector::Inspect] {
            assert_eq!(
                pressed_at(&frames, action),
                Vec::<usize>::new(),
                "{action:?}"
            );
        }
        assert_eq!(pressed_at(&fresh, Inspector::Inspect), Vec::<usize>::new());
        assert_eq!(
            pressed_at(&fresh, Inspector::Reload),
            [DOUBLE - 1],
            "the press after release_all is a first press, not a double"
        );
    }

    /// `Inspector`'s Y bindings with a five-tick double-press window.
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Quick {
        Reload,
        Inspect,
    }

    impl Action for Quick {
        type State = ();

        const ALL: &'static [Self] = &[Quick::Reload, Quick::Inspect];
        const DOUBLE_TICKS: u32 = 5;

        fn name(self) -> &'static str {
            match self {
                Quick::Reload => "reload",
                Quick::Inspect => "inspect",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                Quick::Reload => const { &[Binding::key(Key::Y)] },
                Quick::Inspect => const { &[Binding::key(Key::Y).doubled()] },
            }
        }
    }

    fn quick_map() -> ActionMap<Quick> {
        let (bindings, warnings) = ActionBindings::<Quick>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        ActionMap::new(bindings, 1.0)
    }

    #[test]
    fn custom_double_ticks_override_moves_the_window() {
        let mut waited = quick_map();
        tap(&mut waited, Key::Y);
        let waited_frames = ticks(&mut waited, 12);
        let mut inside = quick_map();
        tap(&mut inside, Key::Y);
        let mut inside_frames = ticks(&mut inside, 4);
        tap(&mut inside, Key::Y);
        inside_frames.extend(ticks(&mut inside, 12));
        let mut outside = quick_map();
        tap(&mut outside, Key::Y);
        let mut outside_frames = ticks(&mut outside, 5);
        tap(&mut outside, Key::Y);
        outside_frames.extend(ticks(&mut outside, 12));

        assert_eq!(pressed_at(&waited_frames, Quick::Reload), [4]);
        assert_eq!(pressed_at(&inside_frames, Quick::Inspect), [4]);
        assert_eq!(
            pressed_at(&inside_frames, Quick::Reload),
            Vec::<usize>::new()
        );
        assert_eq!(
            pressed_at(&outside_frames, Quick::Inspect),
            Vec::<usize>::new()
        );
        assert_eq!(pressed_at(&outside_frames, Quick::Reload), [4, 9]);
    }

    #[test]
    fn a_double_on_a_chord_only_splits_that_modifier_set() {
        let mut map = gun_map(&[
            (Gun::Reload, vec![Binding::key(Key::Y)]),
            (Gun::Bash, vec![Binding::key(Key::Y).with(CTRL).doubled()]),
        ]);

        map.key(Key::Y, true);
        let frames = ticks(&mut map, 3);

        assert_eq!(pressed_at(&frames, Gun::Reload), [0]);
        assert_eq!(held_at(&frames, Gun::Reload), [0, 1, 2]);
        assert_eq!(pressed_at(&frames, Gun::Bash), Vec::<usize>::new());
    }

    /// A hold threshold of 3 ticks, well inside the 15-tick double-press window.
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Brisk {
        Reload,
        Check,
        Inspect,
    }

    impl Action for Brisk {
        type State = ();

        const ALL: &'static [Self] = &[Brisk::Reload, Brisk::Check, Brisk::Inspect];
        const HOLD_TICKS: u32 = 3;

        fn name(self) -> &'static str {
            match self {
                Brisk::Reload => "reload",
                Brisk::Check => "check",
                Brisk::Inspect => "inspect",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                Brisk::Reload => const { &[Binding::key(Key::Y)] },
                Brisk::Check => const { &[Binding::key(Key::Y).held()] },
                Brisk::Inspect => const { &[Binding::key(Key::Y).doubled()] },
            }
        }
    }

    #[test]
    fn a_matured_hold_opens_no_window_for_a_second_press() {
        let (bindings, warnings) = ActionBindings::<Brisk>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        let mut map = ActionMap::new(bindings, 1.0);

        map.key(Key::Y, true);
        let mut frames = ticks(&mut map, 5);
        map.key(Key::Y, false);
        frames.extend(ticks(&mut map, 3));
        map.key(Key::Y, true);
        frames.extend(ticks(&mut map, DOUBLE + 5));

        assert_eq!(pressed_at(&frames, Brisk::Check), [2, 10]);
        assert_eq!(pressed_at(&frames, Brisk::Inspect), Vec::<usize>::new());
        assert_eq!(pressed_at(&frames, Brisk::Reload), Vec::<usize>::new());
    }

    #[test]
    fn a_third_tap_is_a_new_first_press_not_a_second_double() {
        let mut map = inspector_map();

        tap(&mut map, Key::Y);
        let mut frames = ticks(&mut map, 3);
        tap(&mut map, Key::Y);
        frames.push(map.end_tick());
        frames.extend(ticks(&mut map, 2));
        tap(&mut map, Key::Y);
        frames.extend(ticks(&mut map, DOUBLE + 3));

        assert_eq!(pressed_at(&frames, Inspector::Inspect), [3]);
        assert_eq!(pressed_at(&frames, Inspector::Reload), [6 + DOUBLE - 1]);
        assert_eq!(pressed_at(&frames, Inspector::Check), Vec::<usize>::new());
    }

    #[test]
    fn a_release_past_the_window_opens_none_and_the_next_press_is_a_first_press() {
        const { assert!(crate::bindings::DEFAULT_HOLD_TICKS > crate::bindings::DEFAULT_DOUBLE_TICKS) };
        let mut map = inspector_map();

        map.key(Key::Y, true);
        let mut frames = ticks(&mut map, DOUBLE + 1);
        map.key(Key::Y, false);
        frames.push(map.end_tick());
        tap(&mut map, Key::Y);
        frames.extend(ticks(&mut map, DOUBLE + 5));

        assert_eq!(
            pressed_at(&frames, Inspector::Reload),
            [DOUBLE + 1, DOUBLE + 2 + DOUBLE - 1]
        );
        assert_eq!(pressed_at(&frames, Inspector::Inspect), Vec::<usize>::new());
    }

    #[test]
    fn release_at_exactly_the_window_length_taps_and_opens_no_window_with_a_hold_binding() {
        let mut quick = inspector_map();
        quick.key(Key::Y, true);
        let mut again_frames = ticks(&mut quick, DOUBLE);
        quick.key(Key::Y, false);
        tap(&mut quick, Key::Y);
        again_frames.extend(ticks(&mut quick, DOUBLE + 5));
        let mut alone = inspector_map();
        alone.key(Key::Y, true);
        let mut alone_frames = ticks(&mut alone, DOUBLE);
        alone.key(Key::Y, false);
        alone_frames.extend(ticks(&mut alone, DOUBLE + 5));

        assert_eq!(
            pressed_at(&again_frames, Inspector::Reload),
            [DOUBLE, DOUBLE + DOUBLE - 1]
        );
        assert_eq!(
            pressed_at(&again_frames, Inspector::Inspect),
            Vec::<usize>::new()
        );
        assert_eq!(pressed_at(&alone_frames, Inspector::Reload), [DOUBLE]);
        assert_eq!(released_at(&alone_frames, Inspector::Reload), [DOUBLE]);
    }

    #[test]
    fn release_at_exactly_the_window_length_opens_no_window_without_a_hold_binding() {
        let mut map = inspector_map_without_hold();

        map.key(Key::Y, true);
        let mut frames = ticks(&mut map, DOUBLE);
        map.key(Key::Y, false);
        tap(&mut map, Key::Y);
        frames.extend(ticks(&mut map, DOUBLE + 5));

        assert_eq!(
            pressed_at(&frames, Inspector::Reload),
            [DOUBLE - 1, DOUBLE + DOUBLE - 1]
        );
        assert_eq!(released_at(&frames, Inspector::Reload)[0], DOUBLE);
        assert_eq!(pressed_at(&frames, Inspector::Inspect), Vec::<usize>::new());
    }

    #[test]
    fn release_one_tick_before_the_window_length_opens_a_window() {
        for mut map in [inspector_map(), inspector_map_without_hold()] {
            map.key(Key::Y, true);
            let mut frames = ticks(&mut map, DOUBLE - 1);
            map.key(Key::Y, false);
            tap(&mut map, Key::Y);
            frames.extend(ticks(&mut map, DOUBLE + 5));

            assert_eq!(pressed_at(&frames, Inspector::Inspect), [DOUBLE - 1]);
            assert_eq!(pressed_at(&frames, Inspector::Reload), Vec::<usize>::new());
        }
    }

    /// Only `Double Y`: no plain or hold binding on the key.
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum DoubleOnly {
        Inspect,
    }

    impl Action for DoubleOnly {
        type State = ();

        const ALL: &'static [Self] = &[DoubleOnly::Inspect];

        fn name(self) -> &'static str {
            "inspect"
        }

        fn default_bindings(self) -> &'static [Binding] {
            const { &[Binding::key(Key::Y).doubled()] }
        }
    }

    fn double_only_map() -> ActionMap<DoubleOnly> {
        let (bindings, warnings) = ActionBindings::<DoubleOnly>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        ActionMap::new(bindings, 1.0)
    }

    #[test]
    fn with_only_a_double_binding_a_single_tap_or_a_hold_fires_nothing() {
        let mut single = double_only_map();
        tap(&mut single, Key::Y);
        let single_frames = ticks(&mut single, DOUBLE + 5);
        let mut held = double_only_map();
        held.key(Key::Y, true);
        let mut held_frames = ticks(&mut held, DOUBLE + HOLD + 5);
        held.key(Key::Y, false);
        held_frames.extend(ticks(&mut held, DOUBLE + 5));
        let mut twice = double_only_map();
        tap(&mut twice, Key::Y);
        let mut twice_frames = ticks(&mut twice, 2);
        tap(&mut twice, Key::Y);
        twice_frames.extend(ticks(&mut twice, DOUBLE + 5));

        for frames in [&single_frames, &held_frames] {
            assert_eq!(pressed_at(frames, DoubleOnly::Inspect), Vec::<usize>::new());
            assert_eq!(held_at(frames, DoubleOnly::Inspect), Vec::<usize>::new());
        }
        assert_eq!(pressed_at(&twice_frames, DoubleOnly::Inspect), [2]);
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum TwoKeys {
        InspectY,
        InspectU,
    }

    impl Action for TwoKeys {
        type State = ();

        const ALL: &'static [Self] = &[TwoKeys::InspectY, TwoKeys::InspectU];

        fn name(self) -> &'static str {
            match self {
                TwoKeys::InspectY => "inspect_y",
                TwoKeys::InspectU => "inspect_u",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                TwoKeys::InspectY => const { &[Binding::key(Key::Y).doubled()] },
                TwoKeys::InspectU => const { &[Binding::key(Key::U).doubled()] },
            }
        }
    }

    #[test]
    fn interleaved_doubles_on_two_inputs_each_fire_once_in_their_own_tick() {
        let (bindings, warnings) = ActionBindings::<TwoKeys>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        let mut map = ActionMap::new(bindings, 1.0);

        tap(&mut map, Key::Y);
        let mut frames = vec![map.end_tick()];
        tap(&mut map, Key::U);
        frames.push(map.end_tick());
        tap(&mut map, Key::Y);
        frames.push(map.end_tick());
        tap(&mut map, Key::U);
        frames.push(map.end_tick());
        frames.extend(ticks(&mut map, DOUBLE + 5));

        assert_eq!(pressed_at(&frames, TwoKeys::InspectY), [2]);
        assert_eq!(pressed_at(&frames, TwoKeys::InspectU), [3]);
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Click {
        Fire,
        Inspect,
    }

    impl Action for Click {
        type State = ();

        const ALL: &'static [Self] = &[Click::Fire, Click::Inspect];

        fn name(self) -> &'static str {
            match self {
                Click::Fire => "fire",
                Click::Inspect => "inspect",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                Click::Fire => const { &[Binding::mouse(MouseButton::Left)] },
                Click::Inspect => const { &[Binding::mouse(MouseButton::Left).doubled()] },
            }
        }
    }

    #[test]
    fn a_double_click_fires_in_the_second_clicks_tick() {
        let (bindings, warnings) = ActionBindings::<Click>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        let mut map = ActionMap::new(bindings, 1.0);

        map.mouse_button(MouseButton::Left, true);
        map.mouse_button(MouseButton::Left, false);
        let mut frames = vec![map.end_tick()];
        map.mouse_button(MouseButton::Left, true);
        map.mouse_button(MouseButton::Left, false);
        frames.push(map.end_tick());
        frames.extend(ticks(&mut map, DOUBLE + 5));

        assert_eq!(pressed_at(&frames, Click::Inspect), [1]);
        assert_eq!(released_at(&frames, Click::Inspect), [1]);
        assert_eq!(pressed_at(&frames, Click::Fire), Vec::<usize>::new());
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Latch {
        Scan,
    }

    impl Action for Latch {
        type State = ();

        const ALL: &'static [Self] = &[Latch::Scan];

        fn name(self) -> &'static str {
            "scan"
        }

        fn default_bindings(self) -> &'static [Binding] {
            const { &[Binding::key(Key::Y).doubled()] }
        }

        fn toggleable(self) -> bool {
            true
        }
    }

    #[test]
    fn double_on_a_toggleable_action_flips_the_latch() {
        let (mut bindings, _) = ActionBindings::<Latch>::load(&BTreeMap::new());
        bindings.set_mode(Latch::Scan, ActionMode::Toggle);
        let mut map = ActionMap::new(bindings, 1.0);

        tap(&mut map, Key::Y);
        let single = ticks(&mut map, DOUBLE + 2);
        tap(&mut map, Key::Y);
        let wait_on = ticks(&mut map, 3);
        tap(&mut map, Key::Y);
        let first = map.end_tick();
        let latched = ticks(&mut map, 4);
        tap(&mut map, Key::Y);
        let wait_off = ticks(&mut map, 3);
        tap(&mut map, Key::Y);
        let second = map.end_tick();
        let after = ticks(&mut map, 3);

        for frame in single.iter().chain(&wait_on) {
            assert!(!frame.pressed(Latch::Scan));
            assert!(!frame.held(Latch::Scan));
        }
        assert!(first.pressed(Latch::Scan));
        assert!(first.held(Latch::Scan));
        for frame in latched.iter().chain(&wait_off) {
            assert!(frame.held(Latch::Scan));
            assert!(!frame.released(Latch::Scan));
        }
        assert!(second.released(Latch::Scan));
        assert!(!second.held(Latch::Scan));
        for frame in &after {
            assert!(!frame.held(Latch::Scan));
        }
    }

    proptest! {
        #[test]
        fn frames_are_identical_whatever_sample_frame_calls_interleave(
            script in proptest::collection::vec(
                prop_oneof![
                    3 => Just(Vec::new()),
                    2 => proptest::collection::vec((any::<bool>(), any::<bool>()), 1..3),
                ],
                1..90,
            ),
            reads in proptest::collection::vec(0usize..4, 90),
        ) {
            let mut plain = inspector_map();
            let mut batched = inspector_map();

            for (tick, events) in script.iter().enumerate() {
                for &(space, down) in events {
                    let key = if space { Key::Space } else { Key::Y };
                    plain.key(key, down);
                    batched.sample_frame(FRAME);
                    batched.key(key, down);
                }
                for _ in 0..reads[tick] {
                    batched.sample_frame(FRAME);
                }
                let a = plain.end_tick();
                let b = batched.end_tick();

                for action in Inspector::ALL {
                    prop_assert_eq!(a.held(*action), b.held(*action), "tick {} {:?}", tick, action);
                    prop_assert_eq!(a.pressed(*action), b.pressed(*action), "tick {} {:?}", tick, action);
                    prop_assert_eq!(a.released(*action), b.released(*action), "tick {} {:?}", tick, action);
                }
            }
        }
    }

    #[test]
    fn a_preview_shows_the_next_ticks_presses_without_consuming_them() {
        let mut map = map(1.0);
        map.key(Key::W, true);
        map.key(Key::Space, true);
        map.key(Key::Space, false);

        let preview = map.peek_tick(&mut TickPreview::default());
        let tick = map.end_tick();

        assert!(preview.held(TestAction::MoveForward));
        assert!(preview.pressed(TestAction::MoveForward));
        assert!(preview.pressed(TestAction::Jump));
        assert!(!preview.held(TestAction::Jump));
        assert_eq!(preview, tick);
    }

    #[test]
    fn a_preview_shows_a_tap_whose_window_closes_on_the_tick() {
        let mut map = inspector_map();
        tap(&mut map, Key::Y);
        let early = ticks(&mut map, DOUBLE - 1);

        let preview = map.peek_tick(&mut TickPreview::default());
        let tick = map.end_tick();

        assert_eq!(
            pressed_at(&early, Inspector::Reload),
            Vec::<usize>::new(),
            "the window is still open before the closing tick"
        );
        assert!(preview.pressed(Inspector::Reload));
        assert!(preview.released(Inspector::Reload));
        assert_eq!(preview, tick);
    }

    #[test]
    fn a_preview_shows_a_hold_maturing_on_the_tick() {
        let mut map = weapon_map();
        map.key(Key::R, true);
        let early = ticks(&mut map, HOLD - 1);

        let preview = map.peek_tick(&mut TickPreview::default());
        let tick = map.end_tick();

        assert_eq!(
            pressed_at(&early, Weapon::Check),
            Vec::<usize>::new(),
            "the hold has not matured before the tick"
        );
        assert!(preview.pressed(Weapon::Check));
        assert!(preview.held(Weapon::Check));
        assert_eq!(preview, tick);
    }

    #[test]
    fn a_preview_of_a_toggle_press_shows_the_latch_flip() {
        let (mut bindings, _) = ActionBindings::<Mover>::load(&BTreeMap::new());
        bindings.set_mode(Mover::Sprint, ActionMode::Toggle);
        bindings.set(Mover::Sprint, vec![Binding::key(Key::R).held()]);
        bindings.set(Mover::Check, vec![Binding::key(Key::T)]);
        let mut map = ActionMap::new(bindings, 1.0);
        map.key(Key::R, true);
        let early = ticks(&mut map, HOLD - 1);

        let preview = map.peek_tick(&mut TickPreview::default());
        let tick = map.end_tick();

        assert!(
            early.iter().all(|frame| !frame.held(Mover::Sprint)),
            "the hold has not matured before the tick"
        );
        assert!(preview.pressed(Mover::Sprint));
        assert!(preview.held(Mover::Sprint), "the latch flips on the tick");
        assert_eq!(preview, tick);
    }

    #[test]
    fn a_preview_carries_the_pending_look() {
        let mut map = map(1.0);
        map.mouse_motion(5.0, -3.0);
        map.sample_frame(FRAME);
        let pending = map.pending_look();

        let preview = map.peek_tick(&mut TickPreview::default());

        assert_ne!(pending, (0.0, 0.0), "the arrange produced a look");
        assert_eq!(preview.look(), pending);
        assert_eq!(map.pending_look(), pending);
        assert_eq!(map.end_tick().look(), pending);
    }

    /// Toggle on Shift and on Y, chord on Shift+Q, hold and press on R, double and press on Y
    /// (a tap on Y resolves when its window closes), plain Space, and a mouse button and a
    /// pad button on one action.
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Preview {
        Sprint,
        Chord,
        Check,
        Reload,
        Inspect,
        Jump,
        Fire,
    }

    impl Action for Preview {
        type State = ();

        const ALL: &'static [Self] = &[
            Preview::Sprint,
            Preview::Chord,
            Preview::Check,
            Preview::Reload,
            Preview::Inspect,
            Preview::Jump,
            Preview::Fire,
        ];

        fn name(self) -> &'static str {
            match self {
                Preview::Sprint => "sprint",
                Preview::Chord => "chord",
                Preview::Check => "check",
                Preview::Reload => "reload",
                Preview::Inspect => "inspect",
                Preview::Jump => "jump",
                Preview::Fire => "fire",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                Preview::Sprint => const { &[Binding::key(Key::Shift), Binding::key(Key::Y)] },
                Preview::Chord => const { &[Binding::key(Key::Q).with(Modifiers::SHIFT)] },
                Preview::Check => const { &[Binding::key(Key::R).held()] },
                Preview::Reload => const { &[Binding::key(Key::R), Binding::key(Key::Y)] },
                Preview::Inspect => const { &[Binding::key(Key::Y).doubled()] },
                Preview::Jump => const { &[Binding::key(Key::Space)] },
                Preview::Fire => {
                    const {
                        &[
                            Binding::mouse(MouseButton::Left),
                            Binding::pad(PadInput::Button(PadButton::South)),
                        ]
                    }
                }
            }
        }

        fn toggleable(self) -> bool {
            self == Preview::Sprint
        }
    }

    fn preview_map() -> ActionMap<Preview> {
        let (mut bindings, _) = ActionBindings::<Preview>::load(&BTreeMap::new());
        bindings.set_mode(Preview::Sprint, ActionMode::Toggle);
        ActionMap::new(bindings, 0.5)
    }

    fn apply_preview_event(map: &mut ActionMap<Preview>, (kind, down, a, b): (u8, bool, i8, i8)) {
        const KEYS: [Key; 6] = [Key::Shift, Key::Q, Key::R, Key::Y, Key::Space, Key::Alt];
        match kind % 8 {
            0..=3 => map.key(KEYS[usize::from(a.unsigned_abs()) % KEYS.len()], down),
            4 => map.mouse_button(MouseButton::Left, down),
            5 => map.pad_button(PadButton::South, down),
            6 => {
                map.mouse_motion(f64::from(a), f64::from(b));
                map.pad_axis(Stick::RightStick, StickAxis::X, f32::from(b) / 128.0);
                map.pointer_moved(f32::from(a), f32::from(b));
            }
            _ => map.sample_frame(FRAME),
        }
    }

    #[test]
    fn a_preview_storage_reused_with_another_map_previews_that_map() {
        let mut warmed_on = preview_map();
        warmed_on.key(Key::Shift, true);
        warmed_on.key(Key::R, true);
        warmed_on.key(Key::Space, true);
        warmed_on.key(Key::Y, true);
        warmed_on.key(Key::Y, false);
        warmed_on.mouse_motion(4.0, 2.0);
        warmed_on.sample_frame(FRAME);
        let mut storage = TickPreview::default();
        let warm = warmed_on.peek_tick(&mut storage);
        let (mut bindings, _) = ActionBindings::<Preview>::load(&BTreeMap::new());
        bindings.set(Preview::Jump, vec![Binding::key(Key::Alt)]);
        bindings.set(Preview::Fire, vec![Binding::key(Key::Space)]);
        let mut other = ActionMap::new(bindings, 2.0);
        other.key(Key::Alt, true);
        other.key(Key::Space, true);
        other.key(Key::Space, false);

        let preview = other.peek_tick(&mut storage);
        let tick = other.end_tick();

        assert!(
            warm.pressed(Preview::Jump),
            "the storage was warmed on the other map"
        );
        assert!(
            preview.pressed(Preview::Jump),
            "the other map's Alt binding"
        );
        assert!(
            preview.pressed(Preview::Fire),
            "the other map's Space binding"
        );
        assert!(
            !preview.held(Preview::Sprint),
            "no state from the warmed map"
        );
        assert!(!preview.pressed(Preview::Check));
        assert_eq!(preview, tick);
    }

    #[test]
    fn a_preview_after_the_map_is_released_shows_nothing_of_the_warmed_state() {
        let mut map = preview_map();
        map.key(Key::Shift, true);
        map.key(Key::R, true);
        map.key(Key::Space, true);
        tap(&mut map, Key::Y);
        let settled = map.end_tick();
        let mut storage = TickPreview::default();
        let warm = map.peek_tick(&mut storage);
        map.release_all();

        let preview = map.peek_tick(&mut storage);
        let tick = map.end_tick();

        assert!(
            settled.held(Preview::Sprint),
            "the toggle was latched on before the release"
        );
        assert_ne!(warm, tick, "the warmed storage held other state");
        for &action in Preview::ALL {
            assert!(!preview.held(action), "{action:?} held");
            assert!(!preview.pressed(action), "{action:?} pressed");
        }
        assert_eq!(preview, tick);
    }

    #[test]
    fn a_preview_leaves_a_split_input_with_a_closing_window_unchanged() {
        let build = || {
            let (mut bindings, _) = ActionBindings::<Preview>::load(&BTreeMap::new());
            bindings.set(Preview::Check, vec![Binding::key(Key::Y).held()]);
            bindings.set(Preview::Reload, vec![Binding::key(Key::Y)]);
            bindings.set(Preview::Inspect, vec![Binding::key(Key::Y).doubled()]);
            bindings.set(Preview::Sprint, vec![]);
            ActionMap::new(bindings, 1.0)
        };
        let mut map = build();
        let mut control = build();
        tap(&mut map, Key::Y);
        tap(&mut control, Key::Y);
        let mut storage = TickPreview::default();
        let mut closed = false;

        for tick in 0..=DOUBLE + 1 {
            let preview = map.peek_tick(&mut storage);
            let frame = map.end_tick();
            let expected = control.end_tick();

            closed |= frame.pressed(Preview::Reload);
            assert_eq!(preview, frame, "preview at tick {tick}");
            assert_eq!(frame, expected, "tick {tick} after previewing");
        }

        assert!(closed, "the tap's window closed and pressed Reload");
    }

    proptest! {
        #[test]
        fn a_preview_equals_the_tick_it_previews(
            script in proptest::collection::vec(
                proptest::collection::vec(
                    (any::<u8>(), any::<bool>(), any::<i8>(), any::<i8>()),
                    0..5,
                ),
                1..80,
            ),
        ) {
            let mut map = preview_map();
            let mut storage = TickPreview::default();

            for (tick, events) in script.into_iter().enumerate() {
                for event in events {
                    apply_preview_event(&mut map, event);
                }
                let first = map.peek_tick(&mut storage);
                let second = map.peek_tick(&mut storage);
                let frame = map.end_tick();

                prop_assert_eq!(first, frame, "tick {}", tick);
                prop_assert_eq!(second, frame, "tick {}", tick);
            }
        }
    }

    use crate::bindings::ActionState;

    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    enum Screen {
        Playing,
        Container,
    }

    impl ActionState for Screen {
        const ALL: &'static [Self] = &[Screen::Playing, Screen::Container];
    }

    /// Reload and `LootAll` share R across states; Use and Inventory act in both.
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum Staged {
        Reload,
        LootAll,
        FireMode,
        Sort,
        Crouch,
        Use,
        Inspect,
        Inventory,
        MoveForward,
        Lean,
    }

    impl Action for Staged {
        type State = Screen;

        const ALL: &'static [Self] = &[
            Staged::Reload,
            Staged::LootAll,
            Staged::FireMode,
            Staged::Sort,
            Staged::Crouch,
            Staged::Use,
            Staged::Inspect,
            Staged::Inventory,
            Staged::MoveForward,
            Staged::Lean,
        ];

        fn name(self) -> &'static str {
            match self {
                Staged::Reload => "reload",
                Staged::LootAll => "loot_all",
                Staged::FireMode => "fire_mode",
                Staged::Sort => "sort",
                Staged::Crouch => "crouch",
                Staged::Use => "use",
                Staged::Inspect => "inspect",
                Staged::Inventory => "inventory",
                Staged::MoveForward => "move_forward",
                Staged::Lean => "lean",
            }
        }

        fn default_bindings(self) -> &'static [Binding] {
            match self {
                Staged::Reload | Staged::LootAll | Staged::Lean => {
                    const { &[Binding::key(Key::R)] }
                }
                Staged::FireMode => const { &[Binding::key(Key::T)] },
                Staged::Sort => const { &[Binding::key(Key::T).with(Modifiers::CTRL)] },
                Staged::Crouch => const { &[Binding::key(Key::Ctrl)] },
                Staged::Use => const { &[Binding::key(Key::E)] },
                Staged::Inspect => const { &[Binding::key(Key::E).held()] },
                Staged::Inventory => const { &[Binding::key(Key::Tab)] },
                Staged::MoveForward => const { &[Binding::key(Key::W)] },
            }
        }

        fn states(self) -> &'static [Screen] {
            match self {
                Staged::Reload
                | Staged::FireMode
                | Staged::Crouch
                | Staged::MoveForward
                | Staged::Lean => &[Screen::Playing],
                Staged::LootAll | Staged::Sort | Staged::Inspect => &[Screen::Container],
                Staged::Use | Staged::Inventory => &[Screen::Playing, Screen::Container],
            }
        }

        fn toggleable(self) -> bool {
            matches!(self, Staged::MoveForward | Staged::Inventory)
        }
    }

    fn staged_bindings() -> ActionBindings<Staged> {
        let (bindings, warnings) = ActionBindings::<Staged>::load(&BTreeMap::new());
        assert_eq!(warnings, vec![]);
        bindings
    }

    fn staged_map() -> ActionMap<Staged> {
        ActionMap::new(staged_bindings(), 1.0)
    }

    fn staged_map_in(state: Screen) -> ActionMap<Staged> {
        let mut map = staged_map();
        map.set_state(state);
        map
    }

    #[test]
    fn a_shared_key_fires_only_the_live_states_action() {
        let mut playing = staged_map();
        let mut container = staged_map_in(Screen::Container);

        playing.key(Key::R, true);
        container.key(Key::R, true);
        let in_playing = playing.end_tick();
        let in_container = container.end_tick();

        assert!(in_playing.pressed(Staged::Reload));
        assert!(in_playing.held(Staged::Reload));
        assert!(!in_playing.pressed(Staged::LootAll));
        assert!(!in_playing.held(Staged::LootAll));
        assert!(in_container.pressed(Staged::LootAll));
        assert!(in_container.held(Staged::LootAll));
        assert!(!in_container.pressed(Staged::Reload));
        assert!(!in_container.held(Staged::Reload));
    }

    #[test]
    fn another_states_chord_does_not_swallow_a_live_key() {
        let mut playing = staged_map();
        let mut container = staged_map_in(Screen::Container);

        playing.key(Key::Ctrl, true);
        playing.key(Key::T, true);
        container.key(Key::Ctrl, true);
        container.key(Key::T, true);
        let in_playing = playing.end_tick();
        let in_container = container.end_tick();

        assert!(in_playing.pressed(Staged::FireMode));
        assert!(in_playing.held(Staged::FireMode));
        assert!(!in_playing.held(Staged::Sort));
        assert!(in_playing.held(Staged::Crouch));
        assert!(in_container.pressed(Staged::Sort));
        assert!(in_container.held(Staged::Sort));
        assert!(!in_container.held(Staged::FireMode));
        assert!(!in_container.held(Staged::Crouch));
    }

    #[test]
    fn another_states_hold_does_not_delay_a_live_press() {
        let mut map = staged_map();

        map.key(Key::E, true);
        let press = map.end_tick();
        let waiting = ticks(&mut map, HOLD + 2);
        map.key(Key::E, false);
        let release = map.end_tick();

        assert!(press.pressed(Staged::Use));
        assert!(press.held(Staged::Use));
        assert!(!press.pressed(Staged::Inspect));
        for frame in &waiting {
            assert!(frame.held(Staged::Use));
            assert!(!frame.pressed(Staged::Use));
            assert!(!frame.pressed(Staged::Inspect));
            assert!(!frame.held(Staged::Inspect));
        }
        assert!(release.released(Staged::Use));
        assert!(!release.held(Staged::Use));
        assert!(!release.pressed(Staged::Use));
        assert!(!release.pressed(Staged::Inspect));
    }

    #[test]
    fn an_action_in_two_states_fires_in_either() {
        let mut map = staged_map();

        map.key(Key::Tab, true);
        let in_playing = map.end_tick();
        map.key(Key::Tab, false);
        map.end_tick();
        map.set_state(Screen::Container);
        map.key(Key::Tab, true);
        let in_container = map.end_tick();

        assert!(in_playing.pressed(Staged::Inventory));
        assert!(in_playing.held(Staged::Inventory));
        assert!(in_container.pressed(Staged::Inventory));
        assert!(in_container.held(Staged::Inventory));
    }

    #[test]
    fn a_state_change_releases_actions_no_longer_live() {
        let mut map = staged_map();
        map.key(Key::W, true);
        let before = map.end_tick();

        map.set_state(Screen::Container);
        assert_eq!(map.state(), Screen::Container);
        let change = map.end_tick();
        let after = map.end_tick();
        map.key(Key::W, false);
        let up = map.end_tick();

        assert!(before.held(Staged::MoveForward));
        assert!(change.released(Staged::MoveForward));
        assert!(!change.held(Staged::MoveForward));
        assert!(!after.released(Staged::MoveForward));
        assert!(!after.held(Staged::MoveForward));
        assert!(!up.released(Staged::MoveForward));
        assert!(!up.held(Staged::MoveForward));
    }

    #[test]
    fn an_input_held_through_a_round_trip_stays_released_until_pressed_again() {
        let mut map = staged_map();
        map.key(Key::W, true);
        map.end_tick();
        map.set_state(Screen::Container);
        map.end_tick();

        map.set_state(Screen::Playing);
        let back = map.end_tick();
        let still = map.end_tick();
        map.key(Key::W, false);
        let up = map.end_tick();
        map.key(Key::W, true);
        let again = map.end_tick();

        for frame in [&back, &still, &up] {
            assert!(!frame.held(Staged::MoveForward));
            assert!(!frame.pressed(Staged::MoveForward));
            assert!(!frame.released(Staged::MoveForward));
        }
        assert!(again.pressed(Staged::MoveForward));
        assert!(again.held(Staged::MoveForward));
    }

    #[test]
    fn an_action_live_in_both_states_stays_held_through_a_change() {
        let mut map = staged_map();
        map.key(Key::Tab, true);
        let before = map.end_tick();

        map.set_state(Screen::Container);
        let change = map.end_tick();
        let after = map.end_tick();
        map.key(Key::Tab, false);
        let up = map.end_tick();

        assert!(before.held(Staged::Inventory));
        assert!(change.held(Staged::Inventory));
        assert!(!change.released(Staged::Inventory));
        assert!(!change.pressed(Staged::Inventory));
        assert!(after.held(Staged::Inventory));
        assert!(!up.held(Staged::Inventory));
        assert!(up.released(Staged::Inventory));
    }

    #[test]
    fn a_stateless_game_has_every_action_live() {
        let mut map = map(1.0);

        map.key(Key::W, true);
        map.key(Key::Space, true);
        map.mouse_button(MouseButton::Left, true);
        let first = map.end_tick();
        map.set_state(());
        let second = map.end_tick();

        for &action in TestAction::ALL {
            assert!(first.held(action), "{action:?}");
            assert!(first.pressed(action), "{action:?}");
            assert!(second.held(action), "{action:?}");
            assert!(!second.released(action), "{action:?}");
        }
    }

    #[test]
    fn a_map_starts_in_the_first_listed_state() {
        let mut map = staged_map();

        map.key(Key::R, true);
        let frame = map.end_tick();

        assert_eq!(map.state(), Screen::Playing);
        assert!(frame.held(Staged::Reload));
        assert!(!frame.held(Staged::LootAll));
    }

    #[test]
    fn setting_the_live_state_again_releases_nothing() {
        let mut map = staged_map();
        map.key(Key::W, true);
        map.end_tick();

        map.set_state(Screen::Playing);
        let frame = map.end_tick();

        assert_eq!(map.state(), Screen::Playing);
        assert!(frame.held(Staged::MoveForward));
        assert!(!frame.released(Staged::MoveForward));

        let mut bindings = staged_bindings();
        bindings.set(Staged::Use, vec![Binding::key(Key::E).doubled()]);
        let mut pending = ActionMap::new(bindings, 1.0);
        tap(&mut pending, Key::E);
        let mut frames = ticks(&mut pending, 3);

        pending.set_state(Screen::Playing);
        tap(&mut pending, Key::E);
        frames.extend(ticks(&mut pending, 3));

        assert_eq!(pressed_at(&frames, Staged::Use).len(), 1);
    }

    #[test]
    fn a_modifier_held_through_a_change_still_forms_a_chord() {
        let mut map = staged_map();
        map.key(Key::Ctrl, true);
        let before = map.end_tick();

        map.set_state(Screen::Container);
        map.key(Key::T, true);
        let frame = map.end_tick();

        assert!(before.held(Staged::Crouch));
        assert!(frame.released(Staged::Crouch));
        assert!(!frame.held(Staged::Crouch));
        assert!(frame.pressed(Staged::Sort));
        assert!(frame.held(Staged::Sort));
        assert!(!frame.held(Staged::FireMode));
    }

    #[test]
    fn a_held_key_never_drives_an_action_live_only_in_the_new_state() {
        let mut map = staged_map();
        map.key(Key::R, true);
        let mut frames = vec![map.end_tick()];

        map.set_state(Screen::Container);
        frames.extend(ticks(&mut map, 3));
        map.key(Key::R, true);
        frames.extend(ticks(&mut map, 2));
        map.key(Key::R, false);
        frames.extend(ticks(&mut map, 3));

        assert!(frames[0].held(Staged::Reload));
        assert!(frames[1].released(Staged::Reload));
        for (tick, frame) in frames.iter().enumerate() {
            assert!(!frame.pressed(Staged::LootAll), "tick {tick}");
            assert!(!frame.held(Staged::LootAll), "tick {tick}");
            assert!(!frame.released(Staged::LootAll), "tick {tick}");
        }
    }

    #[test]
    fn a_split_key_released_after_a_change_taps_nothing_no_longer_live() {
        let mut bindings = staged_bindings();
        bindings.set(Staged::Lean, vec![Binding::key(Key::R).held()]);
        let mut map = ActionMap::new(bindings, 1.0);
        map.key(Key::R, true);
        let mut frames = vec![map.end_tick()];

        map.set_state(Screen::Container);
        frames.push(map.end_tick());
        map.key(Key::R, false);
        frames.extend(ticks(&mut map, 3));

        for (tick, frame) in frames.iter().enumerate() {
            for action in [Staged::Reload, Staged::LootAll, Staged::Lean] {
                assert!(!frame.pressed(action), "tick {tick} {action:?}");
                assert!(!frame.held(action), "tick {tick} {action:?}");
                assert!(!frame.released(action), "tick {tick} {action:?}");
            }
        }
    }

    #[test]
    fn a_held_input_keeps_the_split_it_pressed_under() {
        let mut map = staged_map();
        map.key(Key::E, true);
        let press = map.end_tick();

        map.set_state(Screen::Container);
        let frames = ticks(&mut map, HOLD + 3);
        map.key(Key::E, false);
        let release = map.end_tick();

        assert!(press.held(Staged::Use));
        for (tick, frame) in frames.iter().enumerate() {
            assert!(frame.held(Staged::Use), "tick {tick}");
            assert!(!frame.released(Staged::Use), "tick {tick}");
            assert!(!frame.pressed(Staged::Inspect), "tick {tick}");
            assert!(!frame.held(Staged::Inspect), "tick {tick}");
        }
        assert!(release.released(Staged::Use));
        assert!(!release.held(Staged::Use));
        assert!(!release.pressed(Staged::Inspect));
    }

    #[test]
    fn a_pending_double_does_not_fire_after_a_change() {
        let mut bindings = staged_bindings();
        bindings.set(Staged::Use, vec![Binding::key(Key::E).doubled()]);
        let mut control = ActionMap::new(bindings.clone(), 1.0);
        let mut map = ActionMap::new(bindings, 1.0);
        tap(&mut control, Key::E);
        let mut control_frames = ticks(&mut control, 3);
        tap(&mut control, Key::E);
        control_frames.extend(ticks(&mut control, 3));
        tap(&mut map, Key::E);
        let mut frames = ticks(&mut map, 3);

        map.set_state(Screen::Container);
        tap(&mut map, Key::E);
        frames.extend(ticks(&mut map, DOUBLE + 3));

        assert_eq!(pressed_at(&control_frames, Staged::Use).len(), 1);
        assert_eq!(pressed_at(&frames, Staged::Use), Vec::<usize>::new());
        assert_eq!(held_at(&frames, Staged::Use), Vec::<usize>::new());
    }

    #[test]
    fn a_state_change_clears_latches_of_actions_no_longer_live() {
        let mut bindings = staged_bindings();
        bindings.set_mode(Staged::MoveForward, ActionMode::Toggle);
        bindings.set_mode(Staged::Inventory, ActionMode::Toggle);
        let mut map = ActionMap::new(bindings, 1.0);
        tap(&mut map, Key::W);
        tap(&mut map, Key::Tab);
        let latched = map.end_tick();

        map.set_state(Screen::Container);
        let change = map.end_tick();
        map.set_state(Screen::Playing);
        let back = map.end_tick();
        tap(&mut map, Key::W);
        let again = map.end_tick();

        assert!(latched.held(Staged::MoveForward));
        assert!(latched.held(Staged::Inventory));
        assert!(change.released(Staged::MoveForward));
        assert!(!change.held(Staged::MoveForward));
        assert!(change.held(Staged::Inventory));
        assert!(!change.released(Staged::Inventory));
        assert!(!back.held(Staged::MoveForward));
        assert!(back.held(Staged::Inventory));
        assert!(again.pressed(Staged::MoveForward));
        assert!(again.held(Staged::MoveForward));
        assert!(again.held(Staged::Inventory));
    }

    #[test]
    fn a_state_change_keeps_this_ticks_press_edges() {
        let mut map = staged_map();

        map.key(Key::W, true);
        map.set_state(Screen::Container);
        let frame = map.end_tick();

        assert!(frame.pressed(Staged::MoveForward));
        assert!(frame.released(Staged::MoveForward));
        assert!(!frame.held(Staged::MoveForward));
    }

    #[test]
    fn a_matured_hold_released_by_a_change_does_not_return_in_a_round_trip() {
        let mut map = staged_map_in(Screen::Container);
        map.key(Key::E, true);
        let matured = ticks(&mut map, HOLD + 2);

        map.set_state(Screen::Playing);
        let change = map.end_tick();
        let after = ticks(&mut map, 3);
        map.set_state(Screen::Container);
        let back = ticks(&mut map, 3);

        assert!(matured.last().unwrap().held(Staged::Inspect));
        assert!(change.released(Staged::Inspect));
        assert!(!change.held(Staged::Inspect));
        for frame in after.iter().chain(&back) {
            assert!(!frame.held(Staged::Inspect));
            assert!(!frame.pressed(Staged::Inspect));
            assert!(!frame.released(Staged::Inspect));
        }
    }

    #[test]
    fn a_press_without_a_hold_split_keeps_its_plain_action_when_a_hold_goes_live() {
        let mut bindings = staged_bindings();
        bindings.set(Staged::Inspect, vec![]);
        bindings.set(Staged::Lean, vec![Binding::key(Key::E).held()]);
        let mut map = ActionMap::new(bindings, 1.0);
        map.set_state(Screen::Container);
        map.key(Key::E, true);
        let press = map.end_tick();

        map.set_state(Screen::Playing);
        let frames = ticks(&mut map, HOLD + 3);

        assert!(press.pressed(Staged::Use));
        assert!(press.held(Staged::Use));
        for (tick, frame) in frames.iter().enumerate() {
            assert!(frame.held(Staged::Use), "tick {tick}");
            assert!(!frame.released(Staged::Use), "tick {tick}");
            assert!(!frame.pressed(Staged::Lean), "tick {tick}");
            assert!(!frame.held(Staged::Lean), "tick {tick}");
        }
    }

    #[test]
    fn a_preview_after_a_state_change_equals_the_tick_it_previews() {
        let mut map = staged_map();
        let mut storage = TickPreview::default();
        map.key(Key::W, true);
        map.key(Key::Tab, true);
        map.end_tick();
        map.peek_tick(&mut storage);

        map.set_state(Screen::Container);
        let preview = map.peek_tick(&mut storage);
        let again = map.peek_tick(&mut storage);
        let frame = map.end_tick();

        assert_eq!(preview, frame);
        assert_eq!(again, frame);
        assert!(frame.released(Staged::MoveForward));
        assert!(!frame.held(Staged::MoveForward));
        assert!(frame.held(Staged::Inventory));
    }

    #[test]
    fn release_all_after_a_change_keeps_the_state_and_resets_the_press_mask() {
        let mut map = staged_map();
        map.key(Key::W, true);
        map.end_tick();
        map.set_state(Screen::Container);
        map.end_tick();

        map.release_all();
        let released = ticks(&mut map, 2);
        map.key(Key::R, true);
        let frame = map.end_tick();

        assert_eq!(map.state(), Screen::Container);
        for released in &released {
            for &action in Staged::ALL {
                assert!(!released.held(action), "{action:?}");
            }
        }
        assert!(frame.pressed(Staged::LootAll));
        assert!(frame.held(Staged::LootAll));
        assert!(!frame.held(Staged::Reload));
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
    enum ContainerLatch {
        Scan,
    }

    impl Action for ContainerLatch {
        type State = Screen;

        const ALL: &'static [Self] = &[ContainerLatch::Scan];

        fn name(self) -> &'static str {
            "scan"
        }

        fn default_bindings(self) -> &'static [Binding] {
            const { &[Binding::key(Key::Y)] }
        }

        fn states(self) -> &'static [Screen] {
            &[Screen::Container]
        }

        fn toggleable(self) -> bool {
            true
        }
    }

    #[test]
    fn a_latch_cleared_by_leaving_its_state_is_off_when_the_state_returns() {
        let (mut bindings, _) = ActionBindings::<ContainerLatch>::load(&BTreeMap::new());
        bindings.set_mode(ContainerLatch::Scan, ActionMode::Toggle);
        let mut map = ActionMap::new(bindings, 1.0);
        map.set_state(Screen::Container);
        tap(&mut map, Key::Y);
        let latched = map.end_tick();

        map.set_state(Screen::Playing);
        let left = map.end_tick();
        map.set_state(Screen::Container);
        let back = map.end_tick();
        tap(&mut map, Key::Y);
        let again = map.end_tick();

        assert!(latched.held(ContainerLatch::Scan));
        assert!(left.released(ContainerLatch::Scan));
        assert!(!left.held(ContainerLatch::Scan));
        assert!(!back.held(ContainerLatch::Scan));
        assert!(!back.pressed(ContainerLatch::Scan));
        assert!(again.pressed(ContainerLatch::Scan));
        assert!(again.held(ContainerLatch::Scan));
    }
}
