//! Groups of enemies that wake together: what a group knows of each player, which events reach
//! it, and the staggered wake of its members. Plain data and pure functions; the sim owns the
//! random stream and passes its draws in.

use glam::Vec3;

use crate::grade::Grade;

/// The most players a group keeps knowledge of.
pub const PLAYER_SLOTS: usize = 4;

/// Which player an event or a piece of knowledge is about: one of [`PLAYER_SLOTS`] slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlayerSlot(u8);

impl PlayerSlot {
    /// The first slot, the only one a single-player sim uses.
    pub const FIRST: Self = Self(0);

    /// Slot `index`, or `None` past the last of the [`PLAYER_SLOTS`].
    pub fn new(index: u8) -> Option<Self> {
        (usize::from(index) < PLAYER_SLOTS).then_some(Self(index))
    }

    /// Where this slot sits in a group's per-player arrays, always below [`PLAYER_SLOTS`].
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// A group member: the sim's target number of the enemy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MemberId(pub u16);

/// A group's place in its [`Groups`]; it never changes while the groups stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupId(pub usize);

/// How a group came to know where a player is; declared best first, so the smaller is the better.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KnownSource {
    Seen,
    Hit,
    Heard,
}

/// Where a player is known to be, and how that was learned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Known {
    pub position: Vec3,
    pub source: KnownSource,
}

/// Where one member stands between asleep and awake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    Asleep,
    WakingIn(u32),
    Awake,
}

/// Something that reached the groups this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupEvent {
    /// The member that saw or was hit; `None` for a heard shot.
    pub member: Option<MemberId>,
    pub slot: PlayerSlot,
    pub position: Vec3,
    pub source: KnownSource,
}

/// The hearing range and wake delays a merge reads, from the enemy tuning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WakeTuning {
    /// Metres within which a shot wakes a group.
    pub hearing_range: f32,
    pub wake_min_ticks: u32,
    pub wake_max_ticks: u32,
}

/// One group: its members, what it knows of each player and how awake each member is.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// In ascending id order: a group is made from ascending ids and a removal keeps the order,
    /// so a merge that draws for members in turn draws in id order.
    pub members: Vec<MemberId>,
    /// Fixed when the group is made and never reassigned, dead or alive.
    leader: MemberId,
    pub knowledge: [Option<Known>; PLAYER_SLOTS],
    /// One entry per member, in member order.
    pub wake: Vec<Wake>,
    /// Whether the knowledge of each slot was set by this tick's merge.
    pub fresh: [bool; PLAYER_SLOTS],
    /// Whether each member became awake in this tick's merge, in member order.
    woke: Vec<bool>,
}

/// What a group's member calls out to the others; each kind has its own sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CalloutKind {
    /// The group's leader died.
    LeaderDown,
}

/// The grade a member fights as: `grade` lifted one step under `lift`, the grade of its living
/// leader when that leader is near and in sight, or `grade` itself with no lift.
pub fn effective_grade(grade: Grade, lift: Option<Grade>) -> Grade {
    lift.map_or(grade, |leader| grade.lifted(leader))
}

impl Group {
    /// The member that leads the group: its highest grade at creation, the lower id among equals.
    /// Never reassigned, so after the leader dies it names the dead leader.
    pub fn leader(&self) -> MemberId {
        self.leader
    }

    /// Whether the leader is still a member (dead members leave the group).
    pub fn leader_alive(&self) -> bool {
        self.index_of(self.leader).is_some()
    }

    /// The member that calls out for the group: the leader while it lives, else the member of
    /// the highest living grade by `grade_of`, the lower id among equals; `None` for a group
    /// with no member.
    pub fn caller(&self, grade_of: impl Fn(MemberId) -> Grade) -> Option<MemberId> {
        if self.leader_alive() {
            return Some(self.leader);
        }
        self.members
            .iter()
            .copied()
            .min_by_key(|&member| (std::cmp::Reverse(grade_of(member)), member))
    }

    /// A group of `members`; `leader` is the one of the highest grade, the lower id among equals.
    fn new(members: Vec<(MemberId, Grade)>) -> Self {
        let leader = members
            .iter()
            .min_by_key(|&&(member, grade)| (std::cmp::Reverse(grade), member))
            .map(|&(member, _)| member)
            .expect("a group needs at least one member");
        let members: Vec<MemberId> = members.into_iter().map(|(member, _)| member).collect();
        let count = members.len();
        Self {
            members,
            leader,
            knowledge: [None; PLAYER_SLOTS],
            wake: vec![Wake::Asleep; count],
            fresh: [false; PLAYER_SLOTS],
            woke: vec![false; count],
        }
    }

    fn index_of(&self, member: MemberId) -> Option<usize> {
        self.members.iter().position(|&id| id == member)
    }

    /// Where member `member` is told to go for `slot`: the group's known position, only when
    /// the member is awake and the knowledge is fresh this tick, or when the member woke this
    /// tick. A member is never told the same news twice.
    pub fn alert_for(&self, member: MemberId, slot: PlayerSlot) -> Option<Vec3> {
        let at = self.index_of(member)?;
        let slot = slot.index();
        let known = self.knowledge.get(slot)?.as_ref()?;
        let fresh = *self.fresh.get(slot)?;
        let woke = *self.woke.get(at)?;
        (*self.wake.get(at)? == Wake::Awake && (fresh || woke)).then_some(known.position)
    }

    /// Whether any member has begun to wake or is awake.
    pub fn is_stirring(&self) -> bool {
        self.wake.iter().any(|&wake| wake != Wake::Asleep)
    }

