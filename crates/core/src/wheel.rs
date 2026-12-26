mod library;
mod moves;
mod saved;

use std::time::Duration;

pub use library::{LoadedWheels, SavedWheel, SavedWheels};
pub use moves::Direction;
pub use saved::{LoadError, Loaded};

use crate::celebration::{BigResult, Celebration, Preview, WinLook};
use crate::color::{Color, PALETTE, next_color};
use crate::effect::{EFFECT_DURATION, Effect};
use crate::geometry::{Slice, normalize, slice_at, slices};
use crate::item::{Font, Item, TextSize, clean_name};
use crate::spin::{SpinLook, SpinPlan, plan_spin};

/// Why an item was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddError {
    BlankName,
    Spinning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpinState {
    /// No result to show.
    Idle,
    Spinning,
    /// Stopped on [`SpinWheel::winner`].
    Finished,
}

/// What happens to the winning item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AfterWin {
    /// Wait for [`SpinWheel::keep_winner`] or [`SpinWheel::remove_winner`].
    /// Anything else that moves on keeps the item.
    #[default]
    Ask,
    Keep,
    /// Remove it when the big result closes, by itself after
    /// [`EFFECT_DURATION`] unless [`WinLook`] sets another time.
    Remove,
}

/// Where the winning item stands, once the spin has finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinnerStatus {
    Kept,
    Asking,
    /// Still on the wheel; removed when the delay ends.
    Removing,
    Removed,
}

/// Slices of equal weight differ in sweep by less, in degrees.
const SWEEP_ROUNDING: f64 = 1e-9;

#[derive(Clone, Debug)]
enum Phase {
    Idle,
    Spinning {
        plan: SpinPlan,
        started: Duration,
        seed: u64,
    },
    Finished {
        id: u64,
        /// The winner as it was last on the wheel.
        item: Item,
        status: WinnerStatus,
        /// No longer follows the setting.
        settled: bool,
        /// Start of the time until the big result closes by itself.
        since: Duration,
        /// That time, if set.
        closing: Option<Duration>,
    },
}

#[derive(Clone, Debug)]
struct Removal {
    id: u64,
    item: Item,
    after_win: bool,
}

/// What undo takes back.
#[derive(Clone, Debug)]
enum Step {
    Removal(Removal),
    /// With the name before.
    Rename {
        id: u64,
        name: String,
    },
    /// Changed places with each of these in turn.
    Move {
        id: u64,
        past: Vec<u64>,
    },
}

/// What redo does again.
#[derive(Clone, Debug)]
enum Undone {
    Removal {
        id: u64,
        after_win: bool,
    },
    /// With the name after.
    Rename {
        id: u64,
        name: String,
    },
    /// As [`Step::Move`].
    Move {
        id: u64,
        past: Vec<u64>,
    },
}

