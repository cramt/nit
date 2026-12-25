//! Which atoms of two syntax trees are new: unchanged subtrees are set aside first, then each
//! changed region is a cheapest-route search through both trees at once, where matching costs
//! little, a new atom or bracket pair costs much, and brackets entered together must be left
//! together, so `(a b) c` never passes for `(a b c)`.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::hash::{DefaultHasher, Hash, Hasher};

use ahash::AHashMap as HashMap;

use imara_diff::{Algorithm, Diff, InternedInput};

use crate::cols::to_u32;
use crate::syntax::{Doc, Shape};

// What each step of a route costs.
const UNCHANGED: u32 = 1;
const ENTER_UNCHANGED: u32 = 10;
const MAX_DEPTH_COST: u32 = 40;
const PUNCTUATION: u32 = 200;
const NOVEL: u32 = 300;
/// Entering a list on one side that has no brackets to show costs next to nothing: it's how
/// the grammar groups things, not something a reader sees.
const ENTER_INVISIBLE: u32 = 1;

/// An unchanged run of nodes this small between changes is diffed with them: a lone `;` or `)`
/// set aside as unchanged would split one change in two.
const TINY: u32 = 10;
/// A region whose sides' sizes multiply past this would only run into `STATES`: compare it in
/// order straight away.
const MAX_PRODUCT: u64 = 1_500_000;
/// States kept for one pair of positions: which of their lists were entered together can be
/// chosen in very many ways, and two are enough (a third reuses the first).
const STACKS_PER_PAIR: usize = 2;
/// Route search gives up past this many states for one region and compares its atoms in order
/// instead.
const STATES: usize = 200_000;

/// Which atoms of each side are new (`true`).
pub(crate) struct Novel {
    pub(crate) old: Vec<bool>,
    pub(crate) new: Vec<bool>,
}

pub(crate) fn novel(old: &Doc, new: &Doc) -> Novel {
    let mut out = Novel {
        old: vec![false; old.atoms.len()],
        new: vec![false; new.atoms.len()],
    };
    let mut regions = Vec::new();
    split(old, new, &old.top, &new.top, &mut regions);
    for (l, r) in regions {
        if l.is_empty() || r.is_empty() {
            mark_all(old, &l, &mut out.old);
            mark_all(new, &r, &mut out.new);
        } else if u64::from(size(old, &l)) * u64::from(size(new, &r)) > MAX_PRODUCT
            || !search(old, new, &l, &r, &mut out)
        {
            flat(old, new, &l, &r, &mut out);
        }
    }
    out
}

fn mark_all(doc: &Doc, nodes: &[u32], flags: &mut [bool]) {
    for node in nodes.iter().filter_map(|&n| doc.node(n)) {
        for flag in flags
            .get_mut(node.atoms.0 as usize..node.atoms.1 as usize)
            .into_iter()
            .flatten()
        {
            *flag = true;
        }
    }
}

fn content(doc: &Doc, n: u32) -> u64 {
    doc.node(n).map_or(0, |n| n.content)
}

fn size(doc: &Doc, nodes: &[u32]) -> u32 {
    nodes
        .iter()
        .filter_map(|&n| doc.node(n))
        .map(|n| n.size)
        .sum()
}

/// Same brackets on both sides (none counts as the same).
fn same_delimiters(old: &Doc, new: &Doc, l: u32, r: u32) -> bool {
    matches!((old.delimiters(l), new.delimiters(r)), (Some(a), Some(b)) if a == b)
}