    fn merge(
        &mut self,
        events: &[GroupEvent],
        position_of: &dyn Fn(MemberId) -> Vec3,
        draw: &mut dyn FnMut() -> f32,
        tuning: &WakeTuning,
    ) {
        self.fresh = [false; PLAYER_SLOTS];
        self.woke.fill(false);
        if self.members.is_empty() {
            return;
        }
        let nobody_awake = !self.wake.contains(&Wake::Awake);
        let range_squared = tuning.hearing_range * tuning.hearing_range;
        let reaching: Vec<&GroupEvent> = events
            .iter()
            .filter(|event| match event.member {
                Some(member) => self.index_of(member).is_some(),
                None => {
                    nobody_awake
                        && self.members.iter().any(|&member| {
                            position_of(member).distance_squared(event.position) <= range_squared
                        })
                }
            })
            .collect();
        if reaching.is_empty() {
            self.count_down();
            return;
        }

        for slot in 0..PLAYER_SLOTS {
            // Of equal events `min_by_key` keeps the earlier.
            let best = reaching
                .iter()
                .filter(|event| event.slot.index() == slot)
                .min_by_key(|event| (event.source, event.member.map_or(u16::MAX, |m| m.0)));
            if let Some(event) = best {
                self.knowledge[slot] = Some(Known {
                    position: event.position,
                    source: event.source,
                });
                self.fresh[slot] = true;
            }
        }

        let mut woken_at_once = vec![false; self.members.len()];
        for event in &reaching {
            if let Some(at) = event.member.and_then(|member| self.index_of(member)) {
                woken_at_once[at] = true;
            }
        }
        for ((wake, woke), &at_once) in self.wake.iter_mut().zip(&mut self.woke).zip(&woken_at_once)
        {
            if at_once {
                *wake = Wake::Awake;
                *woke = true;
            } else if *wake == Wake::Asleep {
                // A reversed pair is the same range.
                let shortest = tuning.wake_min_ticks.min(tuning.wake_max_ticks);
                let longest = tuning.wake_min_ticks.max(tuning.wake_max_ticks);
                let spread = longest - shortest + 1;
                let step = (draw() * spread as f32).floor() as u32;
                *wake = Wake::WakingIn(shortest + step.min(spread - 1));
            }
        }
        self.count_down();
    }

    /// One tick of every wake in progress; a wake that runs out makes its member awake.
    fn count_down(&mut self) {
        for (wake, woke) in self.wake.iter_mut().zip(&mut self.woke) {
            if let Wake::WakingIn(left) = *wake {
                let left = left.saturating_sub(1);
                if left == 0 {
                    *wake = Wake::Awake;
                    *woke = true;
                } else {
                    *wake = Wake::WakingIn(left);
                }
            }
        }
    }
}

/// Every group of a sim, in the order they were made. A group stays in its place when its last
/// member leaves, so a [`GroupId`] names the same group for as long as the groups stand.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Groups {
    groups: Vec<Group>,
}

impl Groups {
    /// A new group of `members` with their grades, in ascending id order, all asleep and
    /// knowing nothing; the id is its place. Its leader is the highest grade, the lower id among
    /// equals.
    ///
    /// # Panics
    /// With "a group needs at least one member" when `members` is empty: a group's leader is
    /// one of its members, so a group of none has no leader to name.
    pub fn add(&mut self, members: Vec<(MemberId, Grade)>) -> GroupId {
        self.groups.push(Group::new(members));
        GroupId(self.groups.len() - 1)
    }

    pub fn get(&self, id: GroupId) -> Option<&Group> {
        self.groups.get(id.0)
    }

    /// Groups made, emptied ones included.
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Takes `member` out of its group (it died). The group stays where it is, even with no
    /// member left. Does nothing for a member in no group.
    pub fn remove_member(&mut self, member: MemberId) {
        for group in &mut self.groups {
            if let Some(at) = group.index_of(member) {
                group.members.remove(at);
                group.wake.remove(at);
                group.woke.remove(at);
            }
        }
    }

    /// Applies one tick's `events` to every group, in group order, then counts the wakes down.
    ///
    /// `position_of` gives where a living member stands; `draw` gives the next number in
    /// `[0, 1)` of the group stream, called once per member scheduled to wake, in member-id
    /// order.
    ///
    /// Returns the groups that went from nobody stirring to someone stirring in this merge.
    pub fn merge(
        &mut self,
        events: &[GroupEvent],
        position_of: &dyn Fn(MemberId) -> Vec3,
        draw: &mut dyn FnMut() -> f32,
        tuning: &WakeTuning,
    ) -> Vec<GroupId> {
        let mut stirred = Vec::new();
        for (at, group) in self.groups.iter_mut().enumerate() {
            let was_stirring = group.is_stirring();
            group.merge(events, position_of, draw, tuning);
            if !was_stirring && group.is_stirring() {
                stirred.push(GroupId(at));
            }
        }
        stirred
    }
}