/// What [`SpinWheel::undo`] or [`SpinWheel::redo`] would do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change<'a> {
    /// Put the item back, or keep it if its removal is pending.
    Restore(&'a Item),
    Remove(&'a Item),
    Rename {
        from: &'a str,
        to: &'a str,
    },
    /// Put the item where it was before or after its moves.
    Move(&'a Item),
}

/// The wheel: its items, rotation, current spin and removed items.
///
/// Items cannot change during a spin. Adding or removing one by hand
/// afterwards clears the result: an open question keeps the winner, a pending
/// removal happens first. Undo, redo and reset leave the result in place.
///
/// At rest the pointer is always on the centre of a slice: on the winner while it
/// is on the wheel, otherwise on the item that was there before the change, or
/// on its nearest neighbour if it is gone.
///
/// Every change recolours as few items as needed to keep touching slices
/// distinguishable. Colours chosen by the user never change, so two of them
/// may match side by side.
///
/// Call [`update`](Self::update) when [`next_update`](Self::next_update) has
/// passed.
///
/// A win starts a celebration: the big result and an effect, as set by
/// [`WinLook`]. If the look says so, the big result closes by itself unless a
/// question is open. It never holds anything up. A new spin, an answer, adding or
/// removing an item by hand and [`dismiss`](Self::dismiss) end it. Undo, redo
/// and reset do too, unless a question is open. Closing the big result with a
/// question open keeps the winner; with a removal pending it removes it.
#[derive(Clone, Debug)]
pub struct SpinWheel {
    items: Vec<Item>,
    /// Parallel to `items`.
    ids: Vec<u64>,
    next_id: u64,
    /// Ids of the items on the wheel and of the removed ones in `history`. Gives
    /// a restored item its place.
    order: Vec<u64>,
    /// Oldest first.
    history: Vec<Step>,
    /// Steps taken back by undo, oldest undo first.
    undone: Vec<Undone>,
    after_win: AfterWin,
    rotation: f64,
    phase: Phase,
    win_look: WinLook,
    spin_look: SpinLook,
    celebration: Option<Celebration>,
    /// Shown in place of the celebration while it runs.
    preview: Option<Celebration>,
    /// Name of the saved wheel that this one is a copy of.
    saved_as: Option<String>,
    /// Started empty, so it is a copy of none until it gets a name.
    started_new: bool,
}

impl Default for SpinWheel {
    fn default() -> Self {
        Self::with_items(Vec::new())
    }
}

impl SpinWheel {
    pub fn with_items(items: Vec<Item>) -> Self {
        let next_id = items.len() as u64;
        let mut wheel = Self {
            items,
            ids: (0..next_id).collect(),
            next_id,
            order: (0..next_id).collect(),
            history: Vec::new(),
            undone: Vec::new(),
            after_win: AfterWin::default(),
            rotation: 0.0,
            phase: Phase::Idle,
            win_look: WinLook::default(),
            spin_look: SpinLook::default(),
            celebration: None,
            preview: None,
            saved_as: None,
            started_new: false,
        };
        wheel.settle(None);
        wheel
    }

    /// Items with palette colours and weight 1. Blank names are skipped.
    pub fn with_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let mut wheel = Self::default();
        for name in names {
            let _ = wheel.add_item(name);
        }
        wheel
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Slices of the unrotated wheel. Items that cannot win have none.
    pub fn slices(&self) -> Vec<Slice> {
        slices(&self.items)
    }

    /// Appends an item. Whitespace runs in `name` collapse to one space.
    pub fn add_item(&mut self, name: &str) -> Result<(), AddError> {
        if !self.can_edit() {
            return Err(AddError::Spinning);
        }
        let Some(name) = clean_name(name) else {
            return Err(AddError::BlankName);
        };
        let under = self.under_pointer();
        self.finish_removal();
        self.undone.clear();
        let ring = self.ring();
        let neighbours: Vec<Color> = [ring.first(), ring.last()]
            .into_iter()
            .flatten()
            .map(|i| self.items[*i].color)
            .collect();
        let color = next_color(&self.colors(), &neighbours);
        self.items.push(Item::new(name, color));
        self.ids.push(self.next_id);
        self.order.push(self.next_id);
        self.next_id += 1;
        self.separate_colors();
        self.clear_result();
        self.settle(under);
        Ok(())
    }

    /// Removes an item by hand. `None` during a spin or when `index` is out of
    /// range.
    pub fn remove_item(&mut self, index: usize) -> Option<Item> {
        if !self.can_edit() {
            return None;
        }
        let id = *self.ids.get(index)?;
        let under = self.under_pointer();
        if self.removing() != Some(id) {
            self.finish_removal();
        }
        self.clear_result();
        let item = self.take(id, false);
        self.settle(under);
        item
    }

    fn clear_result(&mut self) {
        self.phase = Phase::Idle;
        self.end_celebration();
    }

    fn end_celebration(&mut self) {
        self.celebration = None;
        self.preview = None;
    }

    fn end_celebration_unless_asking(&mut self) {
        if self.winner_status() != Some(WinnerStatus::Asking) {
            self.end_celebration();
        }
    }

    /// Names the item for as long as the wheel exists, also after a removal
    /// and undo.
    pub fn item_id(&self, index: usize) -> Option<u64> {
        self.ids.get(index).copied()
    }

    /// `None` while the item is not on the wheel.
    pub fn item_index(&self, id: u64) -> Option<usize> {
        self.ids.iter().position(|i| *i == id)
    }

    /// Changes the name; the rest and the result stay. False during a spin, for
    /// a blank name or when the item is not on the wheel.
    pub fn rename_item(&mut self, id: u64, name: &str) -> bool {
        let (Some(index), Some(name)) = (self.editable(id), clean_name(name)) else {
            return false;
        };
        if self.items[index].name != name {
            let before = std::mem::replace(&mut self.items[index].name, name);
            self.history.push(Step::Rename { id, name: before });
            self.undone.clear();
        }
        true
    }

    fn removals(&self) -> impl Iterator<Item = &Removal> {
        self.history.iter().filter_map(|step| match step {
            Step::Removal(removal) => Some(removal),
            Step::Rename { .. } | Step::Move { .. } => None,
        })
    }

    /// Gives an item a colour chosen by the user. Like all styling, it leaves
    /// the result alone. False during a spin or when the item is not on the
    /// wheel.
    pub fn set_item_color(&mut self, id: u64, color: Color) -> bool {
        let Some(index) = self.editable(id) else {
            return false;
        };
        self.items[index].color = color;
        self.items[index].color_chosen = true;
        self.separate_colors();
        true
    }

    /// `None` returns to the UI's own font. False like
    /// [`set_item_color`](Self::set_item_color).
    pub fn set_item_font(&mut self, id: u64, font: Option<Font>) -> bool {
        let Some(index) = self.editable(id) else {
            return false;
        };
        self.items[index].font = font;
        true
    }

    /// False like [`set_item_color`](Self::set_item_color).
    pub fn set_item_text_size(&mut self, id: u64, size: TextSize) -> bool {
        let Some(index) = self.editable(id) else {
            return false;
        };
        self.items[index].text_size = size;
        true
    }

    /// Back to an automatic colour, the UI's own font and the automatic text
    /// size. False like
    /// [`set_item_color`](Self::set_item_color).
    pub fn clear_item_style(&mut self, id: u64) -> bool {
        let Some(index) = self.editable(id) else {
            return false;
        };
        self.items[index].font = None;
        self.items[index].text_size = TextSize::default();
        if std::mem::take(&mut self.items[index].color_chosen) {
            let ring = self.ring();
            let n = ring.len();
            let mut avoid = Vec::new();
            if let Some(at) = ring.iter().position(|i| *i == index)
                && n > 1
            {
                avoid = [1, n - 1]
                    .map(|s| self.items[ring[(at + s) % n]].color)
                    .to_vec();
            }
            let mut used = self.colors();
            used.remove(index);
            self.items[index].color = next_color(&used, &avoid);
        }
        true
    }

    fn editable(&self, id: u64) -> Option<usize> {
        self.item_index(id).filter(|_| self.can_edit())
    }

    pub fn after_win(&self) -> AfterWin {
        self.after_win
    }

    /// Also applies to the winner shown, until it is settled by an answer, a
    /// removal, closing its big result, or an undo, redo or reset that finds it
    /// kept or about to be removed.
    /// Changing to [`AfterWin::Remove`] starts the full delay.
    pub fn set_after_win(&mut self, after_win: AfterWin, now: Duration) {
        if after_win == self.after_win {
            return;
        }
        self.after_win = after_win;
        if let Phase::Finished {
            status,
            settled: false,
            since,
            ..
        } = &mut self.phase
        {
            *status = after_win.into();
            *since = now;
        }
    }

    /// Answers the question with "keep". False when nothing was asked.
    pub fn keep_winner(&mut self) -> bool {
        self.answer(WinnerStatus::Kept).is_some()
    }

    /// Answers the question with "remove". False when nothing was asked.
    pub fn remove_winner(&mut self) -> bool {
        match self.answer(WinnerStatus::Removed) {
            Some(id) => self.take_and_settle(id),
            None => false,
        }
    }

    fn answer(&mut self, answer: WinnerStatus) -> Option<u64> {
        match &mut self.phase {
            Phase::Finished {
                id,
                status,
                settled,
                ..
            } if *status == WinnerStatus::Asking => {
                *status = answer;
                *settled = true;
                let id = *id;
                self.end_celebration();
                Some(id)
            }
            _ => None,
        }
    }

    /// Also set during a spin, when undo is not possible.
    pub fn undo_change(&self) -> Option<Change<'_>> {
        if self.removing().is_some() {
            return self.winner().map(Change::Restore);
        }
        match self.history.last()? {
            Step::Removal(removal) => Some(Change::Restore(&removal.item)),
            Step::Rename { id, name } => self.renaming(*id, name),
            Step::Move { id, .. } => self.moving(*id),
        }
    }

    fn renaming<'a>(&'a self, id: u64, to: &'a str) -> Option<Change<'a>> {
        let from = &self.items[self.item_index(id)?].name;
        Some(Change::Rename { from, to })
    }

    fn moving(&self, id: u64) -> Option<Change<'_>> {
        self.item_index(id).map(|i| Change::Move(&self.items[i]))
    }

    pub fn can_undo(&self) -> bool {
        self.can_edit() && self.undo_change().is_some()
    }

    /// Cancels a pending removal, otherwise takes back the last removal,
    /// changed name or moves of one item. A removed item returns to its place. Returns the item.
    pub fn undo(&mut self) -> Option<Item> {
        if !self.can_undo() {
            return None;
        }
        if let Some(id) = self.removing() {
            self.undone.push(Undone::Removal {
                id,
                after_win: true,
            });
            self.settle_kept();
            self.end_celebration();
            return self.winner().cloned();
        }
        let id = match self.history.pop()? {
            Step::Rename { id, name } => {
                let name = self.swap_name(id, name)?;
                self.undone.push(Undone::Rename { id, name });
                id
            }
            Step::Move { id, past } => {
                self.undo_move(id, past);
                id
            }
            Step::Removal(removal) => {
                self.settle_kept();
                self.end_celebration_unless_asking();
                let id = removal.id;
                self.undone.push(Undone::Removal {
                    id,
                    after_win: removal.after_win,
                });
                let under = self.under_pointer();
                self.restore(removal);
                self.settle(under);
                id
            }
        };
        self.item_index(id).map(|i| self.items[i].clone())
    }

    /// Returns the old name.
    fn swap_name(&mut self, id: u64, name: String) -> Option<String> {
        let index = self.item_index(id)?;
        Some(std::mem::replace(&mut self.items[index].name, name))
    }

    /// Also set during a spin, when redo is not possible.
    pub fn redo_change(&self) -> Option<Change<'_>> {
        match self.undone.last()? {
            Undone::Removal { id, .. } => {
                let index = self.item_index(*id)?;
                Some(Change::Remove(&self.items[index]))
            }
            Undone::Rename { id, name } => self.renaming(*id, name),
            Undone::Move { id, .. } => self.moving(*id),
        }
    }

    pub fn can_redo(&self) -> bool {
        self.can_edit() && self.redo_change().is_some()
    }

    /// Does again what the last undo took back. Returns the item. Before a
    /// removal, a pending one of another item happens first. A new removal, name
    /// or move, an added item and a reset leave nothing to redo.
    pub fn redo(&mut self) -> Option<Item> {
        if !self.can_redo() {
            return None;
        }
        let (id, after_win) = match self.undone.pop()? {
            Undone::Removal { id, after_win } => (id, after_win),
            Undone::Rename { id, name } => {
                let name = self.swap_name(id, name)?;
                self.history.push(Step::Rename { id, name });
                return self.item_index(id).map(|i| self.items[i].clone());
            }
            Undone::Move { id, past } => {
                self.redo_move(id, past);
                return self.item_index(id).map(|i| self.items[i].clone());
            }
        };
        let under = self.under_pointer();
        if self.removing() != Some(id) {
            self.finish_removal();
        }
        if let Phase::Finished {
            id: winner,
            status,
            settled,
            ..
        } = &mut self.phase
            && *winner == id
        {
            *status = WinnerStatus::Removed;
            *settled = true;
        }
        self.settle_kept();
        self.end_celebration_unless_asking();
        let item = self.detach(id, after_win);
        self.settle(under);
        item
    }

    pub fn can_reset(&self) -> bool {
        self.can_edit() && self.won_count() > 0
    }

    /// Number of items that [`reset`](Self::reset) keeps or puts back.
    pub fn won_count(&self) -> usize {
        let pending = usize::from(self.removing().is_some());
        pending + self.removals().filter(|r| r.after_win).count()
    }

    /// Puts back every item removed after a win and cancels a pending removal.
    /// Items removed by hand stay removed. False when there is nothing to do.
    pub fn reset(&mut self) -> bool {
        if !self.can_reset() {
            return false;
        }
        let under = self.under_pointer();
        self.undone.clear();
        self.settle_kept();
        self.end_celebration_unless_asking();
        let mut won = Vec::new();
        for step in std::mem::take(&mut self.history) {
            match step {
                Step::Removal(removal) if removal.after_win => won.push(removal),
                step => self.history.push(step),
            }
        }
        for removal in won.into_iter().rev() {
            self.restore(removal);
        }
        self.settle(under);
        true
    }

    /// Id of the winner while its automatic removal is pending.
    fn removing(&self) -> Option<u64> {
        match self.phase {
            Phase::Finished {
                id,
                status: WinnerStatus::Removing,
                ..
            } => Some(id),
            _ => None,
        }
    }

    /// Settles a kept winner, or one about to be removed, as kept.
    fn settle_kept(&mut self) {
        if let Phase::Finished {
            status, settled, ..
        } = &mut self.phase
            && matches!(status, WinnerStatus::Kept | WinnerStatus::Removing)
        {
            *status = WinnerStatus::Kept;
            *settled = true;
        }
    }

    /// The item that the pointer is on, unless the wheel is empty or spinning.
    pub(crate) fn under_pointer(&self) -> Option<u64> {
        if !self.can_edit() {
            return None;
        }
        let index = self.winner_index();
        let index = index.or_else(|| slice_at(&self.slices(), self.rotation))?;
        self.item_id(index)
    }

    /// Turns the wheel so that the pointer is on the centre of the winner, or
    /// else of the item that was `under` it. If that one is gone, the slice next
    /// to its place with the nearer centre comes there: of two alike the one that
    /// turns the wheel clockwise.
    fn settle(&mut self, under: Option<u64>) {
        let slices = self.slices();
        let (Some(first), Some(last)) = (slices.first(), slices.last()) else {
            return;
        };
        let id = |s: &Slice| self.ids[s.item];
        let wanted = self.winner_index().map(|i| self.ids[i]).or(under);
        let slice = match wanted {
            None => first,
            Some(wanted) => {
                let next = self.count_before(slices.iter().map(id), wanted);
                let before = next.checked_sub(1).map_or(last, |i| &slices[i]);
                let after = slices.get(next).unwrap_or(first);
                if id(after) == wanted || after.sweep < before.sweep - SWEEP_ROUNDING {
                    after
                } else {
                    before
                }
            }
        };
        self.rotation = normalize(-slice.mid());
    }

    /// Carries out a pending removal now. Returns false if there is none.
    fn finish_removal(&mut self) -> bool {
        let Some(removing) = self.removing() else {
            return false;
        };
        if let Phase::Finished {
            status, settled, ..
        } = &mut self.phase
        {
            *status = WinnerStatus::Removed;
            *settled = true;
        }
        self.close_big_result();
        self.take_and_settle(removing)
    }

    fn close_big_result(&mut self) {
        if let Some(celebration) = &mut self.celebration {
            celebration.close_big_result();
        }
    }

    fn take_and_settle(&mut self, id: u64) -> bool {
        let under = self.under_pointer();
        let item = self.take(id, true);
        self.settle(under);
        item.is_some()
    }

    /// A new removal.
    fn take(&mut self, id: u64, after_win: bool) -> Option<Item> {
        self.undone.clear();
        self.detach(id, after_win)
    }

    fn detach(&mut self, id: u64, after_win: bool) -> Option<Item> {
        let index = self.item_index(id)?;
        self.ids.remove(index);
        let item = self.items.remove(index);
        if let Phase::Finished {
            id: winner,
            item: shown,
            ..
        } = &mut self.phase
            && *winner == id
        {
            shown.clone_from(&item);
        }
        self.history.push(Step::Removal(Removal {
            id,
            item: item.clone(),
            after_win,
        }));
        self.separate_colors();
        Some(item)
    }

    /// The item keeps its colour and neighbours with the same one change,
    /// unless only the item's colour is automatic.
    fn restore(&mut self, removal: Removal) {
        let Removal { id, item, .. } = removal;
        let index = self.count_before(self.ids.iter().copied(), id);
        self.ids.insert(index, id);
        self.items.insert(index, item);
        self.recolor_around(index);
        self.separate_colors();
        if let Phase::Finished {
            id: winner, status, ..
        } = &mut self.phase
            && *winner == id
        {
            *status = WinnerStatus::Kept;
        }
    }

    /// Recolours automatic neighbours that have the colour of `index`.
    fn recolor_around(&mut self, index: usize) {
        let color = self.items[index].color;
        let ring = self.ring();
        let n = ring.len();
        let Some(at) = ring.iter().position(|i| *i == index) else {
            return;
        };
        if n < 2 {
            return;
        }
        for step in [1, n - 1] {
            let neighbour = ring[(at + step) % n];
            if self.items[neighbour].color == color && !self.items[neighbour].color_chosen {
                let beyond = self.items[ring[(at + 2 * step) % n]].color;
                self.items[neighbour].color = next_color(&self.colors(), &[color, beyond]);
            }
        }
    }

    fn colors(&self) -> Vec<Color> {
        self.items.iter().map(|i| i.color).collect()
    }

    /// Indices of the items that have a slice, in wheel order.
    fn ring(&self) -> Vec<usize> {
        self.slices().iter().map(|s| s.item).collect()
    }

    /// Recolours every second item of each run of equal neighbours, or the one
    /// before it if the user chose its colour.
    fn separate_colors(&mut self) {
        let ring = self.ring();
        let n = ring.len();
        if n < 2 {
            return;
        }
        let color = |items: &[Item], at: usize| items[ring[at % n]].color;
        // Start at a run boundary, so no run wraps past the end of the walk.
        let first = (0..n)
            .find(|i| color(&self.items, *i) != color(&self.items, i + n - 1))
            .unwrap_or(0);
        for at in first + 1..=first + n {
            if color(&self.items, at) != color(&self.items, at - 1) {
                continue;
            }
            let automatic = |at: &usize| !self.items[ring[at % n]].color_chosen;
            if let Some(change) = [at, at - 1].into_iter().find(automatic) {
                let avoid = [change + n - 1, change + 1].map(|at| color(&self.items, at));
                self.items[ring[change % n]].color = next_color(&self.colors(), &avoid);
            }
        }
    }

    pub fn can_edit(&self) -> bool {
        self.state() != SpinState::Spinning
    }

    /// False during a spin, and when no item could win once a pending removal
    /// is done.
    pub fn can_spin(&self) -> bool {
        let removing = self.removing();
        self.can_edit()
            && self
                .items
                .iter()
                .zip(&self.ids)
                .any(|(item, id)| item.effective_weight() > 0.0 && removing != Some(*id))
    }

    /// Starts a spin and returns its length, or `None` when
    /// [`can_spin`](Self::can_spin) is false. `seed` decides the outcome.
    /// A pending removal happens first; an open question keeps the winner.
    pub fn start_spin(&mut self, now: Duration, seed: u64) -> Option<Duration> {
        if !self.can_spin() {
            return None;
        }
        self.finish_removal();
        let plan = plan_spin(&self.items, self.rotation, self.spin_look, seed)?;
        self.phase = Phase::Spinning {
            plan,
            started: now,
            seed,
        };
        self.end_celebration();
        Some(plan.duration)
    }

    /// Time from `now` until [`update`](Self::update) has something to do.
    pub fn next_update(&self, now: Duration) -> Option<Duration> {
        let due = match self.phase {
            Phase::Spinning { plan, started, .. } => started + plan.duration,
            Phase::Finished {
                status,
                since,
                closing,
                ..
            } => {
                let big = self
                    .celebration
                    .as_ref()
                    .is_some_and(|c| c.has_big_result());
                let length = match status {
                    WinnerStatus::Removing => closing.unwrap_or(EFFECT_DURATION),
                    WinnerStatus::Kept if big => closing?,
                    _ => return None,
                };
                let due = since + length;
                let preview = self.preview.as_ref().and_then(|p| p.preview_end());
                preview.map_or(due, |end| due.max(end))
            }
            _ => return None,
        };
        Some(due.saturating_sub(now))
    }

    /// Ends the spin, or closes the big result and removes the winner, once its
    /// time has come. Does one step per call and returns true if it did.
    pub fn update(&mut self, now: Duration) -> bool {
        if self.next_update(now) != Some(Duration::ZERO) {
            return false;
        }
        if let Phase::Spinning { plan, seed, .. } = self.phase {
            self.rotation = normalize(plan.end);
            self.phase = Phase::Finished {
                id: self.ids[plan.winner],
                item: self.items[plan.winner].clone(),
                status: self.after_win.into(),
                settled: false,
                since: now,
                closing: self.win_look.closing(),
            };
            self.celebration = Some(Celebration::new(self.win_look, None, now, !seed));
            return true;
        }
        if self.finish_removal() {
            // It would strike the neighbour.
            let shown = [&mut self.celebration, &mut self.preview];
            for celebration in shown.into_iter().flatten() {
                celebration.stop_lightning(now);
            }
        } else {
            self.close_big_result();
            self.settle_kept();
        }
        true
    }

    pub fn spin_look(&self) -> SpinLook {
        self.spin_look
    }

    /// Applies from the next spin.
    pub fn set_spin_look(&mut self, look: SpinLook) {
        self.spin_look = look;
    }

    pub fn win_look(&self) -> WinLook {
        self.win_look
    }

    /// The effect is used from the next win or preview on. A new closing time
    /// also applies to the winner shown, in full from `now`.
    pub fn set_win_look(&mut self, win_look: WinLook, now: Duration) {
        let time = win_look.closing();
        if time != self.win_look.closing()
            && let Phase::Finished { since, closing, .. } = &mut self.phase
        {
            *closing = time;
            *since = now;
        }
        self.win_look = win_look;
    }

    /// Plays the current look without a spin, for a moment in place of what is
    /// showing. The result stays as it is; a pending removal waits for the big
    /// result of the preview to close. Shows the winner if there is one,
    /// otherwise the first item. False during a spin.
    pub fn preview_win(&mut self, now: Duration, seed: u64) -> bool {
        if !self.can_edit() {
            return false;
        }
        let preview = Preview {
            id: self.item_id(0),
            sample: Item::new("Winner", PALETTE[0]),
        };
        self.preview = Some(Celebration::new(self.win_look, Some(preview), now, seed));
        true
    }

    /// Closes the preview, or else the big result and effect. Closing a big
    /// result answers an open question with "keep" and carries out a pending
    /// removal. False when nothing was showing.
    pub fn dismiss(&mut self, now: Duration) -> bool {
        let showing = self.is_celebrating(now);
        if self.preview.take().is_some_and(|p| p.is_showing(now)) {
            // A removal may have been waiting for it.
            self.update(now);
            return true;
        }
        if self.celebration.take().is_some_and(|c| c.has_big_result()) {
            self.answer(WinnerStatus::Kept);
            self.finish_removal();
            self.settle_kept();
        }
        showing
    }

    pub fn is_celebrating(&self, now: Duration) -> bool {
        self.showing(now).is_some_and(|c| c.is_showing(now))
    }

    /// The preview while it runs, otherwise the win's celebration.
    fn showing(&self, now: Duration) -> Option<&Celebration> {
        let preview = self.preview.as_ref().filter(|p| p.is_showing(now));
        preview.or(self.celebration.as_ref())
    }

    pub fn big_result(&self, now: Duration) -> Option<BigResult<'_>> {
        let celebration = [&self.preview, &self.celebration]
            .into_iter()
            .flatten()
            .find(|c| c.shows_big_result(now))?;
        let preview = celebration.preview();
        let stand_in = || {
            let preview = preview?;
            let index = preview.id.and_then(|id| self.item_index(id));
            Some(index.map_or(&preview.sample, |i| &self.items[i]))
        };
        Some(BigResult {
            item: self.winner().or_else(stand_in)?,
            preview: preview.is_some(),
            scale: celebration.scale(now),
        })
    }

    /// The running effect and the time since it started.
    pub fn effect(&self, now: Duration) -> Option<(&Effect, Duration)> {
        let celebration = self.showing(now)?;
        Some((celebration.effect(now)?, celebration.elapsed(now)))
    }

    /// Whether the celebration needs a new frame all the time.
    pub fn is_animating(&self, now: Duration) -> bool {
        self.showing(now).is_some_and(|c| c.is_animating(now))
    }

    /// Time from `now` until the celebration stops moving or closes by itself.
    /// Needs no [`update`](Self::update).
    pub fn next_celebration_change(&self, now: Duration) -> Option<Duration> {
        [&self.celebration, &self.preview]
            .into_iter()
            .flatten()
            .filter_map(|c| c.next_change(now))
            .min()
    }

    /// Wheel rotation at `now`, in `0.0..360.0`.
    pub fn angle(&self, now: Duration) -> f64 {
        match self.phase {
            Phase::Spinning { plan, started, .. } => {
                normalize(plan.angle_at(now.saturating_sub(started)))
            }
            _ => self.rotation,
        }
    }

    pub fn state(&self) -> SpinState {
        match self.phase {
            Phase::Idle => SpinState::Idle,
            Phase::Spinning { .. } => SpinState::Spinning,
            Phase::Finished { .. } => SpinState::Finished,
        }
    }

    /// Index of the winning item, once finished and while it is on the wheel.
    pub fn winner_index(&self) -> Option<usize> {
        match self.phase {
            Phase::Finished { id, .. } => self.item_index(id),
            _ => None,
        }
    }

    /// The winning item, once finished, even if it has been removed.
    pub fn winner(&self) -> Option<&Item> {
        match &self.phase {
            Phase::Finished { item, .. } => {
                Some(self.winner_index().map_or(item, |i| &self.items[i]))
            }
            _ => None,
        }
    }

    pub fn winner_status(&self) -> Option<WinnerStatus> {
        match self.phase {
            Phase::Finished { status, .. } => Some(status),
            _ => None,
        }
    }
}