/// Sets aside what is plainly unchanged and collects the regions left to compare.
fn split(old: &Doc, new: &Doc, l: &[u32], r: &[u32], out: &mut Vec<(Vec<u32>, Vec<u32>)>) {
    let prefix = l
        .iter()
        .zip(r)
        .take_while(|(&a, &b)| content(old, a) == content(new, b))
        .count();
    let (l, r) = (
        l.get(prefix..).unwrap_or_default(),
        r.get(prefix..).unwrap_or_default(),
    );
    let suffix = l
        .iter()
        .rev()
        .zip(r.iter().rev())
        .take_while(|(&a, &b)| content(old, a) == content(new, b))
        .count();
    let (l, r) = (
        l.get(..l.len() - suffix).unwrap_or_default(),
        r.get(..r.len() - suffix).unwrap_or_default(),
    );
    if l.is_empty() && r.is_empty() {
        return;
    }
    if let ([a], [b]) = (l, r) {
        if same_delimiters(old, new, *a, *b) {
            split(old, new, old.children(*a), new.children(*b), out);
            return;
        }
    }
    if l.is_empty() || r.is_empty() {
        out.push((l.to_vec(), r.to_vec()));
        return;
    }
    // The longest common sequence of whole subtrees; big unchanged runs separate regions.
    let mut input = InternedInput::default();
    input.update_before(l.iter().map(|&n| content(old, n)));
    input.update_after(r.iter().map(|&n| content(new, n)));
    let diff = Diff::compute(Algorithm::Histogram, &input);
    let mut cuts = Vec::new(); // unchanged runs big enough to set aside: (l range, r range)
    let (mut lb, mut rb) = (0, 0);
    for hunk in diff.hunks() {
        let (la, ra) = (hunk.before.start as usize, hunk.after.start as usize);
        if la > lb && size(old, l.get(lb..la).unwrap_or_default()) >= TINY {
            cuts.push((lb..la, rb..ra));
        }
        (lb, rb) = (hunk.before.end as usize, hunk.after.end as usize);
    }
    if l.len() > lb && size(old, l.get(lb..).unwrap_or_default()) >= TINY {
        cuts.push((lb..l.len(), rb..r.len()));
    }
    if cuts.is_empty() {
        // Lists paired one to one with the same brackets (two functions that each changed) are
        // compared each with its partner, not all against all.
        let paired = l.len() == r.len()
            && l.len() > 1
            && l.iter()
                .zip(r)
                .all(|(&a, &b)| same_delimiters(old, new, a, b));
        if paired {
            for (&a, &b) in l.iter().zip(r) {
                split(old, new, &[a], &[b], out);
            }
        } else {
            out.push((l.to_vec(), r.to_vec()));
        }
        return;
    }
    let (mut lb, mut rb) = (0, 0);
    for (lc, rc) in cuts
        .into_iter()
        .chain([(l.len()..l.len(), r.len()..r.len())])
    {
        let (ls, rs) = (
            l.get(lb..lc.start).unwrap_or_default(),
            r.get(rb..rc.start).unwrap_or_default(),
        );
        if !ls.is_empty() || !rs.is_empty() {
            split(old, new, ls, rs, out);
        }
        (lb, rb) = (lc.end, rc.end);
    }
}

/// Compares a region's atoms in order, as a flat sequence.
fn flat(old: &Doc, new: &Doc, l: &[u32], r: &[u32], out: &mut Novel) {
    let range = |doc: &Doc, nodes: &[u32]| {
        let first = nodes
            .first()
            .and_then(|&n| doc.node(n))
            .map_or(0, |n| n.atoms.0) as usize;
        let last = nodes
            .last()
            .and_then(|&n| doc.node(n))
            .map_or(0, |n| n.atoms.1) as usize;
        first..last
    };
    let (lr, rr) = (range(old, l), range(new, r));
    let mut input = InternedInput::default();
    input.update_before(
        old.atoms
            .get(lr.clone())
            .unwrap_or_default()
            .iter()
            .map(|a| a.text),
    );
    input.update_after(
        new.atoms
            .get(rr.clone())
            .unwrap_or_default()
            .iter()
            .map(|a| a.text),
    );
    let diff = Diff::compute(Algorithm::Myers, &input);
    for (i, flag) in out.old.get_mut(lr).into_iter().flatten().enumerate() {
        *flag = diff.is_removed(to_u32(i));
    }
    for (i, flag) in out.new.get_mut(rr).into_iter().flatten().enumerate() {
        *flag = diff.is_added(to_u32(i));
    }
}