/// How a wave of `count` enemies divides into groups: `ceil(count / 4)` groups, as even as
/// possible, larger first. A count of one gives one group of one; none gives no group.
pub fn group_sizes(count: u32) -> Vec<u32> {
    let groups = count.div_ceil(4);
    if groups == 0 {
        return Vec::new();
    }
    let (each, extra) = (count / groups, count % groups);
    (0..groups).map(|at| each + u32::from(at < extra)).collect()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use proptest::prelude::*;

    use super::*;

    const SLOT: PlayerSlot = PlayerSlot(0);

    fn tuning() -> WakeTuning {
        WakeTuning {
            hearing_range: 20.0,
            wake_min_ticks: 6,
            wake_max_ticks: 30,
        }
    }

    /// A tuning whose every wake takes `ticks`.
    fn waking_in(ticks: u32) -> WakeTuning {
        WakeTuning {
            wake_min_ticks: ticks,
            wake_max_ticks: ticks,
            ..tuning()
        }
    }

    /// Members `raw`, every one experienced, as a group is added.
    fn members(raw: &[u16]) -> Vec<(MemberId, Grade)> {
        raw.iter()
            .map(|&id| (MemberId(id), Grade::Experienced))
            .collect()
    }

    fn ids(raw: &[u16]) -> Vec<MemberId> {
        raw.iter().copied().map(MemberId).collect()
    }

    fn seen(member: u16, at: Vec3) -> GroupEvent {
        GroupEvent {
            member: Some(MemberId(member)),
            slot: SLOT,
            position: at,
            source: KnownSource::Seen,
        }
    }

    fn hit(member: u16, at: Vec3) -> GroupEvent {
        GroupEvent {
            source: KnownSource::Hit,
            ..seen(member, at)
        }
    }

    fn heard(at: Vec3) -> GroupEvent {
        GroupEvent {
            member: None,
            source: KnownSource::Heard,
            ..seen(0, at)
        }
    }

    fn here() -> Vec3 {
        Vec3::new(1.0, 0.0, 2.0)
    }

    fn there() -> Vec3 {
        Vec3::new(-4.0, 0.0, 7.0)
    }

    fn elsewhere() -> Vec3 {
        Vec3::new(9.0, 0.0, -3.0)
    }

    /// Everyone stands at the origin, within hearing of a shot nearby.
    fn at_origin(_: MemberId) -> Vec3 {
        Vec3::ZERO
    }

    /// Merges `events` with `draws` handed out in order; a draw past the list fails the test.
    fn merge_with(
        groups: &mut Groups,
        events: &[GroupEvent],
        position_of: &dyn Fn(MemberId) -> Vec3,
        draws: &[f32],
        tuning: &WakeTuning,
    ) -> usize {
        let used = Cell::new(0);
        groups.merge(
            events,
            position_of,
            &mut || {
                let next = *draws
                    .get(used.get())
                    .unwrap_or_else(|| panic!("draw {} was not expected", used.get()));
                used.set(used.get() + 1);
                next
            },
            tuning,
        );
        used.get()
    }

    /// A merge that fails the test if it draws.
    fn merge_without_draws(groups: &mut Groups, events: &[GroupEvent], tuning: &WakeTuning) {
        merge_with(groups, events, &at_origin, &[], tuning);
    }

    fn only(groups: &Groups) -> &Group {
        groups.get(GroupId(0)).expect("the first group")
    }

    fn wake_of(group: &Group, member: u16) -> Wake {
        let at = group
            .members
            .iter()
            .position(|&id| id == MemberId(member))
            .unwrap_or_else(|| panic!("member {member} is not in {:?}", group.members));
        group.wake[at]
    }

    fn is_waking(wake: Wake) -> bool {
        matches!(wake, Wake::WakingIn(_))
    }

    fn told(group: &Group, member: u16) -> Option<Vec3> {
        group.alert_for(MemberId(member), SLOT)
    }

    /// A group of `ids` and the merge of `events` into it, drawing `draws`.
    fn group_after(ids: &[u16], events: &[GroupEvent], draws: &[f32]) -> Groups {
        let mut groups = Groups::default();
        groups.add(members(ids));
        merge_with(&mut groups, events, &at_origin, draws, &tuning());
        groups
    }

    #[test]
    fn group_sizes_match_the_examples_of_the_spec() {
        let sizes: Vec<(u32, Vec<u32>)> = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 13]
            .into_iter()
            .map(|count| (count, group_sizes(count)))
            .collect();

        assert_eq!(
            sizes,
            [
                (1, vec![1]),
                (2, vec![2]),
                (3, vec![3]),
                (4, vec![4]),
                (5, vec![3, 2]),
                (6, vec![3, 3]),
                (7, vec![4, 3]),
                (8, vec![4, 4]),
                (9, vec![3, 3, 3]),
                (10, vec![4, 3, 3]),
                (13, vec![4, 3, 3, 3]),
            ]
        );
    }

    proptest! {
        #[test]
        fn group_sizes_cover_the_wave_and_stay_within_two_to_four(count in 2u32..400) {
            let sizes = group_sizes(count);

            prop_assert_eq!(sizes.iter().sum::<u32>(), count);
            prop_assert_eq!(sizes.len() as u32, count.div_ceil(4));
            prop_assert!(sizes.iter().all(|size| (2..=4).contains(size)), "{sizes:?}");
            prop_assert!(sizes.windows(2).all(|pair| pair[0] >= pair[1]), "{sizes:?}");
            prop_assert!(
                sizes.first().zip(sizes.last()).is_some_and(|(big, small)| big - small <= 1),
                "{sizes:?} is not as even as it can be"
            );
        }
    }

    #[test]
    fn a_new_group_is_asleep_and_knows_nothing() {
        let mut groups = Groups::default();

        let first = groups.add(members(&[4, 5, 6]));
        let second = groups.add(members(&[7, 8]));

        assert_eq!((first, second), (GroupId(0), GroupId(1)));
        assert_eq!(groups.len(), 2);
        let group = groups.get(first).expect("the first group");
        assert_eq!(group.members, ids(&[4, 5, 6]));
        assert_eq!(group.wake, [Wake::Asleep; 3]);
        assert_eq!(group.knowledge, [None; PLAYER_SLOTS]);
        assert_eq!(group.fresh, [false; PLAYER_SLOTS]);
        assert_eq!(told(group, 4), None);
    }

    #[test]
    fn the_member_whose_event_it_was_wakes_at_once() {
        for (event, source) in [
            (seen(2, here()), KnownSource::Seen),
            (hit(2, here()), KnownSource::Hit),
        ] {
            let mut groups = Groups::default();
            groups.add(members(&[1, 2, 3]));

            let drawn = merge_with(&mut groups, &[event], &at_origin, &[0.0, 0.5], &tuning());

            let group = only(&groups);
            assert_eq!(drawn, 2, "{source:?}: one draw for each of the other two");
            assert_eq!(wake_of(group, 2), Wake::Awake, "{source:?}");
            assert!(is_waking(wake_of(group, 1)), "{source:?}: {:?}", group.wake);
            assert!(is_waking(wake_of(group, 3)), "{source:?}: {:?}", group.wake);
            assert_eq!(
                group.knowledge[0],
                Some(Known {
                    position: here(),
                    source
                })
            );
            assert_eq!(told(group, 2), Some(here()), "{source:?}");
            assert_eq!(told(group, 1), None, "{source:?}: it is still waking");
            assert_eq!(told(group, 3), None, "{source:?}: it is still waking");
        }
    }

    #[test]
    fn a_heard_shot_wakes_every_member_after_a_delay_and_nobody_at_once() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));

        let drawn = merge_with(
            &mut groups,
            &[heard(here())],
            &at_origin,
            &[0.0, 0.0],
            &waking_in(3),
        );

        let first = only(&groups).clone();
        assert_eq!(drawn, 2);
        assert!(
            first.wake.iter().all(|&wake| is_waking(wake)),
            "{:?}",
            first.wake
        );
        assert_eq!(told(&first, 1), None);
        assert_eq!(told(&first, 2), None);
        assert_eq!(
            first.knowledge[0],
            Some(Known {
                position: here(),
                source: KnownSource::Heard
            })
        );
        merge_without_draws(&mut groups, &[], &waking_in(3));
        merge_without_draws(&mut groups, &[], &waking_in(3));
        let woken = only(&groups);
        assert_eq!(woken.wake, [Wake::Awake; 2]);
        assert_eq!(told(woken, 1), Some(here()));
        assert_eq!(told(woken, 2), Some(here()));
    }

    #[test]
    fn the_others_wake_on_the_tick_their_delay_runs_out_and_are_told_then() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        let delay = waking_in(3);
        merge_with_one_draw(&mut groups, &[seen(1, here())], &delay);
        let mut woke = Vec::new();

        for tick in 2..=5 {
            merge_without_draws(&mut groups, &[], &delay);
            woke.push((
                tick,
                wake_of(only(&groups), 2) == Wake::Awake,
                told(only(&groups), 2),
            ));
        }

        // The merge that schedules the wake is the first of its three ticks.
        assert_eq!(
            woke,
            [
                (2, false, None),
                (3, true, Some(here())),
                (4, true, None),
                (5, true, None),
            ]
        );
    }

    /// One merge that takes exactly one draw, 0.0.
    fn merge_with_one_draw(groups: &mut Groups, events: &[GroupEvent], tuning: &WakeTuning) {
        merge_with(groups, events, &at_origin, &[0.0], tuning);
    }

    proptest! {
        #[test]
        fn wake_delays_fall_within_min_and_max_and_are_drawn_in_member_order(
            min in 1u32..20,
            span in 0u32..30,
            first in 0.0f32..0.999,
            second in 0.0f32..0.999,
        ) {
            let tuning = WakeTuning {
                wake_min_ticks: min,
                wake_max_ticks: min + span,
                ..tuning()
            };
            let delay = |draw: f32| min + (draw * (span + 1) as f32).floor() as u32;
            let mut groups = Groups::default();
            groups.add(members(&[4, 6, 9]));
            merge_with(&mut groups, &[seen(6, here())], &at_origin, &[first, second], &tuning);
            let mut awake_on: [Option<u32>; 2] = [None, None];

            for tick in 1..=min + span + 1 {
                if tick > 1 {
                    merge_with(&mut groups, &[], &at_origin, &[], &tuning);
                }
                for (slot, member) in [4, 9].into_iter().enumerate() {
                    if awake_on[slot].is_none() && wake_of(only(&groups), member) == Wake::Awake {
                        awake_on[slot] = Some(tick);
                    }
                }
            }

            prop_assert_eq!(awake_on[0], Some(delay(first)), "member 4 takes the first draw");
            prop_assert_eq!(awake_on[1], Some(delay(second)), "member 9 takes the second draw");
            for ticks in awake_on.into_iter().flatten() {
                prop_assert!((min..=min + span).contains(&ticks), "{ticks} ticks");
            }
        }
    }

    #[test]
    fn a_member_already_waking_is_not_scheduled_again() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2, 3]));
        merge_with(
            &mut groups,
            &[seen(1, here())],
            &at_origin,
            &[0.0, 0.0],
            &tuning(),
        );
        let before = only(&groups).wake.clone();

        let drawn = merge_with(&mut groups, &[hit(3, there())], &at_origin, &[], &tuning());

        let group = only(&groups);
        assert_eq!(
            drawn, 0,
            "the sleeping were all scheduled by the first event"
        );
        assert_eq!(
            wake_of(group, 3),
            Wake::Awake,
            "its own event wakes it at once"
        );
        assert_eq!(wake_of(group, 1), Wake::Awake);
        assert!(is_waking(before[1]));
        assert!(is_waking(wake_of(group, 2)));
    }

    #[test]
    fn the_best_source_wins_a_tick_seen_over_hit_over_heard() {
        let orders: [[usize; 3]; 6] = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        let all = [heard(here()), hit(2, there()), seen(3, elsewhere())];

        for order in orders {
            let events = order.map(|index| all[index]);
            let groups = group_after(&[1, 2, 3], &events, &[0.0, 0.0]);

            assert_eq!(
                only(&groups).knowledge[0],
                Some(Known {
                    position: elsewhere(),
                    source: KnownSource::Seen
                }),
                "events in order {order:?}"
            );
        }
        let hit_and_heard = group_after(&[1, 2, 3], &[heard(here()), hit(2, there())], &[0.0, 0.0]);
        let heard_alone = group_after(&[1, 2, 3], &[heard(here())], &[0.0, 0.0, 0.0]);
        assert_eq!(
            only(&hit_and_heard).knowledge[0].map(|known| (known.position, known.source)),
            Some((there(), KnownSource::Hit))
        );
        assert_eq!(
            only(&heard_alone).knowledge[0].map(|known| (known.position, known.source)),
            Some((here(), KnownSource::Heard))
        );
    }

    #[test]
    fn equal_sources_go_to_the_lower_member_id_then_the_earlier_event() {
        let by_member = group_after(
            &[1, 2, 3],
            &[seen(3, elsewhere()), seen(1, there())],
            &[0.0, 0.0],
        );
        let by_member_reversed = group_after(
            &[1, 2, 3],
            &[seen(1, there()), seen(3, elsewhere())],
            &[0.0, 0.0],
        );
        let by_order = group_after(&[1, 2], &[heard(here()), heard(there())], &[0.0, 0.0]);
        let by_order_reversed = group_after(&[1, 2], &[heard(there()), heard(here())], &[0.0, 0.0]);

        let position = |groups: &Groups| only(groups).knowledge[0].map(|known| known.position);

        assert_eq!(position(&by_member), Some(there()));
        assert_eq!(position(&by_member_reversed), Some(there()));
        assert_eq!(position(&by_order), Some(here()));
        assert_eq!(position(&by_order_reversed), Some(there()));
    }

    #[test]
    fn a_sighting_or_a_hit_reaches_only_its_own_group() {
        for event in [seen(1, here()), hit(1, here())] {
            let mut groups = Groups::default();
            groups.add(members(&[1, 2]));
            groups.add(members(&[3, 4]));

            let drawn = merge_with(&mut groups, &[event], &at_origin, &[0.0], &tuning());

            let other = groups.get(GroupId(1)).expect("the second group");
            assert_eq!(drawn, 1, "{event:?}: only the first group's second member");
            assert_eq!(other.wake, [Wake::Asleep; 2], "{event:?}");
            assert_eq!(other.knowledge, [None; PLAYER_SLOTS], "{event:?}");
            assert!(other.fresh.iter().all(|&fresh| !fresh), "{event:?}");
        }
    }

    #[test]
    fn a_heard_shot_reaches_every_sleeping_group_in_range_in_group_order() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        groups.add(members(&[3, 4]));

        let drawn = merge_with(
            &mut groups,
            &[heard(here())],
            &at_origin,
            &[0.0, 0.0, 0.99, 0.99],
            &tuning(),
        );

        assert_eq!(drawn, 4);
        for id in [GroupId(0), GroupId(1)] {
            let group = groups.get(id).expect("both groups exist");
            assert_eq!(
                group.knowledge[0].map(|known| known.source),
                Some(KnownSource::Heard),
                "{id:?}"
            );
            assert!(group.wake.iter().all(|&wake| is_waking(wake)), "{id:?}");
        }
        // The first merge is the first tick of each wait: 6 ticks for the first group's
        // draws of 0.0, 30 for the second group's draws of 0.99.
        let mut woke = [None, None];
        for merge in 2..=30 {
            merge_without_draws(&mut groups, &[], &tuning());
            for (slot, id) in [GroupId(0), GroupId(1)].into_iter().enumerate() {
                let group = groups.get(id).expect("both groups exist");
                if woke[slot].is_none() && group.wake.iter().all(|&wake| wake == Wake::Awake) {
                    woke[slot] = Some(merge);
                }
            }
        }
        assert_eq!(
            woke,
            [Some(6), Some(30)],
            "the merge on which each group woke"
        );
    }

    #[test]
    fn a_heard_shot_reaches_no_group_with_an_awake_member() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        groups.add(members(&[3, 4]));
        merge_with(
            &mut groups,
            &[seen(1, here())],
            &at_origin,
            &[0.0],
            &tuning(),
        );
        let alerted = groups.get(GroupId(0)).expect("the first group").clone();

        let drawn = merge_with(
            &mut groups,
            &[heard(there())],
            &at_origin,
            &[0.0, 0.0],
            &tuning(),
        );

        let first = groups.get(GroupId(0)).expect("the first group");
        let second = groups.get(GroupId(1)).expect("the second group");
        assert_eq!(drawn, 2, "only the group with nobody awake is scheduled");
        assert_eq!(first.knowledge, alerted.knowledge, "no coarser position");
        assert_eq!(first.wake[0], Wake::Awake);
        assert_eq!(
            told(first, 1),
            None,
            "nothing new was said to the awake member"
        );
        assert_eq!(
            second.knowledge[0],
            Some(Known {
                position: there(),
                source: KnownSource::Heard
            })
        );
    }

    #[test]
    fn a_heard_shot_is_not_passed_on_to_a_group_out_of_its_range() {
        // 15 m from the shot, and the second group another 15 m on: 30 m from the shot but
        // inside the range of the first group, which is awake long before the checks.
        let near = |member: MemberId| {
            if member.0 <= 2 {
                here() + Vec3::new(15.0, 0.0, 0.0)
            } else {
                here() + Vec3::new(30.0, 0.0, 0.0)
            }
        };
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        groups.add(members(&[3, 4]));
        merge_with(&mut groups, &[heard(here())], &near, &[0.0, 0.0], &tuning());

        for _ in 0..40 {
            merge_with(&mut groups, &[], &near, &[], &tuning());
        }

        let first = groups.get(GroupId(0)).expect("the first group");
        let second = groups.get(GroupId(1)).expect("the second group");
        assert_eq!(first.wake, [Wake::Awake; 2], "the group in range woke");
        assert_eq!(second.wake, [Wake::Asleep; 2], "waking is not catching");
        assert_eq!(second.knowledge, [None; PLAYER_SLOTS]);
    }

    #[test]
    fn a_shot_at_exactly_hearing_range_is_heard() {
        // 12, 0, 16 and 0, 12, 16 are 20 m from the origin: a 3-4-5 triangle scaled by four.
        let heard_at = |at: Vec3| {
            let mut groups = Groups::default();
            groups.add(members(&[1]));
            let standing = move |_: MemberId| at;
            merge_with(
                &mut groups,
                &[heard(Vec3::ZERO)],
                &standing,
                &[0.0],
                &tuning(),
            );
            is_waking(wake_of(only(&groups), 1))
        };

        assert!(
            heard_at(Vec3::new(12.0, 0.0, 16.0)),
            "20 m along the ground"
        );
        assert!(heard_at(Vec3::new(0.0, 12.0, 16.0)), "20 m through the air");
        assert!(!heard_at(Vec3::new(12.0, 0.0, 16.01)), "just past 20 m");
        assert!(
            !heard_at(Vec3::new(0.0, 12.1, 16.0)),
            "just past 20 m, above"
        );
    }

    #[test]
    fn a_group_hears_a_shot_when_any_one_member_is_in_range() {
        let spread = |member: MemberId| {
            if member.0 == 2 {
                Vec3::new(5.0, 0.0, 0.0)
            } else {
                Vec3::new(500.0, 0.0, 0.0)
            }
        };
        let mut groups = Groups::default();
        groups.add(members(&[1, 2, 3]));

        let drawn = merge_with(
            &mut groups,
            &[heard(Vec3::ZERO)],
            &spread,
            &[0.0, 0.0, 0.0],
            &tuning(),
        );

        assert_eq!(drawn, 3);
        assert!(only(&groups).wake.iter().all(|&wake| is_waking(wake)));
    }

    #[test]
    fn knowledge_is_kept_per_player_slot() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        let second_player = GroupEvent {
            slot: PlayerSlot(1),
            ..seen(1, there())
        };

        merge_with(&mut groups, &[second_player], &at_origin, &[0.0], &tuning());

        let group = only(&groups);
        assert_eq!(group.knowledge[0], None);
        assert_eq!(
            group.knowledge[1],
            Some(Known {
                position: there(),
                source: KnownSource::Seen
            })
        );
        assert_eq!(group.fresh, [false, true, false, false]);
        assert_eq!(group.alert_for(MemberId(1), PlayerSlot(1)), Some(there()));
        assert_eq!(group.alert_for(MemberId(1), PlayerSlot(0)), None);
    }

    #[test]
    fn stale_knowledge_is_not_repeated_to_an_awake_member() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        let delay = waking_in(2);
        merge_with(&mut groups, &[seen(1, here())], &at_origin, &[0.0], &delay);
        let on_the_event = (only(&groups).fresh[0], told(only(&groups), 1));

        merge_without_draws(&mut groups, &[], &delay);
        let on_the_wake = (
            only(&groups).fresh[0],
            told(only(&groups), 1),
            told(only(&groups), 2),
        );
        merge_without_draws(&mut groups, &[], &delay);
        let after = (
            only(&groups).fresh[0],
            told(only(&groups), 1),
            told(only(&groups), 2),
        );
        merge_without_draws(&mut groups, &[seen(2, there())], &delay);
        let on_news = (told(only(&groups), 1), told(only(&groups), 2));

        assert_eq!(on_the_event, (true, Some(here())));
        assert_eq!(
            on_the_wake,
            (false, None, Some(here())),
            "the one that woke is told, the awake one is not"
        );
        assert_eq!(after, (false, None, None));
        assert_eq!(
            on_news,
            (Some(there()), Some(there())),
            "new news reaches every awake member"
        );
        assert!(
            only(&groups).knowledge[0].is_some_and(|known| known.position == there()),
            "the knowledge itself is kept"
        );
    }

    #[test]
    fn a_dead_member_leaves_its_group() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2, 3]));
        groups.add(members(&[4, 5]));
        merge_with(
            &mut groups,
            &[seen(1, here())],
            &at_origin,
            &[0.0, 0.99],
            &tuning(),
        );

        groups.remove_member(MemberId(2));

        let group = only(&groups);
        assert_eq!(group.members, ids(&[1, 3]));
        assert_eq!(group.wake.len(), 2);
        assert_eq!(wake_of(group, 1), Wake::Awake);
        assert!(is_waking(wake_of(group, 3)));
        assert_eq!(told(group, 2), None);
        assert_eq!(groups.len(), 2);
        // Member 3 drew 0.99 of 6 to 30: it still wakes on its own tick, not member 2's.
        for _ in 2..30 {
            merge_without_draws(&mut groups, &[], &tuning());
            assert!(is_waking(wake_of(only(&groups), 3)));
        }
        merge_without_draws(&mut groups, &[], &tuning());
        assert_eq!(wake_of(only(&groups), 3), Wake::Awake);
    }

    #[test]
    fn a_group_whose_members_all_died_stays_in_place_and_is_never_woken() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        groups.add(members(&[3, 4]));
        let asked = Cell::new(Vec::new());
        let positions = |member: MemberId| {
            let mut seen_so_far = asked.take();
            seen_so_far.push(member.0);
            asked.set(seen_so_far);
            Vec3::ZERO
        };

        groups.remove_member(MemberId(1));
        groups.remove_member(MemberId(2));
        groups.remove_member(MemberId(9));
        let drawn = merge_with(
            &mut groups,
            &[heard(here())],
            &positions,
            &[0.0, 0.0],
            &tuning(),
        );

        let empty = only(&groups);
        let second = groups.get(GroupId(1)).expect("the second group");
        assert_eq!(groups.len(), 2, "the group keeps its place");
        assert!(empty.members.is_empty());
        assert!(empty.wake.is_empty());
        assert_eq!(empty.knowledge, [None; PLAYER_SLOTS]);
        assert_eq!(drawn, 2, "only the living group was scheduled");
        assert!(second.wake.iter().all(|&wake| is_waking(wake)));
        let asked = asked.take();
        assert!(
            asked.iter().all(|&member| member == 3 || member == 4),
            "asked where {asked:?} stand"
        );
    }

    #[test]
    fn an_event_from_a_member_of_no_group_changes_nothing() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        let before = groups.clone();

        let drawn = merge_with(&mut groups, &[seen(99, here())], &at_origin, &[], &tuning());

        assert_eq!(drawn, 0);
        assert_eq!(groups, before);
    }

    #[test]
    fn a_sighting_and_a_hit_in_one_tick_wake_both_members_and_draw_once() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2, 3]));

        let drawn = merge_with(
            &mut groups,
            &[seen(3, here()), hit(2, there())],
            &at_origin,
            &[0.0],
            &tuning(),
        );

        let group = only(&groups);
        assert_eq!(drawn, 1, "only member 1 is left to schedule");
        assert_eq!(wake_of(group, 2), Wake::Awake);
        assert_eq!(wake_of(group, 3), Wake::Awake);
        assert!(is_waking(wake_of(group, 1)), "{:?}", group.wake);
        assert_eq!(
            group.knowledge[0],
            Some(Known {
                position: here(),
                source: KnownSource::Seen
            })
        );
    }

    #[test]
    fn a_second_shot_heard_while_waking_updates_the_knowledge_and_draws_nothing() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        merge_with(
            &mut groups,
            &[heard(here())],
            &at_origin,
            &[0.0, 0.0],
            &tuning(),
        );
        merge_without_draws(&mut groups, &[], &tuning());

        let drawn = merge_with(&mut groups, &[heard(there())], &at_origin, &[], &tuning());

        let group = only(&groups);
        assert_eq!(drawn, 0, "members already waking are not drawn for again");
        assert_eq!(
            group.knowledge[0],
            Some(Known {
                position: there(),
                source: KnownSource::Heard
            })
        );
        assert!(group.wake.iter().all(|&wake| is_waking(wake)));
    }

    #[test]
    fn a_member_removed_while_waking_leaves_nobody_to_wake_and_nothing_to_tell() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        merge_with(
            &mut groups,
            &[seen(1, here())],
            &at_origin,
            &[0.0],
            &tuning(),
        );

        groups.remove_member(MemberId(2));
        for _ in 0..40 {
            merge_without_draws(&mut groups, &[], &tuning());
        }

        let group = only(&groups);
        assert_eq!(group.members, ids(&[1]));
        assert_eq!(group.wake, [Wake::Awake]);
        assert_eq!(told(group, 2), None);
        assert_eq!(told(group, 1), None, "the news was told once, long ago");
    }

    #[test]
    fn a_reversed_wake_range_is_taken_as_the_same_range_either_way_round() {
        let reversed = WakeTuning {
            wake_min_ticks: 30,
            wake_max_ticks: 6,
            ..tuning()
        };
        for draws in [[0.0, 0.0], [0.5, 0.5], [0.99, 0.99], [0.0, 0.99]] {
            let mut groups = Groups::default();
            groups.add(members(&[1, 2, 3]));
            merge_with(
                &mut groups,
                &[seen(1, here())],
                &at_origin,
                &draws,
                &reversed,
            );
            let mut woke: [Option<u32>; 2] = [None, None];

            for merge in 1..=60 {
                if merge > 1 {
                    merge_with(&mut groups, &[], &at_origin, &[], &reversed);
                }
                for (slot, member) in [2, 3].into_iter().enumerate() {
                    if woke[slot].is_none() && wake_of(only(&groups), member) == Wake::Awake {
                        woke[slot] = Some(merge);
                    }
                }
            }

            for ticks in woke {
                let ticks = ticks.expect("every member wakes in the end");
                assert!(
                    (6..=30).contains(&ticks),
                    "draws {draws:?}: woke after {ticks} ticks, outside 6 to 30"
                );
            }
        }
    }

    #[test]
    fn a_group_is_stirring_once_any_member_is_waking_or_awake() {
        let mut asleep = Groups::default();
        asleep.add(members(&[1, 2]));
        merge_without_draws(&mut asleep, &[], &tuning());
        let mut waking = Groups::default();
        waking.add(members(&[1, 2]));
        merge_with(
            &mut waking,
            &[heard(here())],
            &at_origin,
            &[0.99, 0.99],
            &tuning(),
        );
        let awake = group_after(&[1], &[seen(1, here())], &[]);

        assert!(!only(&asleep).is_stirring());
        assert!(only(&waking).is_stirring());
        assert!(only(&awake).is_stirring());
        assert_eq!(
            only(&waking)
                .wake
                .iter()
                .filter(|&&w| w == Wake::Awake)
                .count(),
            0
        );
    }

    #[test]
    fn a_merge_returns_the_groups_that_began_to_stir_in_it() {
        let mut groups = Groups::default();
        groups.add(members(&[1, 2]));
        groups.add(members(&[3, 4]));
        groups.add(members(&[5, 6]));

        let quiet = merge_with_ids(&mut groups, &[], &[]);
        let first = merge_with_ids(&mut groups, &[seen(3, here())], &[0.99]);
        let still_stirring = merge_with_ids(&mut groups, &[], &[]);
        let again = merge_with_ids(&mut groups, &[hit(4, there())], &[]);
        let two_at_once = merge_with_ids(
            &mut groups,
            &[seen(1, here()), seen(5, here())],
            &[0.99, 0.99],
        );

        assert_eq!(quiet, []);
        assert_eq!(first, [GroupId(1)]);
        assert_eq!(still_stirring, []);
        assert_eq!(again, [], "a group already stirring is not new");
        assert_eq!(two_at_once, [GroupId(0), GroupId(2)]);
    }

    /// A merge with `draws`, returning the groups it began to stir.
    fn merge_with_ids(groups: &mut Groups, events: &[GroupEvent], draws: &[f32]) -> Vec<GroupId> {
        let used = Cell::new(0);
        groups.merge(
            events,
            &at_origin,
            &mut || {
                let next = *draws
                    .get(used.get())
                    .unwrap_or_else(|| panic!("draw {} was not expected", used.get()));
                used.set(used.get() + 1);
                next
            },
            &tuning(),
        )
    }

    #[test]
    fn a_slot_exists_only_below_the_slot_count() {
        let last = u8::try_from(PLAYER_SLOTS - 1).expect("a few slots");
        assert_eq!(PlayerSlot::new(0), Some(PlayerSlot::FIRST));
        assert_eq!(
            PlayerSlot::new(last).map(PlayerSlot::index),
            Some(PLAYER_SLOTS - 1)
        );
        assert_eq!(PlayerSlot::new(last + 1), None);
        assert_eq!(PlayerSlot::new(u8::MAX), None);
    }

    #[test]
    fn a_draw_of_one_never_waits_past_the_longest_wake() {
        for draw in [1.0, 0.999_999_9, 0.99] {
            let mut groups = Groups::default();
            groups.add(members(&[1, 2]));
            merge_with(
                &mut groups,
                &[seen(1, here())],
                &at_origin,
                &[draw],
                &tuning(),
            );
            let mut awake_on = None;

            for merge in 1..=40 {
                if merge > 1 {
                    merge_without_draws(&mut groups, &[], &tuning());
                }
                if awake_on.is_none() && wake_of(only(&groups), 2) == Wake::Awake {
                    awake_on = Some(merge);
                }
            }

            assert_eq!(
                awake_on,
                Some(30),
                "draw {draw}: the member wakes on the longest wake"
            );
        }
    }

    #[test]
    fn a_reversed_wake_range_spreads_a_draw_over_the_whole_range() {
        let reversed = WakeTuning {
            wake_min_ticks: 30,
            wake_max_ticks: 6,
            ..tuning()
        };
        let wake_merge = |draw: f32| {
            let mut groups = Groups::default();
            groups.add(members(&[1, 2]));
            merge_with(
                &mut groups,
                &[seen(1, here())],
                &at_origin,
                &[draw],
                &reversed,
            );
            (1..=40).find(|&merge| {
                if merge > 1 {
                    merge_with(&mut groups, &[], &at_origin, &[], &reversed);
                }
                wake_of(only(&groups), 2) == Wake::Awake
            })
        };

        assert_eq!(wake_merge(0.0), Some(6));
        assert_eq!(wake_merge(0.99), Some(30));
    }

    fn graded(raw: &[(u16, Grade)]) -> Vec<(MemberId, Grade)> {
        raw.iter()
            .map(|&(id, grade)| (MemberId(id), grade))
            .collect()
    }

    /// The only group of a `Groups` made from `raw`.
    fn made_of(raw: &[(u16, Grade)]) -> (Groups, GroupId) {
        let mut groups = Groups::default();
        let id = groups.add(graded(raw));
        (groups, id)
    }

    fn leader_of(raw: &[(u16, Grade)]) -> MemberId {
        let (groups, id) = made_of(raw);
        groups.get(id).expect("the group").leader()
    }

    #[test]
    fn the_highest_grade_leads_ties_to_the_lower_member() {
        use Grade::{Experienced, Novice, Professional, Veteran};

        let veteran_among_novices = leader_of(&[(1, Novice), (2, Veteran), (3, Novice)]);
        let two_veterans = leader_of(&[(4, Experienced), (5, Veteran), (6, Veteran)]);
        let veteran_last = leader_of(&[(1, Veteran), (2, Veteran), (3, Professional)]);
        let all_equal = leader_of(&[(7, Novice), (8, Novice), (9, Novice)]);
        let alone = leader_of(&[(3, Novice)]);

        assert_eq!(veteran_among_novices, MemberId(2));
        assert_eq!(two_veterans, MemberId(5), "the lower id of two veterans");
        assert_eq!(
            veteran_last,
            MemberId(3),
            "a later, higher grade still leads"
        );
        assert_eq!(all_equal, MemberId(7));
        assert_eq!(alone, MemberId(3), "a group of one leads itself");
    }

    #[test]
    #[should_panic(expected = "a group needs at least one member")]
    fn a_group_of_no_member_is_refused() {
        let mut groups = Groups::default();

        groups.add(Vec::new());
    }

    #[test]
    fn the_leader_is_alive_until_it_leaves_the_group() {
        use Grade::{Novice, Veteran};
        let (mut groups, id) = made_of(&[(1, Novice), (2, Veteran), (3, Novice)]);
        let alive = |groups: &Groups| groups.get(id).expect("the group").leader_alive();

        let at_first = alive(&groups);
        groups.remove_member(MemberId(1));
        let after_a_novice = alive(&groups);
        groups.remove_member(MemberId(2));
        let after_the_leader = alive(&groups);

        assert!(at_first);
        assert!(after_a_novice);
        assert!(!after_the_leader);
    }

    #[test]
    fn the_leader_is_never_reassigned() {
        use Grade::{Experienced, Novice, Veteran};
        let (mut groups, id) = made_of(&[(1, Novice), (2, Veteran), (3, Experienced)]);
        let leader = |groups: &Groups| groups.get(id).expect("the group").leader();

        groups.remove_member(MemberId(1));
        let after_a_novice = leader(&groups);
        groups.remove_member(MemberId(2));
        let after_the_leader = leader(&groups);
        let still_leading = groups.get(id).expect("the group").leader_alive();
        merge_without_draws(&mut groups, &[], &tuning());
        groups.remove_member(MemberId(3));

        assert_eq!(after_a_novice, MemberId(2));
        assert_eq!(
            after_the_leader,
            MemberId(2),
            "no one takes over from the dead leader"
        );
        assert!(!still_leading);
        assert_eq!(leader(&groups), MemberId(2));
    }

    #[test]
    fn effective_grade_lifts_only_with_a_lift() {
        for grade in Grade::LADDER {
            assert_eq!(effective_grade(grade, None), grade, "{grade:?} alone");
            for leader in Grade::LADDER {
                assert_eq!(
                    effective_grade(grade, Some(leader)),
                    grade.lifted(leader),
                    "{grade:?} under {leader:?}"
                );
            }
        }
        assert_eq!(
            effective_grade(Grade::Novice, Some(Grade::Veteran)),
            Grade::Experienced
        );
        assert_eq!(
            effective_grade(Grade::Professional, Some(Grade::Professional)),
            Grade::Professional
        );
    }

    #[test]
    fn the_caller_is_the_leader_then_the_best_living_member() {
        use Grade::{Experienced, Novice, Veteran};
        let raw = [
            (1, Novice),
            (2, Veteran),
            (3, Experienced),
            (4, Experienced),
        ];
        let (mut groups, id) = made_of(&raw);
        let grade_of = |member: MemberId| {
            raw.iter()
                .find(|(id, _)| MemberId(*id) == member)
                .map(|&(_, grade)| grade)
                .expect("a member of the group")
        };
        let caller = |groups: &Groups| groups.get(id).expect("the group").caller(grade_of);

        let with_the_leader = caller(&groups);
        groups.remove_member(MemberId(2));
        let tied = caller(&groups);
        groups.remove_member(MemberId(3));
        let next = caller(&groups);
        groups.remove_member(MemberId(4));
        let last = caller(&groups);

        assert_eq!(with_the_leader, Some(MemberId(2)));
        assert_eq!(tied, Some(MemberId(3)), "ties go to the lower id");
        assert_eq!(next, Some(MemberId(4)));
        assert_eq!(last, Some(MemberId(1)));
    }

    #[test]
    fn the_caller_reads_the_given_grades_once_the_leader_is_gone_and_never_before() {
        use Grade::{Experienced, Novice, Professional, Veteran};
        let raw = [
            (1, Novice),
            (2, Veteran),
            (3, Experienced),
            (4, Experienced),
        ];
        let (mut groups, id) = made_of(&raw);
        let rates_member_one_highest = |member: MemberId| {
            if member == MemberId(1) {
                Professional
            } else {
                Novice
            }
        };

        let leader_alive = groups
            .get(id)
            .expect("the group")
            .caller(rates_member_one_highest);
        groups.remove_member(MemberId(2));
        let leader_gone = groups
            .get(id)
            .expect("the group")
            .caller(rates_member_one_highest);

        assert_eq!(
            leader_alive,
            Some(MemberId(2)),
            "a living leader calls whatever the others are rated"
        );
        assert_eq!(
            leader_gone,
            Some(MemberId(1)),
            "the grades are read from grade_of, not kept from creation"
        );
    }

    #[test]
    fn an_empty_group_has_no_caller() {
        let (mut groups, id) = made_of(&[(1, Grade::Veteran), (2, Grade::Novice)]);
        groups.remove_member(MemberId(1));
        groups.remove_member(MemberId(2));

        let caller = groups
            .get(id)
            .expect("the group")
            .caller(|_| Grade::Veteran);

        assert_eq!(caller, None);
    }

    #[test]
    fn groups_are_empty_until_one_is_added() {
        let mut groups = Groups::default();
        let before = groups.is_empty();

        groups.add(members(&[1]));

        assert!(before);
        assert!(!groups.is_empty());
    }
}