impl From<AfterWin> for WinnerStatus {
    /// Status right after a win.
    fn from(after_win: AfterWin) -> Self {
        match after_win {
            AfterWin::Ask => Self::Asking,
            AfterWin::Keep => Self::Kept,
            AfterWin::Remove => Self::Removing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::celebration::{CloseDelay, WinEffect};
    use crate::effect::{Amount, EffectKind, Stage};
    use crate::spin::SpinSeconds;

    const T0: Duration = Duration::from_secs(1000);

    #[test]
    fn spin_settings_apply_from_the_next_spin() {
        let mut w = SpinWheel::with_names(["a", "b", "c"]);
        let length = w.start_spin(T0, 1).unwrap();
        assert!(length.abs_diff(Duration::from_secs(5)) <= Duration::from_secs(1));
        let before = w.angle(T0 + length / 3);
        let look = SpinLook {
            seconds: SpinSeconds::new(12).unwrap(),
            ..SpinLook::default()
        };
        w.set_spin_look(look);
        assert_eq!((w.spin_look(), w.angle(T0 + length / 3)), (look, before));
        assert!(w.update(T0 + length));
        // The same seed adds or takes away the same time.
        let next = length + Duration::from_secs(7);
        assert_eq!(w.start_spin(T0 + length, 1), Some(next));
    }

    #[test]
    fn full_spin() {
        let mut w = SpinWheel::with_names(["a", "b", "c"]);
        assert_eq!(w.state(), SpinState::Idle);
        for seed in 0..50 {
            let before = w.angle(T0);
            let length = w.start_spin(T0, seed).unwrap();
            assert_eq!(w.state(), SpinState::Spinning);
            assert_eq!(w.winner_index(), None);
            assert_eq!(w.angle(T0), before);
            assert!(!w.update(T0 + length / 2));
            let last = w.angle(T0 + length);
            assert!(w.update(T0 + length));
            assert!(!w.update(T0 + length));
            assert_eq!(w.state(), SpinState::Finished);
            assert_eq!(w.angle(T0 + length * 9), last);
            assert_eq!(slice_at(&w.slices(), last), w.winner_index());
            assert_eq!(w.winner(), w.items().get(w.winner_index().unwrap()));
        }
    }

    #[test]
    fn spinning_blocks_spins_and_edits() {
        let mut w = SpinWheel::with_names(["a", "b"]);
        w.start_spin(T0, 1).unwrap();
        let half = T0 + Duration::from_secs(2);
        let angle = w.angle(half);
        assert!(!w.can_spin() && !w.can_edit());
        assert_eq!(w.start_spin(half, 2), None);
        assert_eq!(w.add_item("c"), Err(AddError::Spinning));
        assert_eq!(w.remove_item(0), None);
        assert_eq!(w.items().len(), 2);
        assert_eq!(w.angle(half), angle);
    }

    #[test]
    fn editing_clears_the_result_and_keeps_the_item_at_the_pointer() {
        for add in [true, false] {
            let mut w = SpinWheel::with_names(["a", "b"]);
            let length = w.start_spin(T0, 1).unwrap();
            w.update(T0 + length);
            let before = centred(&w, T0);
            assert_eq!(w.add_item(" "), Err(AddError::BlankName));
            assert_eq!(w.state(), SpinState::Finished);
            if add {
                w.add_item("c").unwrap();
            } else {
                w.remove_item(0).unwrap();
            }
            assert_eq!(w.state(), SpinState::Idle);
            assert_eq!(w.winner(), None);
            assert_pointer_stayed(&w, before, T0);
        }
    }

    #[test]
    fn add_and_remove() {
        let long = "x".repeat(10_000);
        let mut w = SpinWheel::with_names(["one", " ", "two", &long]);
        w.add_item("  ice \n cream ").unwrap();
        w.add_item("two").unwrap();
        let names: Vec<&str> = w.items().iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["one", "two", &long, "ice cream", "two"]);
        assert_eq!(w.remove_item(0).unwrap().name, "one");
        assert_eq!(w.remove_item(4), None);
        assert_eq!(w.items().len(), 4);
    }

    /// Only two chosen colours may match.
    fn assert_neighbours_differ(w: &SpinWheel) {
        let slices = w.slices();
        for (i, s) in slices.iter().enumerate() {
            let next = &slices[(i + 1) % slices.len()];
            let (a, b) = (&w.items()[s.item], &w.items()[next.item]);
            if s.item != next.item && !(a.color_chosen && b.color_chosen) {
                assert_ne!(a.color, b.color);
            }
        }
    }

    fn font(family: &str) -> Font {
        Font {
            family: family.into(),
            weight: Font::BOLD,
            italic: true,
        }
    }

    #[test]
    fn chosen_colour_recolours_automatic_neighbours_only() {
        for n in 2..16 {
            for at in 0..n {
                let mut w = SpinWheel::with_names(vec!["x"; n]);
                let before = w.items().to_vec();
                let next = (at + 1) % n;
                let color = before[next].color;
                assert!(w.set_item_color(w.item_id(at).unwrap(), color));
                assert!(w.items()[at].color == color && w.items()[at].color_chosen);
                assert_neighbours_differ(&w);
                assert_ne!(w.items()[next].color, color);
                let previous = (at + n - 1) % n;
                for (i, (now, old)) in w.items().iter().zip(&before).enumerate() {
                    if i != at && i != next && !(i == previous && old.color == color) {
                        assert_eq!(now, old);
                    }
                }
            }
        }
    }

    #[test]
    fn equal_chosen_neighbours_stay() {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        let red = Color::rgb(0xff0000);
        for id in 0..3 {
            assert!(w.set_item_color(id, red));
        }
        w.remove_item(3).unwrap();
        w.add_item("e").unwrap();
        w.remove_item(1).unwrap();
        w.undo().unwrap();
        assert!(w.items()[..3].iter().all(|i| i.color == red));
        assert_neighbours_differ(&w);
    }

    #[test]
    fn restored_automatic_item_gives_way_to_a_chosen_colour() {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        let removed = w.remove_item(1).unwrap();
        assert!(w.set_item_color(0, removed.color));
        assert!(w.set_item_color(2, removed.color));
        let restored = w.undo().unwrap();
        assert_eq!(restored, w.items()[1]);
        assert_ne!(restored.color, removed.color);
        assert_eq!(w.items()[0].color, removed.color);
        assert_eq!(w.items()[2].color, removed.color);
        assert_neighbours_differ(&w);
    }

    #[test]
    fn undo_and_reset_restore_the_style() {
        for by_hand in [true, false] {
            let mut w = wheel(AfterWin::Ask);
            for id in 0..4 {
                assert!(w.set_item_color(id, PALETTE[5]));
                assert!(w.set_item_font(id, Some(font("Arial"))));
                assert!(w.set_item_text_size(id, TextSize::MAX));
            }
            let before = w.items().to_vec();
            if by_hand {
                w.remove_item(2).unwrap();
                w.undo().unwrap();
            } else {
                win(&mut w, T0, 1);
                assert!(w.remove_winner() && w.reset());
            }
            assert_eq!(w.items(), before);
        }
    }

    #[test]
    fn clearing_the_style_returns_to_automatic() {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        let before = w.items().to_vec();
        assert!(w.clear_item_style(1));
        assert_eq!(w.items(), before);
        for id in [0, 1] {
            assert!(w.set_item_color(id, PALETTE[7]));
            assert!(w.set_item_font(id, Some(font("Arial"))));
            assert!(w.set_item_text_size(id, TextSize::MIN));
        }
        assert!(w.clear_item_style(1));
        let item = &w.items()[1];
        assert!(!item.color_chosen && item.font.is_none());
        assert_eq!(item.text_size, TextSize::default());
        assert_eq!(w.items()[0].text_size, TextSize::MIN);
        assert!(PALETTE.contains(&item.color));
        assert_neighbours_differ(&w);
        assert!(w.items()[0].color_chosen && w.items()[0].font.is_some());
    }

    #[test]
    fn styling_keeps_the_result_and_waits_for_the_spin() {
        let style = |w: &mut SpinWheel, id| {
            [
                w.set_item_color(id, PALETTE[3]),
                w.set_item_font(id, Some(font("Arial"))),
                w.set_item_text_size(id, TextSize::MAX),
                w.clear_item_style(id),
                w.set_item_color(id, PALETTE[4]),
            ]
        };
        for mode in [AfterWin::Ask, AfterWin::Keep, AfterWin::Remove] {
            let mut w = wheel(mode);
            let length = w.start_spin(T0, 1).unwrap();
            let before = w.items().to_vec();
            assert_eq!(style(&mut w, 0), [false; 5]);
            assert_eq!(w.items(), before);
            let end = T0 + length;
            w.update(end);
            let (status, angle) = (w.winner_status(), w.angle(end));
            let id = w.item_id(w.winner_index().unwrap()).unwrap();
            assert_eq!(style(&mut w, id), [true; 5]);
            assert_eq!((w.winner_status(), w.angle(end)), (status, angle));
            assert_eq!(w.big_result(end).unwrap().item.color, PALETTE[4]);
            assert_eq!(w.update(end + EFFECT_DURATION), mode == AfterWin::Remove);
            if mode == AfterWin::Remove {
                assert_eq!(w.item_index(id), None);
                assert_eq!(style(&mut w, id), [false; 5]);
                assert_eq!(w.winner().unwrap().color, PALETTE[4]);
            }
        }
    }

    #[test]
    fn edits_keep_neighbour_colours_apart() {
        let mut random = fastrand::Rng::with_seed(4);
        let mut recoloured = 0;
        for start in [0, 2, 3, 13, 14, 40] {
            let mut w = SpinWheel::with_names(vec!["x"; start]);
            assert_neighbours_differ(&w);
            for _ in 0..2000 {
                let mut expected = w.items().to_vec();
                if expected.is_empty() || (expected.len() < 45 && random.bool()) {
                    w.add_item("x").unwrap();
                    assert_eq!(w.items()[..expected.len()], expected);
                } else {
                    let n = expected.len();
                    let at = random.usize(..n);
                    let clash =
                        n > 2 && expected[(at + 1) % n].color == expected[(at + n - 1) % n].color;
                    w.remove_item(at).unwrap();
                    expected.remove(at);
                    let changed = w
                        .items()
                        .iter()
                        .zip(&expected)
                        .filter(|(a, b)| a != b)
                        .count();
                    assert_eq!(changed, usize::from(clash && n > 3));
                    recoloured += changed;
                }
                assert_neighbours_differ(&w);
            }
        }
        assert!(recoloured > 0);
    }

    #[test]
    fn edits_separate_runs_of_equal_colours() {
        for n in 2..9 {
            let mut items = crate::item::weighted(&vec![1.0; n + 1]);
            items[1].weight = 0.0;
            let mut w = SpinWheel::with_items(items.clone());
            w.remove_item(n).unwrap();
            assert_neighbours_differ(&w);
            let changed = w
                .items()
                .iter()
                .filter(|i| i.color != items[0].color)
                .count();
            let slices = n - 1;
            assert_eq!(changed, if slices < 2 { 0 } else { slices.div_ceil(2) });
        }
    }

    #[test]
    fn spin_lasts_seconds() {
        let mut w = SpinWheel::with_names(["a", "b"]);
        let length = w.start_spin(T0, 1).unwrap();
        assert!((3..=10).contains(&length.as_secs()), "{length:?}");
        assert!(!w.update(T0 + Duration::from_secs(2)));
        assert_eq!(w.state(), SpinState::Spinning);
    }

    #[test]
    fn name_validity_matches_add() {
        for name in ["", " ", "\t \n", "\u{3000}", "a", " a b "] {
            let added = SpinWheel::default().add_item(name).is_ok();
            assert_eq!(crate::is_valid_name(name), added, "{name:?}");
        }
    }

    #[test]
    fn empty_and_single_item() {
        let mut w = SpinWheel::default();
        assert!(!w.can_spin());
        assert_eq!(w.start_spin(T0, 1), None);
        w.add_item("only").unwrap();
        assert!(w.can_spin());
        let length = w.start_spin(T0, 1).unwrap();
        w.update(T0 + length);
        assert_eq!(w.winner().unwrap().name, "only");
        w.remove_item(0).unwrap();
        assert!(!w.can_spin());
    }

    #[test]
    fn items_without_weight_cannot_spin() {
        let mut w = SpinWheel::with_items(crate::item::weighted(&[0.0, f64::NAN]));
        assert!(!w.can_spin());
        assert_eq!(w.start_spin(T0, 1), None);
        assert_eq!(w.state(), SpinState::Idle);
    }

    #[test]
    fn same_seed_same_spin() {
        let spin = || {
            let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
            let length = w.start_spin(T0, 77).unwrap();
            w.update(T0 + length);
            (w.winner_index(), w.angle(T0))
        };
        assert_eq!(spin(), spin());
    }

    fn names(w: &SpinWheel) -> Vec<&str> {
        w.items().iter().map(|i| i.name.as_str()).collect()
    }

    /// Spins and lands. Returns the winner's name and the landing time.
    fn win(w: &mut SpinWheel, now: Duration, seed: u64) -> (String, Duration) {
        let end = now + w.start_spin(now, seed).unwrap();
        assert!(w.update(end));
        (w.winner().unwrap().name.clone(), end)
    }

    fn wheel(mode: AfterWin) -> SpinWheel {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        w.set_after_win(mode, T0);
        w
    }

    fn closing(after: u8) -> WinLook {
        WinLook {
            closes_by_itself: true,
            closes_after: CloseDelay::new(after).unwrap(),
            ..WinLook::default()
        }
    }

    /// Until the big result closes by itself in the "Remove" mode.
    const REMOVAL_DELAY: Duration = EFFECT_DURATION;
    const TICK: Duration = Duration::from_nanos(1);

    #[test]
    fn ask_waits_for_the_answer() {
        assert_eq!(SpinWheel::default().after_win(), AfterWin::Ask);
        let mut w = wheel(AfterWin::Ask);
        assert!(!w.keep_winner() && !w.remove_winner());
        let (_, end) = win(&mut w, T0, 1);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Asking));
        assert_eq!(w.next_update(end), None);
        assert!(!w.update(end + Duration::from_secs(3600)));
        assert!(w.keep_winner());
        assert_eq!(w.winner_status(), Some(WinnerStatus::Kept));
        assert!(!w.keep_winner() && !w.remove_winner());
        assert_eq!(w.items().len(), 4);