/// Where one side stands: the next node of a sequence. Sequence 0 is the region; `n + 1` is
/// the children of node `n`.
type Pos = (u32, u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Entry {
    /// A list entered on the old side only; where to go on leaving it.
    Old(Pos),
    New(Pos),
    /// Lists entered on both sides together: left together.
    Both(Pos, Pos),
}

#[derive(Clone, Copy)]
enum Edge {
    Unchanged,
    EnterUnchanged,
    NovelOld,
    NovelNew,
    EnterNovelOld,
    EnterNovelNew,
}

/// The states kept for one pair of positions: their stacks and ids.
type Slots = [Option<(u32, u32)>; STACKS_PER_PAIR];

/// A state of the search, its cost so far, and how it was reached.
type State = ((Pos, Pos, u32), u32, Option<(u32, Edge)>);

/// The lists entered so far, as persistent stacks shared between states: stack 0 is empty, and each
/// other is an entry on top of an older stack. Lists entered on one side only don't depend on those
/// entered on the other, so between lists entered together the old side's come first: the same
/// lists entered in another order are the same state.
struct Stacks {
    nodes: Vec<(Entry, u32)>,
    ids: HashMap<(Entry, u32), u32>,
}

impl Stacks {
    fn top(&self, id: u32) -> Option<(Entry, u32)> {
        if id == 0 {
            None
        } else {
            self.nodes.get(id as usize - 1).copied()
        }
    }

    fn push_raw(&mut self, under: u32, entry: Entry) -> u32 {
        if let Some(&id) = self.ids.get(&(entry, under)) {
            return id;
        }
        self.nodes.push((entry, under));
        let id = to_u32(self.nodes.len());
        self.ids.insert((entry, under), id);
        id
    }

    fn push(&mut self, mut under: u32, entry: Entry) -> u32 {
        if !matches!(entry, Entry::Old(_)) {
            return self.push_raw(under, entry);
        }
        // An old-side entry goes below the new-side ones of the current run.
        let mut lifted = Vec::new();
        while let Some((e @ Entry::New(_), below)) = self.top(under) {
            lifted.push(e);
            under = below;
        }
        let mut id = self.push_raw(under, entry);
        for e in lifted.into_iter().rev() {
            id = self.push_raw(id, e);
        }
        id
    }

    /// Takes out the nearest entry of one side (or the nearest entered together, which stays),
    /// returning where to go and the stack without it.
    fn leave(&mut self, id: u32, old: bool) -> Option<(Pos, u32)> {
        let mut lifted = Vec::new();
        let mut at = id;
        while let Some((e, below)) = self.top(at) {
            match (e, old) {
                (Entry::Old(back), true) | (Entry::New(back), false) => {
                    let mut rebuilt = below;
                    for e in lifted.into_iter().rev() {
                        rebuilt = self.push_raw(rebuilt, e);
                    }
                    return Some((back, rebuilt));
                }
                (Entry::Both(..), _) => return None,
                _ => {
                    lifted.push(e);
                    at = below;
                }
            }
        }
        None
    }
}

struct Search<'a, 'd> {
    old: &'a Doc<'d>,
    new: &'a Doc<'d>,
    l: &'a [u32],
    r: &'a [u32],
    stacks: Stacks,
}

impl Search<'_, '_> {
    fn seq<'x>(doc: &'x Doc, region: &'x [u32], seq: u32) -> &'x [u32] {
        if seq == 0 {
            region
        } else {
            doc.children(seq - 1)
        }
    }

    fn at(&self, old: bool, (seq, i): Pos) -> Option<u32> {
        let (doc, region) = if old {
            (self.old, self.l)
        } else {
            (self.new, self.r)
        };
        Self::seq(doc, region, seq).get(i as usize).copied()
    }

    /// Leaves every list a side has finished, under the rule that lists entered together are
    /// left together.
    fn settle(&mut self, mut lp: Pos, mut rp: Pos, mut stack: u32) -> (Pos, Pos, u32) {
        loop {
            let (l_end, r_end) = (self.at(true, lp).is_none(), self.at(false, rp).is_none());
            if l_end {
                if let Some((back, rest)) = self.stacks.leave(stack, true) {
                    (lp, stack) = (back, rest);
                    continue;
                }
            }
            if r_end {
                if let Some((back, rest)) = self.stacks.leave(stack, false) {
                    (rp, stack) = (back, rest);
                    continue;
                }
            }
            if l_end && r_end {
                if let Some((Entry::Both(lb, rb), below)) = self.stacks.top(stack) {
                    (lp, rp, stack) = (lb, rb, below);
                    continue;
                }
            }
            break;
        }
        (lp, rp, stack)
    }

    fn depth_cost(&self, l: u32, r: u32) -> u32 {
        let d = |doc: &Doc, n: u32| doc.node(n).map_or(0, |n| n.depth);
        d(self.old, l).abs_diff(d(self.new, r)).min(MAX_DEPTH_COST)
    }

    fn visible(doc: &Doc, n: u32) -> bool {
        doc.delimiters(n)
            .is_some_and(|(o, c)| !o.is_empty() || !c.is_empty())
    }

    fn is_list(doc: &Doc, n: u32) -> bool {
        matches!(doc.node(n).map(|n| &n.shape), Some(Shape::List { .. }))
    }

    fn neighbours(
        &mut self,
        (lp, rp, stack): (Pos, Pos, u32),
        out: &mut Vec<(Edge, u32, (Pos, Pos, u32))>,
    ) {
        out.clear();
        let (l, r) = (self.at(true, lp), self.at(false, rp));
        let next = |p: Pos| (p.0, p.1 + 1);
        if let (Some(a), Some(b)) = (l, r) {
            if content(self.old, a) == content(self.new, b) {
                let punct = matches!(self.old.atom_text(a), Some("," | ";" | "."));
                let cost = UNCHANGED + self.depth_cost(a, b) + if punct { PUNCTUATION } else { 0 };
                out.push((
                    Edge::Unchanged,
                    cost,
                    self.settle(next(lp), next(rp), stack),
                ));
            } else if same_delimiters(self.old, self.new, a, b) {
                let s = self.stacks.push(stack, Entry::Both(next(lp), next(rp)));
                let cost = ENTER_UNCHANGED + self.depth_cost(a, b);
                out.push((
                    Edge::EnterUnchanged,
                    cost,
                    self.settle((a + 1, 0), (b + 1, 0), s),
                ));
            }
        }
        if let Some(a) = l {
            if Self::is_list(self.old, a) {
                let s = self.stacks.push(stack, Entry::Old(next(lp)));
                let cost = if Self::visible(self.old, a) {
                    NOVEL
                } else {
                    ENTER_INVISIBLE
                };
                out.push((Edge::EnterNovelOld, cost, self.settle((a + 1, 0), rp, s)));
            } else {
                out.push((Edge::NovelOld, NOVEL, self.settle(next(lp), rp, stack)));
            }
        }
        if let Some(b) = r {
            if Self::is_list(self.new, b) {
                let s = self.stacks.push(stack, Entry::New(next(rp)));
                let cost = if Self::visible(self.new, b) {
                    NOVEL
                } else {
                    ENTER_INVISIBLE
                };
                out.push((Edge::EnterNovelNew, cost, self.settle(lp, (b + 1, 0), s)));
            } else {
                out.push((Edge::NovelNew, NOVEL, self.settle(lp, next(rp), stack)));
            }
        }
    }
}

/// A floor under what is left of a route. Atoms with one text, and lists with one pair of
/// brackets, match one to one: a side with more of a kind ahead of it than the other has ahead
/// must take the rest as new, at `NOVEL` each. The search follows cost so far plus this floor,
/// so it leaves alone the routes that run one side far ahead of the other.
struct Floor {
    old: Ahead,
    new: Ahead,
    /// By kind: where its nodes are on each side, in reading order.
    places: Vec<(Vec<u32>, Vec<u32>)>,
}

/// One side of a region in reading order: a list, then what it holds.
#[derive(Default)]
struct Ahead {
    /// The region's lowest node id: the tables below start there.
    base: u32,
    /// By node: its place in reading order, and the place after everything it holds.
    order: Vec<(u32, u32)>,
    /// By place: the node's kind and how many of that kind from there on, itself counted.
    /// Lists without brackets are of no kind: entering one costs next to nothing.
    kinds: Vec<Option<(u32, u32)>>,
}

impl Ahead {
    /// The region's nodes in reading order, each with what it is matched by: an atom's
    /// content, a list's brackets.
    fn read(doc: &Doc, region: &[u32]) -> (Self, Vec<Option<u64>>) {
        let mut nodes = Vec::new();
        let mut todo: Vec<u32> = region.iter().rev().copied().collect();
        while let Some(id) = todo.pop() {
            nodes.push(id);
            todo.extend(doc.children(id).iter().rev());
        }
        let base = nodes.iter().copied().min().unwrap_or(0);
        let top = nodes.iter().copied().max().unwrap_or(0);
        // Counted here, last node first: a subtree far from the changes is one node, whatever
        // size it says it has.
        let mut order = vec![(0, 0); (top - base) as usize + 1];
        for (place, &id) in nodes.iter().enumerate().rev() {
            let held: u32 = doc
                .children(id)
                .iter()
                .filter_map(|c| order.get((c - base) as usize))
                .map(|&(at, end)| end - at)
                .sum();
            if let Some(o) = order.get_mut((id - base) as usize) {
                *o = (to_u32(place), to_u32(place) + 1 + held);
            }
        }
        let matched_by = nodes
            .iter()
            .map(|&id| match doc.delimiters(id) {
                None => doc.node(id).map(|n| n.content),
                Some(("", "")) => None,
                Some(brackets) => {
                    let mut h = DefaultHasher::new();
                    brackets.hash(&mut h);
                    Some(h.finish())
                }
            })
            .collect();
        let side = Self {
            base,
            order,
            kinds: vec![None; nodes.len()],
        };
        (side, matched_by)
    }

    /// The place a side stands before: its next node's, or the end of the list it is in.
    fn place(&self, doc: &Doc, region: &[u32], (seq, i): Pos) -> u32 {
        let of = |id: u32| {
            let at = id.checked_sub(self.base).map(|i| i as usize);
            at.and_then(|i| self.order.get(i)).copied()
        };
        match Search::seq(doc, region, seq).get(i as usize) {
            Some(&next) => of(next).map_or(0, |o| o.0),
            None if seq == 0 => to_u32(self.kinds.len()),
            None => of(seq - 1).map_or(0, |o| o.1),
        }
    }
}

impl Floor {
    fn new(old: &Doc, new: &Doc, l: &[u32], r: &[u32]) -> Self {
        let ((mut old, old_by), (mut new, new_by)) = (Ahead::read(old, l), Ahead::read(new, r));
        let mut numbers: HashMap<u64, u32> = HashMap::with_capacity(old_by.len() + new_by.len());
        let mut places: Vec<(Vec<u32>, Vec<u32>)> = Vec::new();
        for (side, by, is_old) in [(&mut old, &old_by, true), (&mut new, &new_by, false)] {
            for (place, key) in by.iter().enumerate() {
                let Some(key) = key else { continue };
                let kind = *numbers.entry(*key).or_insert_with(|| {
                    places.push((Vec::new(), Vec::new()));
                    to_u32(places.len() - 1)
                });
                if let Some(p) = places.get_mut(kind as usize) {
                    if is_old { &mut p.0 } else { &mut p.1 }.push(to_u32(place));
                }
                if let Some(k) = side.kinds.get_mut(place) {
                    *k = Some((kind, 0));
                }
            }
            // Counted from the end.
            let mut seen = vec![0u32; places.len()];
            for (kind, ahead) in side.kinds.iter_mut().rev().flatten() {
                if let Some(n) = seen.get_mut(*kind as usize) {
                    *n += 1;
                    *ahead = *n;
                }
            }
        }
        Self { old, new, places }
    }

    /// The floor where both sides start: what one side has more of, over every kind.
    fn whole(&self) -> u32 {
        let more = |p: &(Vec<u32>, Vec<u32>)| to_u32(p.0.len().abs_diff(p.1.len()));
        NOVEL * self.places.iter().map(more).sum::<u32>()
    }

    /// The floor after a step, from the floor before it. Steps that match take one of a kind
    /// from each side, and change nothing. A step that takes one side's next node as new
    /// lowers it when that side had more of the kind ahead than the other (it owed a new one,
    /// and this was it), and raises it otherwise: the other side now has one it can't match.
    fn after(&self, walk: &Search, under: u32, (lp, rp): (Pos, Pos), edge: Edge) -> u32 {
        let is_old = match edge {
            Edge::NovelOld | Edge::EnterNovelOld => true,
            Edge::NovelNew | Edge::EnterNovelNew => false,
            Edge::Unchanged | Edge::EnterUnchanged => return under,
        };
        let (l, r) = (
            self.old.place(walk.old, walk.l, lp),
            self.new.place(walk.new, walk.r, rp),
        );
        let (mine, at, other_at) = if is_old {
            (&self.old, l, r)
        } else {
            (&self.new, r, l)
        };
        let Some(&Some((kind, ahead))) = mine.kinds.get(at as usize) else {
            return under;
        };
        let other = self.places.get(kind as usize);
        let other = other.map_or(&[][..], |p| if is_old { &p.1 } else { &p.0 });
        let other_ahead = to_u32(other.len() - other.partition_point(|&p| p < other_at));
        if ahead > other_ahead {
            under.saturating_sub(NOVEL)
        } else {
            under + NOVEL
        }
    }
}

/// Marks what the route to state `id` took as new: atoms, and the brackets of lists entered
/// on one side only.
fn mark_route(walk: &Search, states: &[State], mut id: u32, out: &mut Novel) {
    let (old, new) = (walk.old, walk.new);
    while let Some(&(_, _, Some((from, edge)))) = states.get(id as usize) {
        let Some(&((lp, rp, _), _, _)) = states.get(from as usize) else {
            break;
        };
        let mark = |doc: &Doc, flags: &mut [bool], node: Option<u32>, whole: bool| {
            let Some(found) = node.and_then(|id| doc.node(id)) else {
                return;
            };
            match (&found.shape, whole) {
                (Shape::Atom(atom), _) => {
                    if let Some(flag) = flags.get_mut(*atom as usize) {
                        *flag = true;
                    }
                }
                (Shape::List { open, close, .. }, false) => {
                    for atom in open.iter().chain(close.iter()) {
                        if let Some(flag) = flags.get_mut(*atom as usize) {
                            *flag = true;
                        }
                    }
                }
                (Shape::List { .. }, true) => {}
            }
        };
        match edge {
            Edge::NovelOld => mark(old, &mut out.old, walk.at(true, lp), true),
            Edge::NovelNew => mark(new, &mut out.new, walk.at(false, rp), true),
            Edge::EnterNovelOld => mark(old, &mut out.old, walk.at(true, lp), false),
            Edge::EnterNovelNew => mark(new, &mut out.new, walk.at(false, rp), false),
            Edge::Unchanged | Edge::EnterUnchanged => {}
        }
        id = from;
    }
}

/// The cheapest route through a region; false when it is too big to search.
fn search(old: &Doc, new: &Doc, lhs: &[u32], rhs: &[u32], out: &mut Novel) -> bool {
    let mut walk = Search {
        old,
        new,
        l: lhs,
        r: rhs,
        stacks: Stacks {
            nodes: Vec::new(),
            ids: HashMap::new(),
        },
    };
    let start = walk.settle((0, 0), (0, 0), 0);
    let end = ((0, to_u32(lhs.len())), (0, to_u32(rhs.len())), 0);
    // States by their positions: at most `STACKS_PER_PAIR` stacks each.
    let room = (size(old, lhs) as usize * size(new, rhs) as usize).min(STATES);
    let mut at_pair: HashMap<(Pos, Pos), Slots> = HashMap::with_capacity(room);
    let mut states: Vec<State> = Vec::with_capacity(room);
    let floor = Floor::new(old, new, lhs, rhs);
    // Each state's floor, beside it.
    let mut floors: Vec<u32> = Vec::with_capacity(room);
    at_pair.insert((start.0, start.1), [Some((start.2, 0)), None]);
    states.push((start, 0, None));
    floors.push(floor.whole());
    let mut heap = BinaryHeap::from([Reverse((floors.first().copied().unwrap_or(0), 0u32))]);
    let mut edges = Vec::with_capacity(4);
    let mut done = None;
    while let Some(Reverse((least, id))) = heap.pop() {
        let (Some(&(key, dist, _)), Some(&under)) =
            (states.get(id as usize), floors.get(id as usize))
        else {
            break;
        };
        // Reached more cheaply since this was queued.
        if least > dist + under {
            continue;
        }
        if key == end {
            done = Some(id);
            break;
        }
        walk.neighbours(key, &mut edges);
        for &(edge, cost, to) in &edges {
            let reached = dist + cost;
            let slots = at_pair.entry((to.0, to.1)).or_default();
            let next_id = if let Some((_, known)) = slots.iter().flatten().find(|(s, _)| *s == to.2)
            {
                *known
            } else if let Some(free) = slots.iter_mut().find(|s| s.is_none()) {
                if states.len() >= STATES {
                    return false;
                }
                let fresh = to_u32(states.len());
                *free = Some((to.2, fresh));
                states.push((to, u32::MAX, None));
                floors.push(floor.after(&walk, under, (key.0, key.1), edge));
                fresh
            } else {
                // Full: reuse the first, whose stack holds the same lists entered another way.
                slots
                    .first()
                    .copied()
                    .flatten()
                    .map_or(0, |(_, first)| first)
            };
            if let Some(state) = states.get_mut(next_id as usize) {
                if reached < state.1 {
                    state.1 = reached;
                    state.2 = Some((id, edge));
                    let under = floors.get(next_id as usize).copied().unwrap_or(0);
                    heap.push(Reverse((reached + under, next_id)));
                }
            }
        }
    }
    let Some(id) = done else { return false };
    mark_route(&walk, &states, id, out);
    true
}