        let (name, end) = win(&mut w, end, 2);
        assert!(w.remove_winner());
        assert!(!w.remove_winner() && !w.keep_winner());
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removed));
        assert_eq!(w.winner().unwrap().name, name);
        assert_eq!(w.winner_index(), None);
        assert!(!names(&w).contains(&name.as_str()));

        win(&mut w, end, 3);
        assert!(w.start_spin(end, 4).is_some());
        assert_eq!(w.items().len(), 3);
    }

    #[test]
    fn keep_changes_nothing() {
        let mut w = wheel(AfterWin::Keep);
        let before = w.items().to_vec();
        let (_, end) = win(&mut w, T0, 1);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Kept));
        assert!(!w.update(end + REMOVAL_DELAY * 2));
        assert!(!w.keep_winner() && !w.remove_winner());
        assert!(!w.can_undo() && !w.can_reset());
        assert_eq!(w.items(), before);
    }

    #[test]
    fn remove_happens_exactly_after_the_delay() {
        let mut w = wheel(AfterWin::Remove);
        let (name, end) = win(&mut w, T0, 1);
        let angle = w.angle(end);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removing));
        assert_eq!(w.next_update(end), Some(REMOVAL_DELAY));
        assert!(!w.update(end + REMOVAL_DELAY - TICK));
        assert_eq!(slice_at(&w.slices(), angle), w.winner_index());
        assert!(w.update(end + REMOVAL_DELAY));
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removed));
        assert_eq!(w.winner_index(), None);
        assert_eq!(w.winner().unwrap().name, name);
        assert_eq!(w.items().len(), 3);
        assert_eq!(w.next_update(end + REMOVAL_DELAY), None);
        assert!(!w.update(end + REMOVAL_DELAY * 2));
    }

    #[test]
    fn late_landing_still_shows_the_winner_for_the_whole_delay() {
        let mut w = wheel(AfterWin::Remove);
        let length = w.start_spin(T0, 1).unwrap();
        let late = T0 + length + REMOVAL_DELAY * 5;
        assert!(w.update(late));
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removing));
        assert_eq!(w.next_update(late), Some(REMOVAL_DELAY));
    }

    #[test]
    fn spinning_during_the_delay_removes_first() {
        for seed in 0..50 {
            let mut w = wheel(AfterWin::Remove);
            let (name, end) = win(&mut w, T0, seed);
            let (second, _) = win(&mut w, end + TICK, seed + 1);
            assert_ne!(name, second);
            assert_eq!(w.items().len(), 3);
            assert!(!names(&w).contains(&name.as_str()));
        }
    }

    #[test]
    fn last_item_can_be_removed_and_restored() {
        let mut w = SpinWheel::with_names(["only"]);
        w.set_after_win(AfterWin::Remove, T0);
        let (_, end) = win(&mut w, T0, 1);
        assert!(!w.can_spin());
        assert_eq!(w.start_spin(end, 2), None);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removing));
        assert!(w.update(end + EFFECT_DURATION));
        assert!(w.items().is_empty() && !w.can_spin());
        assert_eq!(w.winner().unwrap().name, "only");
        assert_eq!(w.undo().unwrap().name, "only");
        assert!(w.can_spin());
    }

    #[test]
    fn changing_the_setting_while_pending() {
        use WinnerStatus::*;
        for (from, to, expected) in [
            (AfterWin::Ask, AfterWin::Keep, Kept),
            (AfterWin::Ask, AfterWin::Remove, Removing),
            (AfterWin::Remove, AfterWin::Keep, Kept),
            (AfterWin::Remove, AfterWin::Ask, Asking),
        ] {
            let mut w = wheel(from);
            let (_, end) = win(&mut w, T0, 1);
            let changed = end + REMOVAL_DELAY / 2;
            w.set_after_win(to, changed);
            assert_eq!(w.winner_status(), Some(expected), "{from:?} to {to:?}");
            assert!(!w.update(changed + REMOVAL_DELAY - TICK));
            assert_eq!(w.update(changed + REMOVAL_DELAY), expected == Removing);
            assert_eq!(w.items().len(), if expected == Removing { 3 } else { 4 });
        }
    }

    #[test]
    fn changing_the_setting_otherwise() {
        // Same value: the delay keeps running.
        let mut w = wheel(AfterWin::Remove);
        let (_, end) = win(&mut w, T0, 1);
        w.set_after_win(AfterWin::Remove, end + REMOVAL_DELAY / 2);
        assert_eq!(w.next_update(end), Some(REMOVAL_DELAY));

        // Settled results stay.
        w.undo().unwrap();
        w.set_after_win(AfterWin::Ask, end);
        w.set_after_win(AfterWin::Remove, end);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Kept));
        let mut w = wheel(AfterWin::Ask);
        win(&mut w, T0, 1);
        w.remove_winner();
        w.set_after_win(AfterWin::Keep, end);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removed));

        // During a spin: applies when it lands.
        let mut w = wheel(AfterWin::Keep);
        let length = w.start_spin(T0, 1).unwrap();
        w.set_after_win(AfterWin::Remove, T0 + length / 2);
        assert_eq!(w.state(), SpinState::Spinning);
        w.update(T0 + length);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removing));
    }

    #[test]
    fn undo_restores_every_field_and_place_newest_first() {
        let mut items = crate::item::weighted(&[1.0, 2.5, 0.0, 4.0, 5.0]);
        for (i, item) in items.iter_mut().enumerate() {
            item.name = format!("i{i}");
            item.color = Color::rgb(0x111111 * (i as u32 + 1));
        }
        items[3].enabled = false;
        for order in [[0, 0, 0, 0, 0], [4, 3, 2, 1, 0], [2, 0, 2, 1, 0]] {
            let mut w = SpinWheel::with_items(items.clone());
            let mut history = Vec::new();
            for index in order {
                history.push(w.items().to_vec());
                w.remove_item(index).unwrap();
            }
            for before in history.into_iter().rev() {
                let Change::Restore(item) = w.undo_change().unwrap() else {
                    unreachable!()
                };
                let item = item.clone();
                assert_eq!(w.undo(), Some(item));
                assert_eq!(w.items(), before);
            }
            assert_eq!(w.undo(), None);
            assert!(!w.can_undo());
        }
    }

    #[test]
    fn undo_places_an_item_in_a_changed_list() {
        let mut w = SpinWheel::with_names(["a", "b", "c", "d"]);
        w.remove_item(3).unwrap();
        w.remove_item(1).unwrap();
        w.add_item("e").unwrap();
        w.undo().unwrap();
        assert_eq!(names(&w), ["a", "b", "c", "e"]);
        w.undo().unwrap();
        assert_eq!(names(&w), ["a", "b", "c", "d", "e"]);
    }

    #[test]
    fn restored_item_keeps_its_colour() {
        let mut random = fastrand::Rng::with_seed(8);
        let mut neighbour_changed = false;
        for n in [2, 3, 4, 13, 14, 30] {
            let mut w = SpinWheel::with_names(vec!["x"; n]);
            for _ in 0..500 {
                let index = random.usize(..w.items().len());
                let removed = w.remove_item(index).unwrap();
                for _ in 0..random.usize(..3) {
                    w.add_item("x").unwrap();
                }
                let before = w.items().to_vec();
                assert_eq!(w.undo().unwrap(), removed);
                assert_eq!(w.items()[index], removed);
                assert_neighbours_differ(&w);
                let mut others = w.items().to_vec();
                others.remove(index);
                neighbour_changed |= others != before;
                while w.items().len() > n {
                    w.remove_item(w.items().len() - 1).unwrap();
                }
            }
        }
        assert!(neighbour_changed);
    }

    #[test]
    fn redo_removes_again_newest_undo_first() {
        let mut w = wheel(AfterWin::Ask);
        assert!(!w.can_redo() && w.redo().is_none());
        for index in [2, 0, 1] {
            w.remove_item(index).unwrap();
        }
        let history = |w: &mut SpinWheel, step: fn(&mut SpinWheel) -> Option<Item>| {
            let mut out = Vec::new();
            while let Some(item) = step(w) {
                out.push(item.name);
            }
            out
        };
        for _ in 0..3 {
            assert_eq!(history(&mut w, SpinWheel::undo), ["d", "a", "c"]);
            assert_eq!(names(&w), ["a", "b", "c", "d"]);
            assert_eq!(w.redo_change(), Some(Change::Remove(&w.items()[2])));
            assert_eq!(history(&mut w, SpinWheel::redo), ["c", "a", "d"]);
            assert_eq!(names(&w), ["b"]);
        }
    }

    #[test]
    fn redo_keeps_the_kind_of_removal() {
        for by_hand in [true, false] {
            let mut w = wheel(AfterWin::Ask);
            win(&mut w, T0, 1);
            if by_hand {
                w.remove_item(1).unwrap();
            } else {
                assert!(w.remove_winner());
            }
            w.undo().unwrap();
            w.redo().unwrap();
            assert_eq!(w.items().len(), 3);
            assert_eq!(w.can_reset(), !by_hand);
            assert_eq!(w.reset(), !by_hand);
            assert_eq!(w.items().len(), if by_hand { 3 } else { 4 });
        }
    }

    #[test]
    fn redo_removes_a_winner_kept_by_undo() {
        let mut w = wheel(AfterWin::Remove);
        let (name, end) = win(&mut w, T0, 1);
        w.undo().unwrap();
        assert_eq!(w.redo().unwrap().name, name);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removed));
        assert_eq!(w.next_update(end), None);
        assert!(!w.is_celebrating(end));
        assert!(w.can_reset());
        assert_eq!(w.undo().unwrap().name, name);
        assert_eq!(w.items().len(), 4);
    }

    #[test]
    fn redo_leaves_an_open_question() {
        let mut w = wheel(AfterWin::Ask);
        w.remove_item(0).unwrap();
        let (name, end) = win(&mut w, T0, 1);
        w.undo().unwrap();
        assert_eq!(w.redo().unwrap().name, "a");
        assert_eq!(w.winner_status(), Some(WinnerStatus::Asking));
        assert_eq!(w.big_result(end).unwrap().item.name, name);
        assert_pointer_on_winner(&w, end);
    }

    #[test]
    fn new_changes_clear_redo() {
        type Change = fn(&mut SpinWheel, Duration);
        let changes: [(bool, Change); 7] = [
            (true, |w, _| assert!(w.remove_item(0).is_some())),
            (true, |w, _| w.add_item("e").unwrap()),
            (true, |w, _| assert!(w.reset())),
            (true, |w, _| assert!(w.remove_winner())),
            (true, |w, now| {
                w.set_after_win(AfterWin::Remove, now);
                assert!(w.update(now + REMOVAL_DELAY));
            }),
            (false, |w, _| assert!(w.keep_winner())),
            (false, |w, _| assert!(w.set_item_color(1, PALETTE[8]))),
        ];
        for (i, (clears, change)) in changes.into_iter().enumerate() {
            let mut w = wheel(AfterWin::Ask);
            win(&mut w, T0, 1);
            assert!(w.remove_winner());
            w.remove_item(0).unwrap();
            let (_, end) = win(&mut w, T0, 2);
            w.undo().unwrap();
            assert!(w.can_redo());
            change(&mut w, end);
            assert_eq!(w.can_redo(), !clears, "case {i}");
        }
        let mut w = wheel(AfterWin::Keep);
        w.remove_item(0).unwrap();
        w.undo().unwrap();
        let length = w.start_spin(T0, 1).unwrap();
        assert!(!w.can_redo() && w.redo().is_none());
        assert!(w.update(T0 + length));
        assert_eq!(w.redo().unwrap().name, "a");
    }

    #[test]
    fn undo_during_the_delay_cancels_the_removal() {
        let mut w = wheel(AfterWin::Remove);
        w.remove_item(0).unwrap();
        let before = w.items().to_vec();
        let (name, end) = win(&mut w, T0, 1);
        assert!(matches!(w.undo_change(), Some(Change::Restore(i)) if i.name == name));
        assert_eq!(w.undo().unwrap().name, name);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Kept));
        assert!(!w.update(end + REMOVAL_DELAY));
        assert_eq!(w.items(), before);
        assert_eq!(w.undo().unwrap().name, "a");
        assert_eq!(w.undo(), None);
    }

    #[test]
    fn undo_of_the_shown_winner_marks_it_kept() {
        let mut w = wheel(AfterWin::Ask);
        let (name, end) = win(&mut w, T0, 1);
        w.remove_winner();
        assert_eq!(w.undo().unwrap().name, name);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Kept));
        assert_eq!(slice_at(&w.slices(), w.angle(end)), w.winner_index());

        // An older removal leaves the question open.
        w.remove_item(0).unwrap();
        win(&mut w, end, 2);
        w.undo().unwrap();
        assert_eq!(w.winner_status(), Some(WinnerStatus::Asking));
    }

    #[test]
    fn no_undo_or_reset_during_a_spin() {
        let mut w = wheel(AfterWin::Ask);
        let (name, end) = win(&mut w, T0, 1);
        w.remove_winner();
        w.start_spin(end, 1).unwrap();
        assert!(!w.can_undo() && !w.can_reset());
        assert_eq!(w.undo(), None);
        assert!(!w.reset());
        assert!(matches!(w.undo_change(), Some(Change::Restore(i)) if i.name == name));
        assert_eq!(w.items().len(), 3);
    }

    #[test]
    fn reset_restores_wins_only() {
        let mut w = wheel(AfterWin::Remove);
        assert!(!w.can_reset() && !w.reset());
        w.add_item("e").unwrap();
        let mut now = T0;
        for seed in 0..2 {
            now = win(&mut w, now, seed).1 + REMOVAL_DELAY;
            assert!(w.update(now));
        }
        let by_hand = w.remove_item(1).unwrap().name;
        w.add_item("f").unwrap();
        let mut expected = vec!["a", "b", "c", "d", "e", "f"];
        expected.retain(|n| *n != by_hand);
        assert!(w.reset());
        assert_eq!(names(&w), expected);
        assert!(!w.can_reset() && !w.reset());
        assert_eq!(w.undo().unwrap().name, by_hand);
        assert_eq!(names(&w), ["a", "b", "c", "d", "e", "f"]);
        assert_eq!(w.undo(), None);
    }

    #[test]
    fn reset_during_the_delay_cancels_the_removal() {
        let mut w = wheel(AfterWin::Remove);
        let end = win(&mut w, T0, 1).1 + REMOVAL_DELAY;
        w.update(end);
        let (_, end) = win(&mut w, end, 2);
        assert!(w.reset());
        assert_eq!(names(&w), ["a", "b", "c", "d"]);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Kept));
        assert!(!w.update(end + REMOVAL_DELAY));
        assert!(!w.can_undo() && !w.can_reset());
    }

    #[test]
    fn edits_during_the_delay() {
        // Another item: the pending removal happens first.
        for seed in 0..20 {
            let mut w = wheel(AfterWin::Remove);
            let (name, _) = win(&mut w, T0, seed);
            let other = usize::from(w.winner_index() == Some(0));
            let expected = w.items()[other].name.clone();
            assert_eq!(w.remove_item(other).unwrap().name, expected);
            assert_eq!(w.state(), SpinState::Idle);
            assert_eq!(w.items().len(), 2);
            assert!(w.reset());
            assert!(names(&w).contains(&name.as_str()));
            assert!(!names(&w).contains(&expected.as_str()));
        }

        // The winner itself: a removal by hand, once.
        let mut w = wheel(AfterWin::Remove);
        win(&mut w, T0, 1);
        w.remove_item(w.winner_index().unwrap()).unwrap();
        assert_eq!(w.items().len(), 3);
        assert!(!w.can_reset());
        assert!(w.undo().is_some());
        assert_eq!(w.undo(), None);

        // Adding: the removal happens first, a rejected name changes nothing.
        let mut w = wheel(AfterWin::Remove);
        let (name, _) = win(&mut w, T0, 1);
        assert_eq!(w.add_item(" "), Err(AddError::BlankName));
        assert_eq!(w.remove_item(9), None);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removing));
        w.add_item("e").unwrap();
        assert_eq!(w.items().len(), 4);
        assert!(!names(&w).contains(&name.as_str()));
    }

    #[test]
    fn win_starts_the_celebration() {
        let mut w = wheel(AfterWin::Keep);
        assert!(!w.is_celebrating(T0));
        let length = w.start_spin(T0, 1).unwrap();
        assert!(!w.is_celebrating(T0 + length));
        let end = T0 + length;
        assert!(w.update(end));
        let big = w.big_result(end).unwrap();
        assert_eq!((big.item, big.preview), (w.winner().unwrap(), false));
        assert!(w.effect(end).is_some() && w.is_animating(end));
        let later = end + EFFECT_DURATION;
        assert!(w.effect(later).is_none() && !w.is_animating(later));
        assert_eq!(w.next_celebration_change(later), None);
        assert!(w.big_result(later + REMOVAL_DELAY * 100).is_some());
        assert!(w.dismiss(later) && !w.dismiss(later));
        assert!(w.big_result(later).is_none());
        assert_eq!(w.state(), SpinState::Finished);
    }

    #[test]
    fn closing_the_big_result_keeps_the_item() {
        let mut w = wheel(AfterWin::Ask);
        let (_, end) = win(&mut w, T0, 1);
        assert!(w.dismiss(end));
        assert_eq!(w.winner_status(), Some(WinnerStatus::Kept));
        assert!(!w.remove_winner());
        w.set_after_win(AfterWin::Remove, end);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Kept));
    }

    #[test]
    fn a_preview_leaves_the_big_result_open() {
        let mut w = wheel(AfterWin::Ask);
        let (name, end) = win(&mut w, T0, 1);
        let later = end + EFFECT_DURATION / 2;
        for dismiss in [true, false] {
            assert!(w.preview_win(later, 1));
            assert!(w.big_result(later).unwrap().preview);
            let after = if dismiss {
                assert!(w.dismiss(later));
                later
            } else {
                let mut now = later;
                while let Some(wait) = w.next_celebration_change(now) {
                    now += wait;
                }
                assert_eq!(now, later + EFFECT_DURATION);
                now
            };
            let big = w.big_result(after).unwrap();
            assert_eq!((&big.item.name, big.preview), (&name, false));
            assert_eq!(w.winner_status(), Some(WinnerStatus::Asking));
        }
        assert!(w.remove_winner());
    }

    #[test]
    fn automatic_removal_waits_for_the_big_result() {
        let mut w = wheel(AfterWin::Remove);
        let (_, end) = win(&mut w, T0, 1);
        let closes = end + EFFECT_DURATION;
        assert_eq!(w.next_update(end), Some(EFFECT_DURATION));
        assert!(!w.update(closes - TICK));
        assert!(w.big_result(closes - TICK).is_some());
        assert!(w.update(closes));
        assert!(w.big_result(closes).is_none());
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removed));

        let (_, end) = win(&mut w, closes, 2);
        assert!(w.dismiss(end));
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removed));
        assert_eq!(w.items().len(), 2);
        assert_eq!(w.next_update(end), None);

        win(&mut w, end, 3);
        w.start_spin(end, 4).unwrap();
        assert_eq!(w.items().len(), 1);
    }

    #[test]
    fn changing_to_remove_gives_the_big_result_its_full_time() {
        let mut w = wheel(AfterWin::Keep);
        let (_, end) = win(&mut w, T0, 1);
        let later = end + EFFECT_DURATION * 5;
        w.set_after_win(AfterWin::Remove, later);
        assert_eq!(w.next_update(later), Some(EFFECT_DURATION));
    }

    #[test]
    fn a_closed_big_result_ignores_setting_changes() {
        for by_redo in [false, true] {
            for next in [AfterWin::Remove, AfterWin::Ask] {
                let mut w = wheel(AfterWin::Keep);
                w.remove_item(0).unwrap();
                w.undo().unwrap();
                let (_, end) = win(&mut w, T0, 1);
                if by_redo {
                    let winner = w.winner().unwrap().name.clone();
                    assert_ne!(w.redo().unwrap().name, winner);
                } else {
                    assert!(w.dismiss(end));
                }
                assert!(!w.is_celebrating(end));
                w.set_after_win(next, end);
                assert_eq!(w.winner_status(), Some(WinnerStatus::Kept));
                assert_eq!(w.next_update(end), None);
            }
        }
    }

    #[test]
    fn a_pending_removal_waits_for_the_preview() {
        for dismiss in [true, false] {
            let mut w = wheel(AfterWin::Remove);
            let (_, end) = win(&mut w, T0, 1);
            let started = end + REMOVAL_DELAY - TICK;
            assert!(w.preview_win(started, 1));
            let closes = started + EFFECT_DURATION;
            assert_eq!(w.next_update(started), Some(EFFECT_DURATION));
            assert!(!w.update(closes - TICK));
            assert!(w.big_result(closes - TICK).unwrap().preview);
            if dismiss {
                assert!(w.dismiss(closes - TICK));
            } else {
                assert!(w.update(closes));
            }
            assert_eq!(w.winner_status(), Some(WinnerStatus::Removed));
            assert!(w.big_result(closes).is_none());
        }
        // Dismissed early, the removal keeps its own time.
        let mut w = wheel(AfterWin::Remove);
        let (_, end) = win(&mut w, T0, 1);
        assert!(w.preview_win(end, 1) && w.dismiss(end));
        assert_eq!(w.next_update(end), Some(EFFECT_DURATION));
    }

    #[test]
    fn redo_finishes_the_pending_removal_of_another_winner() {
        let mut w = wheel(AfterWin::Remove);
        w.remove_item(0).unwrap();
        w.undo().unwrap();
        let (name, end) = win(&mut w, T0, 1);
        assert_ne!(name, "a");
        let winner = centred(&w, end);
        assert_eq!(w.redo().unwrap().name, "a");
        assert_eq!(w.winner_status(), Some(WinnerStatus::Removed));
        assert_eq!((w.next_update(end), w.items().len()), (None, 2));
        assert!(!w.is_celebrating(end));
        assert_pointer_stayed(&w, winner, end);
        assert_eq!(w.undo().unwrap().name, "a");
        assert_eq!(w.undo().unwrap().name, name);
        assert_eq!(w.items().len(), 4);
    }

    #[test]
    fn the_big_result_closes_by_itself_after_the_set_time() {
        for seconds in [1, 4, 10] {
            for mode in [AfterWin::Keep, AfterWin::Remove] {
                let mut w = wheel(mode);
                w.set_win_look(closing(seconds), T0);
                let (_, end) = win(&mut w, T0, 1);
                let length = Duration::from_secs(seconds.into());
                assert_eq!(w.next_update(end), Some(length));
                assert!(!w.update(end + length - TICK));
                assert!(w.big_result(end + length - TICK).is_some());
                assert!(w.update(end + length));
                assert!(w.big_result(end + length).is_none());
                // The effect plays on.
                let playing = length < EFFECT_DURATION;
                assert_eq!(w.effect(end + length).is_some(), playing);
                let (status, left) = match mode {
                    AfterWin::Remove => (WinnerStatus::Removed, 3),
                    _ => (WinnerStatus::Kept, 4),
                };
                assert_eq!(w.winner_status(), Some(status));
                assert_eq!(w.items().len(), left);
                assert_eq!(w.next_update(end + length), None);
                // Closed, so the setting no longer applies.
                w.set_after_win(AfterWin::Ask, end + length);
                assert_eq!(w.winner_status(), Some(status));
            }
        }
    }

    #[test]
    fn fireworks_play_on_after_the_removal() {
        let mut w = wheel(AfterWin::Remove);
        w.set_win_look(
            WinLook {
                effect: WinEffect::Fireworks,
                ..WinLook::default()
            },
            T0,
        );
        let (_, end) = win(&mut w, T0, 1);
        let removed = end + Duration::from_secs(4);
        assert_eq!(w.next_update(end), Some(removed - end));
        assert!(w.update(removed));
        assert_eq!(w.items().len(), 3);
        assert!(w.effect(removed).is_some() && w.is_celebrating(removed));
        let over = end + Duration::from_secs(6);
        assert!(w.effect(over - TICK).is_some() && w.effect(over).is_none());
        assert!(!w.is_celebrating(over));
        assert!(w.start_spin(removed, 2).is_some());
    }

    fn look(effect: WinEffect, seconds: u8, amount: u8) -> WinLook {
        WinLook {
            effect,
            amount: Amount::new(amount).unwrap(),
            ..closing(seconds)
        }
    }

    /// Whether lightning is seen, and how dark its shade is.
    fn lightning_at(w: &SpinWheel, now: Duration) -> (bool, f64) {
        let stage = Stage {
            aspect: 1.5,
            center: (0.75, 0.5),
            radius: 0.45,
        };
        let Some((effect, elapsed)) = w.effect(now) else {
            return (false, 0.0);
        };
        assert_eq!(effect.kind(), EffectKind::Lightning);
        let mut pixels = vec![0; 60 * 40 * 4];
        effect.draw_light(elapsed, stage, 60, &mut pixels);
        (pixels.iter().any(|p| *p > 0), effect.shade(elapsed))
    }

    /// The last item was removed at `now`, just after a frame with this shade.
    fn assert_lightning_ends(w: &SpinWheel, now: Duration, mut shade: f64) {
        for ms in 0..5000 {
            let (light, next) = lightning_at(w, now + Duration::from_millis(ms));
            assert!(!light, "{ms}");
            // Without a jump.
            assert!((0.0..0.01).contains(&(shade - next)), "{ms} {shade} {next}");
            shade = next;
        }
        assert_eq!(shade, 0.0);
        let rest = now + Duration::from_millis(300);
        assert!(!w.is_animating(rest) && !w.is_celebrating(rest));
        assert_eq!(w.next_celebration_change(rest), None);
        assert_eq!(w.next_update(rest), None);
    }

    #[test]
    fn lightning_ends_with_an_automatic_removal() {
        for effect in [WinEffect::Lightning, WinEffect::Random] {
            for seconds in 1..=4 {
                for amount in [1, 5, 10] {
                    let mut w = wheel(AfterWin::Remove);
                    w.set_win_look(look(effect, seconds, amount), T0);
                    let end = (0..)
                        .find_map(|seed| {
                            let mut next = w.clone();
                            let (_, end) = win(&mut next, T0, seed);
                            let kind = next.effect(end).unwrap().0.kind();
                            (kind == EffectKind::Lightning).then(|| {
                                w = next;
                                end
                            })
                        })
                        .unwrap();
                    assert!(lightning_at(&w, end + Duration::from_millis(400)).0);
                    let removed = end + Duration::from_secs(seconds.into());
                    let (_, shade) = lightning_at(&w, removed - TICK);
                    assert_eq!(shade > 0.4, seconds < 4);
                    assert!(!w.update(removed - TICK) && w.update(removed));
                    assert_eq!(w.items().len(), 3);
                    assert_lightning_ends(&w, removed, shade);
                }
            }
        }
    }

    #[test]
    fn lightning_of_a_preview_ends_with_the_automatic_removal() {
        for seconds in [1, 2] {
            for dismiss in [true, false] {
                let mut w = wheel(AfterWin::Remove);
                w.set_win_look(look(WinEffect::Lightning, seconds, 10), T0);
                let (_, end) = win(&mut w, T0, 1);
                let started = end + Duration::from_millis(500);
                assert!(w.preview_win(started, 1));
                let closes = started + Duration::from_secs(seconds.into());
                let (now, shade) = if dismiss {
                    // The lightning of the win is behind it.
                    let now = closes - TICK;
                    let mut behind = w.clone();
                    behind.preview = None;
                    let shade = lightning_at(&behind, now).1;
                    assert!(w.dismiss(now));
                    (now, shade)
                } else {
                    let shade = lightning_at(&w, closes - TICK).1;
                    assert!(w.update(closes));
                    (closes, shade)
                };
                assert_eq!(w.items().len(), 3);
                assert_lightning_ends(&w, now, shade);
            }
        }
    }

    #[test]
    fn lightning_ends_when_the_winner_is_removed_by_hand() {
        let removals: [fn(&mut SpinWheel, Duration); 2] = [
            |w, _| assert!(w.remove_winner()),
            |w, now| {
                assert!(w.remove_winner() && w.undo().is_some());
                assert!(w.preview_win(now, 1) && w.is_animating(now));
                assert!(w.redo().is_some());
            },
        ];
        for remove in removals {
            let mut w = wheel(AfterWin::Ask);
            w.set_win_look(look(WinEffect::Lightning, 1, 10), T0);
            let (_, end) = win(&mut w, T0, 1);
            let now = end + Duration::from_secs(1);
            assert!(!w.update(now) && w.is_animating(now));
            remove(&mut w, now);
            assert_eq!(w.items().len(), 3);
            assert_lightning_ends(&w, now, 0.0);
        }
    }

    #[test]
    fn lightning_plays_on_without_a_removal() {
        for preview in [false, true] {
            let mut w = wheel(AfterWin::Keep);
            w.set_win_look(look(WinEffect::Lightning, 1, 10), T0);
            let (_, end) = win(&mut w, T0, 1);
            if preview {
                assert!(w.dismiss(end) && w.preview_win(end, 1));
            } else {
                assert!(w.update(end + Duration::from_secs(1)));
            }
            assert!(lightning_at(&w, end + Duration::from_millis(2700)).0);
            assert!(w.is_animating(end + EFFECT_DURATION - TICK));
        }
    }

    #[test]
    fn other_effects_play_on_after_a_removal() {
        let effects = [
            (WinEffect::Confetti, 4),
            (WinEffect::Fireworks, 6),
            (WinEffect::Rays, 4),
        ];
        for (effect, length) in effects {
            for seconds in [1, 2] {
                let mut w = wheel(AfterWin::Remove);
                w.set_win_look(look(effect, seconds, 5), T0);
                let (_, end) = win(&mut w, T0, 1);
                assert!(w.update(end + Duration::from_secs(seconds.into())));
                assert_eq!(w.items().len(), 3);
                let over = end + Duration::from_secs(length);
                assert!(w.is_animating(over - TICK) && !w.is_animating(over));
            }
        }
    }

    #[test]
    fn a_new_closing_time_applies_to_the_winner_shown() {
        for mode in [AfterWin::Keep, AfterWin::Remove] {
            let mut w = wheel(mode);
            let (_, end) = win(&mut w, T0, 1);
            let left = if mode == AfterWin::Remove { 3 } else { 4 };
            let mut now = end;
            for (look, seconds) in [(closing(10), 10), (closing(2), 2), (closing(5), 5)] {
                now += Duration::from_secs(1);
                w.set_win_look(look, now);
                assert_eq!(w.next_update(now), Some(Duration::from_secs(seconds)));
            }
            // Other changes leave the time alone.
            let later = now + Duration::from_secs(2);
            w.set_win_look(
                WinLook {
                    effect: WinEffect::None,
                    ..closing(5)
                },
                later,
            );
            assert_eq!(w.next_update(later), Some(Duration::from_secs(3)));
            // Without a time: until dismissed, or the usual delay of a removal.
            w.set_win_look(WinLook::default(), later);
            let due = (mode == AfterWin::Remove).then_some(EFFECT_DURATION);
            assert_eq!(w.next_update(later), due);
            w.set_win_look(closing(1), later);
            let closes = later + Duration::from_secs(1);
            assert!(!w.update(closes - TICK) && w.big_result(closes - TICK).is_some());
            assert!(w.update(closes) && w.big_result(closes).is_none());
            assert_eq!(w.items().len(), left);
            // A closed winner stays closed.
            w.set_win_look(closing(3), closes);
            assert_eq!(w.next_update(closes), None);
            assert!(w.big_result(closes).is_none());
        }
        // For a question, once it no longer asks.
        let mut w = wheel(AfterWin::Ask);
        let (_, end) = win(&mut w, T0, 1);
        w.set_win_look(closing(3), end);
        assert_eq!(w.next_update(end), None);
        w.set_after_win(AfterWin::Keep, end);
        assert_eq!(w.next_update(end), Some(Duration::from_secs(3)));
    }

    #[test]
    fn a_question_never_closes_by_itself() {
        let mut w = wheel(AfterWin::Ask);
        w.set_win_look(closing(1), T0);
        let (_, end) = win(&mut w, T0, 1);
        assert_eq!(w.next_update(end), None);
        let later = end + Duration::from_secs(3600);
        assert!(!w.update(later) && w.big_result(later).is_some());
        // Without the question, the full time starts.
        w.set_after_win(AfterWin::Keep, later);
        assert_eq!(w.next_update(later), Some(Duration::from_secs(1)));
        assert!(w.update(later + Duration::from_secs(1)));
    }

    #[test]
    fn a_preview_shows_the_set_time() {
        for (look, seconds) in [(closing(1), 1), (closing(9), 9), (WinLook::default(), 4)] {
            let mut w = wheel(AfterWin::Keep);
            w.set_win_look(look, T0);
            assert!(w.preview_win(T0, 1));
            let end = T0 + Duration::from_secs(seconds);
            assert!(w.big_result(end - TICK).is_some() && w.big_result(end).is_none());
            // The result behind it waits.
            let (_, landed) = win(&mut w, end, 1);
            assert!(w.preview_win(landed, 1));
            assert!(!w.update(landed + Duration::from_secs(seconds) - TICK));
            assert!(w.big_result(landed).unwrap().preview);
        }
    }

    #[test]
    fn a_new_name_keeps_everything_else() {
        let mut w = wheel(AfterWin::Ask);
        let id = w.item_id(1).unwrap();
        assert!(w.set_item_color(id, PALETTE[7]) && w.set_item_font(id, Some(font("Arial"))));
        assert!(w.set_item_text_size(id, TextSize::MAX));
        w.items[1].weight = 2.5;
        let before = w.items().to_vec();
        for refused in ["", " \t\n"] {
            assert!(!w.rename_item(id, refused));
        }
        assert!(!w.rename_item(99, "x") && !w.can_undo());
        assert!(w.rename_item(id, " b ") && !w.can_undo());
        assert!(w.rename_item(id, " new\n  name "));
        let mut expected = before.clone();
        expected[1].name = "new name".into();
        assert_eq!(w.items(), expected);
        assert_eq!(w.item_id(1), Some(id));
        let (from, to) = ("new name", "b");
        assert_eq!(w.undo_change(), Some(Change::Rename { from, to }));
        assert_eq!(w.undo().unwrap().name, "b");
        assert_eq!(w.items(), before);
        assert_eq!(w.redo_change(), Some(Change::Rename { from: to, to: from }));
        assert_eq!(w.redo().unwrap().name, "new name");
        assert_eq!(w.items(), expected);

        let length = w.start_spin(T0, 1).unwrap();
        assert!(!w.rename_item(id, "x") && w.undo().is_none());
        assert!(w.update(T0 + length));
        assert_eq!(w.items(), expected);
    }

    #[test]
    fn names_and_removals_share_one_history() {
        let mut w = SpinWheel::with_names(["a", "b", "c"]);
        let mut history = vec![names(&w).join(" ")];
        let steps: [fn(&mut SpinWheel); 5] = [
            |w| assert!(w.rename_item(1, "x")),
            |w| assert!(w.remove_item(1).is_some()),
            |w| assert!(w.rename_item(2, "y")),
            |w| assert!(w.rename_item(2, "z")),
            |w| assert!(w.remove_item(0).is_some()),
        ];
        for step in steps {
            step(&mut w);
            history.push(names(&w).join(" "));
        }
        for _ in 0..2 {
            for before in history.iter().rev().skip(1) {
                assert!(w.undo().is_some());
                assert_eq!(&names(&w).join(" "), before);
            }
            assert!(!w.can_undo());
            for after in history.iter().skip(1) {
                assert!(w.redo().is_some());
                assert_eq!(&names(&w).join(" "), after);
            }
            assert!(!w.can_redo());
        }
        w.undo().unwrap();
        assert!(w.can_redo() && w.rename_item(2, "new"));
        assert!(!w.can_redo());
    }

    #[test]
    fn a_shown_winner_follows_its_name() {
        for mode in [AfterWin::Ask, AfterWin::Keep, AfterWin::Remove] {
            let mut w = wheel(mode);
            let (old, end) = win(&mut w, T0, 1);
            let id = w.item_id(w.winner_index().unwrap()).unwrap();
            let (status, angle) = (w.winner_status(), w.angle(end));
            assert!(w.rename_item(id, "new"));
            assert_eq!(w.big_result(end).unwrap().item.name, "new");
            assert_eq!((w.winner_status(), w.angle(end)), (status, angle));
            if mode == AfterWin::Remove {
                // The pending removal is the last step.
                assert!(w.update(end + REMOVAL_DELAY));
                assert_eq!(w.winner().unwrap().name, "new");
                assert_eq!(w.undo().unwrap().name, "new");
            }
            assert_eq!(w.undo().unwrap().name, old);
            assert_eq!(w.winner().unwrap().name, old);
        }
    }

    #[test]
    fn reset_keeps_changed_names() {
        let mut w = wheel(AfterWin::Ask);
        let (old, _) = win(&mut w, T0, 1);
        let id = w.item_id(w.winner_index().unwrap()).unwrap();
        assert!(w.rename_item(id, "new"));
        assert!(w.remove_winner() && w.reset());
        assert!(names(&w).contains(&"new"));
        assert_eq!(w.undo().unwrap().name, old);
    }

    #[test]
    fn moving_on_ends_the_celebration() {
        let moves: [fn(&mut SpinWheel, Duration); 5] = [
            |w, now| assert!(w.start_spin(now, 9).is_some()),
            |w, _| assert!(w.keep_winner()),
            |w, _| assert!(w.remove_winner()),
            |w, _| w.add_item("e").unwrap(),
            |w, _| assert!(w.remove_item(0).is_some()),
        ];
        for step in moves {
            let mut w = wheel(AfterWin::Ask);
            let (_, end) = win(&mut w, T0, 1);
            assert!(w.can_spin() && w.is_celebrating(end));
            step(&mut w, end);
            assert!(!w.is_celebrating(end) && !w.is_animating(end));
        }
    }

    #[test]
    fn look_applies_from_the_next_win_or_preview() {
        let mut w = wheel(AfterWin::Keep);
        let (_, end) = win(&mut w, T0, 1);
        let plain = WinLook {
            effect: WinEffect::None,
            ..WinLook::default()
        };
        w.set_win_look(plain, T0);
        assert!(w.effect(end).is_some());
        assert!(w.preview_win(end, 1));
        assert!(w.effect(end).is_none());
        let (_, end) = win(&mut w, end, 2);
        assert!(w.effect(end).is_none() && w.big_result(end).is_some());
    }

    #[test]
    fn preview_follows_the_item() {
        for spin in [false, true] {
            let mut w = wheel(AfterWin::Remove);
            let mut now = T0;
            if spin {
                now = win(&mut w, T0, 1).1;
            }
            assert!(w.preview_win(now, 1));
            let shown = |w: &SpinWheel| w.big_result(now).unwrap().item.clone();
            let index = w.winner_index().unwrap_or(0);
            let id = w.item_id(index).unwrap();
            assert!(w.set_item_color(id, PALETTE[9]));
            assert!(w.set_item_font(id, Some(font("Arial"))));
            assert_eq!(shown(&w), w.items()[index]);
            assert_eq!(shown(&w).color, PALETTE[9]);
            if spin {
                let styled = shown(&w);
                assert!(w.update(now + EFFECT_DURATION));
                assert_eq!(shown(&w), styled);
            }
        }
    }

    #[test]
    fn spins_give_different_effects() {
        let mut w = wheel(AfterWin::Keep);
        w.set_win_look(
            WinLook {
                effect: WinEffect::Random,
                ..WinLook::default()
            },
            T0,
        );
        let stage = crate::effect::Stage {
            aspect: 1.5,
            radius: 0.4,
            center: (0.75, 0.5),
        };
        let mut seen = [0; 4];
        let mut confetti = Vec::new();
        let mut now = T0;
        for seed in 0..90 {
            now = win(&mut w, now, seed).1;
            let (effect, _) = w.effect(now).unwrap();
            seen[effect.kind() as usize] += 1;
            if effect.kind() == crate::effect::EffectKind::Confetti {
                confetti.push(effect.particles(0, Duration::from_secs(2), stage));
            }
        }
        assert!(seen.iter().all(|n| *n > 10), "{seen:?}");
        assert!(confetti.windows(2).all(|f| f[0] != f[1]));
    }

    #[test]
    fn preview_changes_nothing_else() {
        let mut w = SpinWheel::default();
        assert!(w.preview_win(T0, 1));
        assert_eq!(w.big_result(T0).unwrap().item.name, "Winner");
        assert_eq!(w.state(), SpinState::Idle);

        let mut w = wheel(AfterWin::Ask);
        assert!(w.preview_win(T0, 1));
        assert_eq!(w.big_result(T0).unwrap().item.name, "a");
        let (name, end) = win(&mut w, T0, 1);
        let (items, angle) = (w.items().to_vec(), w.angle(end));
        assert!(w.preview_win(end, 2));
        let big = w.big_result(end).unwrap();
        assert!(big.preview && big.item.name == name);
        assert!(!w.big_result(end + EFFECT_DURATION).unwrap().preview);
        assert_eq!(w.winner_status(), Some(WinnerStatus::Asking));
        assert_eq!((w.items(), w.angle(end)), (&items[..], angle));

        w.start_spin(end, 3).unwrap();
        assert!(!w.preview_win(end, 4) && !w.is_celebrating(end));
    }

    /// The pointer is on the centre of the winner whenever that is on the wheel.
    /// The item whose centre is at the pointer, at rest.
    fn centred(w: &SpinWheel, now: Duration) -> Option<u64> {
        let slices = w.slices();
        let index = slice_at(&slices, w.angle(now))?;
        let slice = slices.iter().find(|s| s.item == index).unwrap();
        let off = (normalize(-w.angle(now)) - slice.mid() + 180.0).rem_euclid(360.0) - 180.0;
        assert!(off.abs() < 1e-9, "{off}");
        w.item_id(index)
    }

    fn assert_pointer_on_winner(w: &SpinWheel, now: Duration) {
        let on = centred(w, now);
        if let Some(winner) = w.winner_index() {
            assert_eq!(on, w.item_id(winner));
        }
    }

    /// After a change at rest: the pointer was on `before`.
    fn assert_pointer_stayed(w: &SpinWheel, before: Option<u64>, now: Duration) {
        let on = centred(w, now);
        if let Some(winner) = w.winner_index() {
            assert_eq!(on, w.item_id(winner));
            return;
        }
        let ids: Vec<u64> = w.ring().iter().map(|i| w.ids[*i]).collect();
        let (Some(before), false) = (before, ids.is_empty()) else {
            assert_eq!(on, ids.first().copied());
            return;
        };
        if ids.contains(&before) {
            assert_eq!(on, Some(before));
            return;
        }
        let next = ids.iter().position(|id| *id > before).unwrap_or(0);
        let last = (next + ids.len() - 1) % ids.len();
        let sweep = |at: usize| w.slices()[at].sweep;
        let near = if sweep(next) < sweep(last) - 1e-9 {
            next
        } else {
            last
        };
        assert_eq!(on, Some(ids[near]));
    }

    #[test]
    fn a_new_wheel_rests_on_an_item() {
        for count in 1..12 {
            let names = vec!["x"; count];
            let w = SpinWheel::with_names(names);
            assert_eq!(centred(&w, T0), Some(0));
            let w = SpinWheel::with_items(w.items().to_vec());
            assert_eq!(centred(&w, T0), Some(0));
            let loaded = SpinWheel::from_json(&w.to_json()).unwrap().wheel;
            assert_eq!(centred(&loaded, T0), Some(0));
        }
        let mut w = SpinWheel::default();
        assert_eq!((w.angle(T0), w.under_pointer()), (0.0, None));
        w.add_item("a").unwrap();
        w.remove_item(0).unwrap();
        assert_eq!(w.under_pointer(), None);
        w.undo().unwrap();
        assert_eq!(centred(&w, T0), Some(0));
    }

    #[test]
    fn a_removed_winner_leaves_the_pointer_on_a_neighbour() {
        for seed in 0..40 {
            for way in 0..4 {
                let mut w = wheel(if way == 0 {
                    AfterWin::Remove
                } else {
                    AfterWin::Ask
                });
                let (_, end) = win(&mut w, T0, seed);
                let winner = centred(&w, end).unwrap();
                match way {
                    0 => assert!(w.update(end + EFFECT_DURATION)),
                    1 => assert!(w.remove_winner()),
                    2 => {
                        w.remove_winner();
                        w.undo().unwrap();
                        assert_eq!(centred(&w, end), Some(winner));
                        w.redo().unwrap();
                    }
                    _ => assert!(w.remove_item(winner as usize).is_some()),
                }
                assert_eq!(centred(&w, end), Some((winner + 3) % 4));
                assert_pointer_stayed(&w, Some(winner), end);
                // It is no win.
                assert_eq!(w.winner_index(), None);
                let later = end + EFFECT_DURATION;
                assert!(w.big_result(later).is_none() && !w.is_celebrating(later));
                assert_ne!(w.state(), SpinState::Spinning);
            }
        }
    }

    #[test]
    fn the_nearer_centre_comes_to_the_pointer() {
        for (weights, wanted) in [
            ([1.0, 1.0, 2.0], 0),
            ([2.0, 1.0, 1.0], 2),
            ([1.001, 1.0, 1.0], 2),
            ([1.0; 3], 0),
        ] {
            let mut w = SpinWheel::with_items(crate::item::weighted(&weights));
            for seed in 0.. {
                win(&mut w, T0, seed);
                if w.winner_index() == Some(1) {
                    break;
                }
            }
            assert!(w.remove_winner());
            assert_eq!(centred(&w, T0), Some(wanted), "{weights:?}");
        }
    }

    #[test]
    fn between_alike_neighbours_the_wheel_turns_clockwise() {
        for weight in [1.0, 0.1, 3.7] {
            for count in 2..=60 {
                for removed in 0..count {
                    let items = crate::item::weighted(&vec![weight; count]);
                    let mut w = SpinWheel::with_items(items);
                    w.settle(Some(removed as u64));
                    assert_eq!(centred(&w, T0), Some(removed as u64));
                    w.remove_item(removed).unwrap();
                    let before = (removed + count - 1) % count;
                    let on = centred(&w, T0);
                    assert_eq!(on, Some(before as u64), "{weight} {count} {removed}");
                }
            }
        }
    }

    #[test]
    fn the_resting_place_does_not_change_who_wins() {
        for seed in 0..300 {
            let mut outcomes = Vec::new();
            for removed in 0..5 {
                let mut w = SpinWheel::with_names(["a", "b", "c", "d", "e"]);
                // Each time the pointer rests on another item.
                w.settle(Some(removed));
                assert_eq!(centred(&w, T0), Some(removed));
                let length = w.start_spin(T0, seed).unwrap();
                assert!(w.update(T0 + length));
                outcomes.push((length, w.winner_index()));
            }
            assert!(outcomes.iter().all(|o| *o == outcomes[0]), "{outcomes:?}");
        }
    }

    #[test]
    fn restoring_items_keeps_the_pointer_on_the_winner() {
        for seed in 0..1000 {
            for by_reset in [true, false] {
                let mut w = SpinWheel::with_names(["a", "b", "c", "d", "e", "f", "g", "h"]);
                w.set_after_win(AfterWin::Remove, T0);
                let mut now = T0;
                for i in 0..3 {
                    now = win(&mut w, now, seed + i).1 + EFFECT_DURATION;
                    assert!(w.update(now));
                }
                let (name, end) = win(&mut w, now, seed + 3);
                if by_reset {
                    assert!(w.reset());
                    assert_pointer_on_winner(&w, end);
                } else {
                    while w.undo().is_some() {
                        assert_pointer_on_winner(&w, end);
                    }
                }
                assert_eq!(w.items().len(), 8);
                assert_eq!(w.winner().unwrap().name, name);
                assert!(w.winner_index().is_some());
            }
        }
    }

    #[test]
    fn undo_and_redo_keep_the_winner_centred() {
        for left in 1..=4 {
            for seed in 0..50 {
                let mut w = SpinWheel::with_names(["a", "b", "c", "d", "e"]);
                for i in 0..5 - left {
                    w.remove_item((seed as usize + i) % w.items().len())
                        .unwrap();
                }
                let end = win(&mut w, T0, seed).1;
                assert_pointer_on_winner(&w, end);
                for _ in 0..2 {
                    while w.undo().is_some() {
                        assert!(w.winner_index().is_some());
                        assert_pointer_on_winner(&w, end);
                    }
                    assert_eq!(w.items().len(), 5);
                    while w.redo().is_some() {
                        assert!(w.winner_index().is_some());
                        assert_pointer_on_winner(&w, end);
                    }
                    assert_eq!(w.items().len(), left);
                }
            }
        }
    }

    #[test]
    fn unsettled_winner_follows_every_setting_change() {
        use AfterWin::*;
        let modes = [Ask, Keep, Remove];
        for first in modes {
            for second in modes {
                for third in modes {
                    let mut w = wheel(first);
                    let (_, mut now) = win(&mut w, T0, 1);
                    let mut current = first;
                    let mut since = now;
                    for next in [second, third] {
                        now += REMOVAL_DELAY / 3;
                        w.set_after_win(next, now);
                        if next != current {
                            since = now;
                        }
                        current = next;
                        assert_eq!(w.winner_status(), Some(next.into()));
                        assert_eq!(w.items().len(), 4);
                    }
                    let path = (first, second, third);
                    assert!(!w.update(since + REMOVAL_DELAY - TICK), "{path:?}");
                    let removed = w.update(since + REMOVAL_DELAY);
                    assert_eq!(removed, third == Remove, "{path:?}");
                    assert_eq!(w.keep_winner(), third == Ask, "{path:?}");
                }
            }
        }
    }

    #[test]
    fn settled_winner_ignores_setting_changes() {
        type Settle = fn(&mut SpinWheel);
        let settle: [(AfterWin, Settle); 5] = [
            (AfterWin::Ask, |w| assert!(w.keep_winner())),
            (AfterWin::Remove, |w| assert!(w.undo().is_some())),
            (AfterWin::Remove, |w| assert!(w.reset())),
            (AfterWin::Keep, |w| assert!(w.undo().is_some())),
            (AfterWin::Keep, |w| assert!(w.reset())),
        ];
        for (i, (mode, settle)) in settle.into_iter().enumerate() {
            let mut w = wheel(AfterWin::Ask);
            let (_, end) = win(&mut w, T0, 1);
            assert!(w.remove_winner());
            w.set_after_win(mode, end);
            let (_, end) = win(&mut w, end, 2);
            settle(&mut w);
            for next in [
                AfterWin::Ask,
                AfterWin::Remove,
                AfterWin::Keep,
                AfterWin::Remove,
            ] {
                w.set_after_win(next, end);
                assert_eq!(w.winner_status(), Some(WinnerStatus::Kept), "case {i}");
                assert!(!w.update(end + REMOVAL_DELAY));
            }
        }
    }

    /// Independent record of where every item should be.
    #[derive(Default)]
    struct Ledger {
        /// In wheel order.
        all: Vec<(Item, bool)>,
        /// Oldest first: index into `all`, removed after a win.
        removed: Vec<(usize, bool)>,
        /// Oldest undo first.
        undone: Vec<(usize, bool)>,
        /// Shown winner that still follows the setting.
        open: Option<usize>,
        pending: Option<usize>,
    }

    impl Ledger {
        fn find(&self, name: &str) -> usize {
            self.all.iter().position(|(i, _)| i.name == name).unwrap()
        }

        fn remove(&mut self, index: usize, after_win: bool) {
            assert!(std::mem::replace(&mut self.all[index].1, false));
            self.removed.push((index, after_win));
            self.undone.clear();
        }

        fn settle(&mut self) {
            self.open = None;
            if let Some(index) = self.pending.take() {
                self.remove(index, true);
            }
        }
    }

    #[test]
    fn random_sequences_never_lose_or_duplicate_items() {
        for seed in 0..60 {
            let mut random = fastrand::Rng::with_seed(seed);
            let mut items = crate::item::weighted(&[1.0, 3.0, 0.5, 0.0, 2.0]);
            for (i, item) in items.iter_mut().enumerate() {
                item.name = format!("start{i}");
                item.enabled = i != 2;
                item.color = PALETTE[i];
            }
            let mut w = SpinWheel::with_items(items.clone());
            let mut ledger = Ledger {
                all: items.into_iter().map(|i| (i, true)).collect(),
                ..Ledger::default()
            };
            let mut now = T0;
            for step in 0..600 {
                now += Duration::from_millis(random.u64(..400));
                let before = w.under_pointer();
                match random.u8(..19) {
                    0 | 1 => {
                        let name = format!("s{step}");
                        w.add_item(&name).unwrap();
                        ledger.settle();
                        ledger.undone.clear();
                        ledger.all.push((w.items().last().unwrap().clone(), true));
                    }
                    2 if !w.items().is_empty() => {
                        let index = random.usize(..w.items().len());
                        let id = ledger.find(&w.items()[index].name.clone());
                        w.remove_item(index).unwrap();
                        if ledger.pending == Some(id) {
                            ledger.pending = None;
                        }
                        ledger.settle();
                        ledger.remove(id, false);
                    }
                    3..=5 => {
                        w.set_win_look(
                            WinLook {
                                closes_by_itself: random.bool(),
                                closes_after: CloseDelay::new(random.u8(1..=10)).unwrap(),
                                ..WinLook::default()
                            },
                            now,
                        );
                        if let Some(length) = w.start_spin(now, random.u64(..)) {
                            ledger.settle();
                            assert_eq!((w.undo(), w.reset()), (None, false));
                            assert_eq!(w.remove_item(0), None);
                            now += length;
                            assert!(w.update(now));
                            ledger.open = Some(ledger.find(&w.winner().unwrap().name));
                            if w.after_win() == AfterWin::Remove {
                                ledger.pending = ledger.open;
                            }
                        }
                    }
                    6 => {
                        now += EFFECT_DURATION * 3;
                        let pending = ledger.pending.is_some();
                        let updated = w.update(now);
                        assert!(updated || !pending);
                        if updated {
                            ledger.settle();
                        }
                    }
                    7 => {
                        let mode =
                            [AfterWin::Ask, AfterWin::Keep, AfterWin::Remove][random.usize(..3)];
                        w.set_after_win(mode, now);
                        ledger.pending = ledger.open.filter(|_| mode == AfterWin::Remove);
                    }
                    8 => {
                        let asking = ledger.open.filter(|_| w.after_win() == AfterWin::Ask);
                        assert_eq!(w.remove_winner(), asking.is_some());
                        if let Some(index) = asking {
                            ledger.open = None;
                            ledger.remove(index, true);
                        }
                    }
                    9 => {
                        let asking = ledger.open.is_some() && w.after_win() == AfterWin::Ask;
                        assert_eq!(w.keep_winner(), asking);
                        if asking {
                            ledger.open = None;
                        }
                    }
                    10 => {
                        let undone = w.undo().map(|i| ledger.find(&i.name));
                        let cancelled = ledger.pending.take();
                        let entry = cancelled.map(|i| (i, true)).or_else(|| {
                            let entry = ledger.removed.pop()?;
                            ledger.all[entry.0].1 = true;
                            Some(entry)
                        });
                        ledger.undone.extend(entry);
                        let expected = entry.map(|(index, _)| index);
                        assert_eq!(undone, expected);
                        if undone.is_some() && w.after_win() != AfterWin::Ask {
                            ledger.open = None;
                        }
                    }
                    11 => {
                        if w.reset() {
                            ledger.undone.clear();
                            if w.after_win() != AfterWin::Ask {
                                ledger.open = None;
                            }
                        }
                        ledger.pending = None;
                        for (index, _) in ledger.removed.extract_if(.., |r| r.1) {
                            ledger.all[index].1 = true;
                        }
                    }
                    15 | 16 => {
                        let redone = w.redo().map(|i| ledger.find(&i.name));
                        let entry = ledger.undone.pop();
                        if entry.is_some() && w.after_win() != AfterWin::Ask {
                            if ledger.pending != entry.map(|(index, _)| index) {
                                ledger.settle();
                            }
                            ledger.open = None;
                            ledger.pending = None;
                        }
                        assert_eq!(redone, entry.map(|(index, _)| index));
                        if let Some((index, _)) = entry {
                            ledger.all[index].1 = false;
                            ledger.removed.extend(entry);
                            if ledger.open == Some(index) {
                                ledger.open = None;
                                ledger.pending = None;
                            }
                        }
                    }
                    17 => {
                        let closes = w.big_result(now).is_some_and(|b| !b.preview);
                        w.dismiss(now);
                        let removed = w.winner_status() == Some(WinnerStatus::Removed);
                        if closes || (removed && ledger.pending.is_some()) {
                            ledger.settle();
                        }
                    }
                    18 => assert!(w.preview_win(now, random.u64(..))),
                    12.. if !w.items().is_empty() => {
                        let index = random.usize(..w.items().len());
                        let id = w.item_id(index).unwrap();
                        let entry = ledger.find(&w.items()[index].name.clone());
                        let entry = &mut ledger.all[entry].0;
                        let shown = (w.winner_status(), w.angle(now));
                        match random.u8(..4) {
                            0 | 1 => {
                                entry.color = PALETTE[random.usize(..3)];
                                entry.color_chosen = true;
                                assert!(w.set_item_color(id, entry.color));
                            }
                            2 => {
                                entry.font = Some(font(&format!("f{step}")));
                                assert!(w.set_item_font(id, entry.font.clone()));
                            }
                            _ => {
                                entry.color_chosen = false;
                                entry.font = None;
                                assert!(w.clear_item_style(id));
                            }
                        }
                        assert_eq!((w.winner_status(), w.angle(now)), shown);
                    }
                    _ => {}
                }
                if w.update(now) {
                    ledger.settle();
                }
                assert_neighbours_differ(&w);
                if w.state() == SpinState::Finished && w.big_result(now).is_none() {
                    for mode in [AfterWin::Ask, AfterWin::Remove, AfterWin::Keep] {
                        let mut w = w.clone();
                        w.set_after_win(mode, now);
                        let status = w.winner_status().unwrap();
                        assert!(matches!(status, WinnerStatus::Kept | WinnerStatus::Removed));
                    }
                }
                let fields = |i: &Item| {
                    let color = i.color_chosen.then_some(i.color);
                    let font = i.font.clone();
                    (i.name.clone(), i.weight.to_bits(), i.enabled, color, font)
                };
                let expected: Vec<_> = ledger
                    .all
                    .iter()
                    .filter(|(_, on)| *on)
                    .map(|(i, _)| fields(i))
                    .collect();
                let actual: Vec<_> = w.items().iter().map(fields).collect();
                assert_eq!(actual, expected, "seed {seed} step {step}");
                assert_pointer_stayed(&w, before, now);
                let can_reset = ledger.pending.is_some() || ledger.removed.iter().any(|r| r.1);
                assert_eq!(w.can_reset(), can_reset);
                let redo = ledger.undone.last().map(|(i, _)| &ledger.all[*i].0.name);
                let shown = w.redo_change().map(|change| match change {
                    Change::Remove(item) => &item.name,
                    _ => unreachable!(),
                });
                assert_eq!(shown, redo);
                assert_eq!(
                    w.can_undo(),
                    ledger.pending.is_some() || !ledger.removed.is_empty()
                );
            }
            while w.undo().is_some() {}
            assert_eq!(w.items().len(), ledger.all.len());
        }
    }
}
