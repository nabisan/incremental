use std::cell::RefCell;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;

use crate::handle::{Dropped, Drops};
use crate::heap::{AdjustHeap, RecomputeHeap};
use crate::node::{
    Bind, Expert, FORCE_NECESSARY, HANDLE_DROPPED, IN_HANDLE_AFTER, IN_SCOPE, Id, Kind, NIL, NONE,
    Node, Scope, Slot,
};
use crate::slot::TypedSlot;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub became_necessary: u64,
    pub became_unnecessary: u64,
    pub changed: u64,
    pub created: u64,
    pub invalidated: u64,
    pub recomputed: u64,
    pub recomputed_directly_because_one_child: u64,
    pub recomputed_directly_because_min_height: u64,
    pub var_sets: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    NotStabilizing,
    Stabilizing,
    RunningOnUpdateHandlers,
    Poisoned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ObsState {
    Created,
    InUse,
    Disallowed,
    Unlinked,
}

#[derive(Debug)]
pub(crate) struct Obs {
    pub(crate) node: Id,
    pub(crate) state: ObsState,
    pub(crate) gen_: u32,
}

#[derive(Clone, Copy)]
enum Step {
    Value,
    Copy(Id),
    Freeze(Id),
    BindLhs(u32),
    IfTest(Id),
    JoinLhs(Id),
    Expert(u32),
}

pub struct State {
    pub(crate) nodes: Vec<Node>,
    free: Vec<Id>,
    pub(crate) binds: Vec<Bind>,
    free_binds: Vec<u32>,
    pub(crate) experts: Vec<Expert>,
    free_experts: Vec<u32>,
    pub(crate) observers: Vec<Obs>,
    free_observers: Vec<u32>,
    recompute: RecomputeHeap,
    adjust: AdjustHeap,
    pub(crate) num: i64,
    pub(crate) status: Status,
    pub(crate) scope: Scope,
    pub(crate) drops: Drops,
    drop_buf: Vec<Dropped>,
    pub(crate) new_observers: Vec<u32>,
    disallowed: Vec<u32>,
    pub(crate) parked: Vec<Id>,
    handle_after: Vec<Id>,
    run: Vec<Id>,
    propagate: Vec<Id>,
    candidates: Vec<Id>,
    pub(crate) stats: Stats,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State")
            .field("nodes", &(self.nodes.len() - self.free.len()))
            .field("stabilizations", &self.num)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl Default for State {
    fn default() -> State {
        State::new()
    }
}

impl State {
    pub fn new() -> State {
        State::with_max_height(128)
    }

    pub fn with_max_height(max_height: usize) -> State {
        State {
            nodes: Vec::new(),
            free: Vec::new(),
            binds: Vec::new(),
            free_binds: Vec::new(),
            experts: Vec::new(),
            free_experts: Vec::new(),
            observers: Vec::new(),
            free_observers: Vec::new(),
            recompute: RecomputeHeap::new(max_height),
            adjust: AdjustHeap::new(max_height),
            num: 0,
            status: Status::NotStabilizing,
            scope: Scope::Top,
            drops: Rc::new(RefCell::new(Vec::new())),
            drop_buf: Vec::new(),
            new_observers: Vec::new(),
            disallowed: Vec::new(),
            parked: Vec::new(),
            handle_after: Vec::new(),
            run: Vec::new(),
            propagate: Vec::new(),
            candidates: Vec::new(),
            stats: Stats::default(),
        }
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn num_nodes(&self) -> usize {
        self.nodes.len() - self.free.len()
    }

    pub fn num_stabilizes(&self) -> u64 {
        self.num.unsigned_abs()
    }

    pub fn max_height_allowed(&self) -> usize {
        self.recompute.max_height()
    }

    pub fn max_height_seen(&self) -> usize {
        self.adjust.max_seen.unsigned_abs() as usize
    }

    pub fn set_max_height_allowed(&mut self, max_height: usize) {
        self.ensure_not_stabilizing("set_max_height_allowed");
        self.adjust.set_max_height(max_height);
        self.recompute.set_max_height(max_height);
    }

    pub(crate) fn n(&self, id: Id) -> &Node {
        &self.nodes[id as usize]
    }

    pub(crate) fn m(&mut self, id: Id) -> &mut Node {
        &mut self.nodes[id as usize]
    }

    pub(crate) fn ensure_not_stabilizing(&self, name: &str) {
        match self.status {
            Status::NotStabilizing => {}
            Status::Poisoned => panic!("cannot {name}: stabilize previously panicked"),
            Status::Stabilizing | Status::RunningOnUpdateHandlers => {
                panic!("cannot {name} during stabilization")
            }
        }
    }

    pub(crate) fn value_at<T: 'static>(&self, id: Id) -> &T {
        self.typed::<T>(id)
            .value
            .as_ref()
            .expect("node has a value")
    }

    pub(crate) fn typed<T: 'static>(&self, id: Id) -> &TypedSlot<T> {
        self.n(id)
            .value()
            .as_any()
            .downcast_ref()
            .expect("node value type")
    }

    pub(crate) fn typed_mut<T: 'static>(&mut self, id: Id) -> &mut TypedSlot<T> {
        self.m(id)
            .value_mut()
            .as_any_mut()
            .downcast_mut()
            .expect("node value type")
    }

    pub(crate) fn alloc(&mut self, scope: Scope, kind: Kind, slot: Slot) -> (Id, u32) {
        self.stats.created += 1;
        let id = if let Some(id) = self.free.pop() {
            let gen_ = self.n(id).gen_;
            drop(self.m(id).recycle(gen_, scope, kind, slot));
            id
        } else {
            let id = Id::try_from(self.nodes.len()).expect("node count");
            assert!(id != NIL, "too many nodes");
            self.nodes.push(Node::new(0, scope, kind, slot));
            id
        };
        if let Scope::Bind(b) = scope {
            let bind = &mut self.binds[b as usize];
            bind.refs += 1;
            let first = bind.first_in_scope;
            bind.first_in_scope = id;
            let n = self.m(id);
            n.next_in_scope = first;
            n.set(IN_SCOPE, true);
        }
        (id, self.n(id).gen_)
    }

    pub(crate) fn alloc_bind(&mut self, lhs: Id) -> u32 {
        let bind = Bind {
            lhs,
            lhs_change: NIL,
            main: NIL,
            rhs: NIL,
            first_in_scope: NIL,
            refs: 1,
        };
        if let Some(b) = self.free_binds.pop() {
            self.binds[b as usize] = bind;
            b
        } else {
            self.binds.push(bind);
            u32::try_from(self.binds.len() - 1).expect("bind count")
        }
    }

    pub(crate) fn alloc_observer(&mut self, node: Id) -> (u32, u32) {
        if let Some(o) = self.free_observers.pop() {
            let ob = &mut self.observers[o as usize];
            ob.node = node;
            ob.state = ObsState::Created;
            (o, ob.gen_)
        } else {
            self.observers.push(Obs {
                node,
                state: ObsState::Created,
                gen_: 0,
            });
            (
                u32::try_from(self.observers.len() - 1).expect("observer count"),
                0,
            )
        }
    }

    fn child(&self, id: Id, i: usize) -> Option<Id> {
        let pick = |c: [Id; 2]| c.get(i).copied().filter(|&c| c != NIL);
        match &self.n(id).kind {
            Kind::Map(c) | Kind::ArrayFold(c) | Kind::UnorderedArrayFold(c) => c.get(i),
            Kind::Freeze(c) => pick([*c, NIL]),
            Kind::BindLhsChange(b) => pick([self.binds[*b as usize].lhs, NIL]),
            Kind::BindMain(b) => {
                let b = &self.binds[*b as usize];
                pick([b.lhs_change, b.rhs])
            }
            Kind::IfTestChange { test, .. } => pick([*test, NIL]),
            Kind::IfThenElse {
                test_change,
                branch,
            } => pick([*test_change, *branch]),
            Kind::JoinLhsChange { lhs, .. } => pick([*lhs, NIL]),
            Kind::JoinMain { lhs_change, rhs } => pick([*lhs_change, *rhs]),
            Kind::Expert(e) => self.experts[*e as usize].children.get(i).map(|x| x.child),
            Kind::Uninitialized | Kind::Invalid | Kind::Const | Kind::Var { .. } => None,
        }
    }

    pub(crate) fn is_necessary(&self, id: Id) -> bool {
        self.n(id).is_necessary()
    }

    pub(crate) fn is_valid(&self, id: Id) -> bool {
        self.n(id).is_valid()
    }

    fn height(&self, id: Id) -> i32 {
        self.n(id).height
    }

    fn edge_is_stale(&self, child: Id, parent: Id) -> bool {
        self.n(child).changed_at > self.n(parent).recomputed_at
    }

    fn is_stale(&self, id: Id) -> bool {
        let n = self.n(id);
        match n.kind {
            Kind::Uninitialized => unreachable!("uninitialized node"),
            Kind::Invalid => false,
            Kind::Const => n.recomputed_at == NONE,
            Kind::Var { set_at } => set_at > n.recomputed_at,
            Kind::Expert(e) if self.experts[e as usize].force_stale => true,
            _ => {
                n.recomputed_at == NONE
                    || (0..)
                        .map_while(|i| self.child(id, i))
                        .any(|c| self.edge_is_stale(c, id))
            }
        }
    }

    fn scope_height(&self, s: Scope) -> i32 {
        match s {
            Scope::Top => -1,
            Scope::Bind(b) => match self.binds[b as usize].lhs_change {
                NIL => -1,
                lc => self.height(lc),
            },
        }
    }

    fn scope_is_necessary(&self, s: Scope) -> bool {
        match s {
            Scope::Top => true,
            Scope::Bind(b) => match self.binds[b as usize].main {
                NIL => false,
                main => self.is_necessary(main),
            },
        }
    }

    fn set_height(&mut self, id: Id, h: i32) {
        if h > self.adjust.max_seen {
            self.adjust.max_seen = h;
            let max = self.adjust.max_height();
            assert!(
                h.unsigned_abs() as usize <= max,
                "node with too large height: {h} > max {max}"
            );
        }
        self.m(id).height = h;
    }

    fn handle_after(&mut self, id: Id) {
        let n = self.m(id);
        if !n.has(IN_HANDLE_AFTER) {
            n.set(IN_HANDLE_AFTER, true);
            self.handle_after.push(id);
        }
    }

    fn add_edge(&mut self, child: Id, parent: Id, ci: usize) {
        let c = self.m(child);
        let pi = u32::try_from(c.parents.len()).expect("parent count");
        c.parents.push(parent);
        c.index_in_parent
            .push(u32::try_from(ci).expect("child index"));
        let p = self.m(parent);
        if p.index_in_child.len() <= ci {
            p.index_in_child.resize(ci + 1, NIL);
        }
        p.index_in_child[ci] = pi;
    }

    pub(crate) fn remove_edge(&mut self, child: Id, parent: Id, ci: usize) {
        let pi = self.n(parent).index_in_child[ci] as usize;
        let c = self.m(child);
        let last = c.parents.len() - 1;
        if pi < last {
            let (lp, lci) = (c.parents[last], c.index_in_parent[last]);
            c.parents[pi] = lp;
            c.index_in_parent[pi] = lci;
            self.m(lp).index_in_child[lci as usize] = u32::try_from(pi).expect("parent index");
        }
        let c = self.m(child);
        c.parents.pop();
        c.index_in_parent.pop();
    }

    fn remove_children(&mut self, parent: Id) {
        let mut i = 0;
        while let Some(c) = self.child(parent, i) {
            self.remove_edge(c, parent, i);
            self.check_if_unnecessary(c);
            i += 1;
        }
    }

    pub(crate) fn check_if_unnecessary(&mut self, id: Id) {
        if !self.is_necessary(id) {
            self.became_unnecessary(id);
        }
    }

    fn became_unnecessary(&mut self, id: Id) {
        self.stats.became_unnecessary += 1;
        if self.n(id).handlers > 0 {
            self.handle_after(id);
        }
        self.m(id).height = -1;
        self.remove_children(id);
        match self.n(id).kind {
            Kind::UnorderedArrayFold(_) => self.m(id).value_mut().force_full_compute(),
            Kind::Expert(e) => {
                let x = &mut self.experts[e as usize];
                x.fire_all = true;
                x.num_invalid = 0;
            }
            _ => {}
        }
        if self.n(id).in_heap() {
            self.recompute.remove(&mut self.nodes, id);
        }
        if self.n(id).has(HANDLE_DROPPED) {
            self.candidates.push(id);
        }
    }

    pub(crate) fn invalidate_node(&mut self, id: Id) {
        if !self.is_valid(id) {
            return;
        }
        if self.n(id).handlers > 0 {
            self.handle_after(id);
        }
        let num = self.num;
        let n = self.m(id);
        match &mut n.slot {
            Slot::Value(v) => v.invalidate(),
            Slot::Select(_) => n.slot = Slot::Empty,
            Slot::Empty => {}
        }
        n.changed_at = num;
        n.recomputed_at = num;
        self.stats.invalidated += 1;
        if self.is_necessary(id) {
            self.remove_children(id);
            let h = self.scope_height(self.n(id).created_in) + 1;
            self.m(id).height = h;
        }
        if let Kind::BindMain(b) = self.n(id).kind {
            let first = std::mem::replace(&mut self.binds[b as usize].first_in_scope, NIL);
            self.invalidate_scope(first);
        }
        if let Kind::Expert(e) = self.n(id).kind {
            self.free_expert(e);
        }
        self.m(id).kind = Kind::Invalid;
        for i in 0..self.n(id).parents.len() {
            let p = self.n(id).parents[i];
            self.propagate.push(p);
        }
        if self.n(id).in_heap() {
            self.recompute.remove(&mut self.nodes, id);
        }
        if self.n(id).has(HANDLE_DROPPED) {
            self.candidates.push(id);
        }
    }

    fn invalidate_scope(&mut self, first: Id) {
        let mut r = first;
        while r != NIL {
            let id = r;
            let n = self.m(id);
            r = n.next_in_scope;
            n.next_in_scope = NIL;
            n.set(IN_SCOPE, false);
            self.invalidate_node(id);
            if self.n(id).has(HANDLE_DROPPED) {
                self.candidates.push(id);
            }
        }
    }

    fn should_be_invalidated(&self, id: Id) -> bool {
        match &self.n(id).kind {
            Kind::Uninitialized => unreachable!("uninitialized node"),
            Kind::Const | Kind::Var { .. } | Kind::Invalid | Kind::Expert(_) => false,
            Kind::Map(c) | Kind::ArrayFold(c) | Kind::UnorderedArrayFold(c) => {
                c.iter().any(|c| !self.is_valid(c))
            }
            Kind::Freeze(c) => !self.is_valid(*c),
            Kind::BindLhsChange(b) => !self.is_valid(self.binds[*b as usize].lhs),
            Kind::IfTestChange { test, .. } => !self.is_valid(*test),
            Kind::JoinLhsChange { lhs, .. } => !self.is_valid(*lhs),
            Kind::BindMain(b) => !self.is_valid(self.binds[*b as usize].lhs_change),
            Kind::IfThenElse { test_change, .. } => !self.is_valid(*test_change),
            Kind::JoinMain { lhs_change, .. } => !self.is_valid(*lhs_change),
        }
    }

    pub(crate) fn propagate_invalidity(&mut self) {
        // Invalidating one entry removes its children, which can make a queued entry unnecessary.
        while let Some(id) = self.propagate.pop() {
            if self.is_valid(id) {
                if self.should_be_invalidated(id) {
                    self.invalidate_node(id);
                } else {
                    if let Kind::Expert(e) = self.n(id).kind {
                        self.experts[e as usize].num_invalid += 1;
                    }
                    if self.is_necessary(id) && !self.n(id).in_heap() {
                        self.recompute.add(&mut self.nodes, id);
                    }
                }
            }
        }
    }

    fn add_parent_without_adjusting_heights(&mut self, child: Id, parent: Id, ci: usize) {
        let was_necessary = self.is_necessary(child);
        self.add_edge(child, parent, ci);
        if !self.is_valid(child) {
            self.propagate.push(parent);
        }
        if !was_necessary {
            self.became_necessary_inner(child);
        }
        if let Kind::Expert(e) = self.n(parent).kind {
            self.run_edge_callback(e, ci);
        }
    }

    fn became_necessary_inner(&mut self, id: Id) {
        let created_in = self.n(id).created_in;
        assert!(
            !self.is_valid(id) || self.scope_is_necessary(created_in),
            "Trying to make a node necessary whose defining bind is not necessary"
        );
        self.stats.became_necessary += 1;
        if self.n(id).handlers > 0 {
            self.handle_after(id);
        }
        self.set_height(id, self.scope_height(created_in) + 1);
        let mut i = 0;
        while let Some(c) = self.child(id, i) {
            self.add_parent_without_adjusting_heights(c, id, i);
            if self.height(c) >= self.height(id) {
                self.set_height(id, self.height(c) + 1);
            }
            i += 1;
        }
        if self.is_stale(id) {
            self.recompute.add(&mut self.nodes, id);
        }
    }

    pub(crate) fn became_necessary(&mut self, id: Id) {
        self.became_necessary_inner(id);
        self.propagate_invalidity();
    }

    pub(crate) fn add_parent(&mut self, child: Id, parent: Id, ci: usize) {
        self.add_parent_without_adjusting_heights(child, parent, ci);
        if self.height(child) >= self.height(parent) {
            self.adjust_heights(child, parent);
        }
        self.propagate_invalidity();
        if !self.n(parent).in_heap()
            && (self.n(parent).recomputed_at == NONE || self.edge_is_stale(child, parent))
        {
            self.recompute.add(&mut self.nodes, parent);
        }
    }

    fn ensure_height(&mut self, original_child: Id, child: Id, parent: Id) {
        assert!(parent != original_child, "adding edge made graph cyclic");
        if self.height(child) >= self.height(parent) {
            self.adjust.add_unless_mem(&mut self.nodes, parent);
            self.set_height(parent, self.height(child) + 1);
        }
    }

    fn adjust_heights(&mut self, original_child: Id, original_parent: Id) {
        self.adjust.lower = self.height(original_parent).unsigned_abs() as usize;
        self.ensure_height(original_child, original_child, original_parent);
        while self.adjust.len > 0 {
            let c = self.adjust.remove_min(&mut self.nodes);
            if self.n(c).in_heap() {
                self.recompute.increase_height(&mut self.nodes, c);
            }
            for i in 0..self.n(c).parents.len() {
                let p = self.n(c).parents[i];
                self.ensure_height(original_child, c, p);
            }
            if let Kind::BindLhsChange(b) = self.n(c).kind {
                let mut r = self.binds[b as usize].first_in_scope;
                while r != NIL {
                    let on_rhs = r;
                    r = self.n(on_rhs).next_in_scope;
                    if self.is_necessary(on_rhs) {
                        self.ensure_height(original_child, c, on_rhs);
                    }
                }
            }
        }
    }

    fn change_child(&mut self, parent: Id, old: Id, new: Id, ci: usize) {
        if old == NIL {
            self.add_parent(new, parent, ci);
        } else if old != new {
            self.remove_edge(old, parent, ci);
            // Otherwise add_parent may make old necessary again and duplicate its edges.
            self.m(old).set(FORCE_NECESSARY, true);
            self.add_parent(new, parent, ci);
            self.m(old).set(FORCE_NECESSARY, false);
            self.check_if_unnecessary(old);
        }
    }

    fn run_value(&mut self, id: Id, child: Id) -> bool {
        let Slot::Value(mut v) = std::mem::replace(&mut self.m(id).slot, Slot::Empty) else {
            unreachable!("value node without a slot")
        };
        let changed = v.recompute(self, child);
        self.m(id).slot = Slot::Value(v);
        changed
    }

    fn run_select(&mut self, id: Id, scope: Scope) -> Id {
        let Slot::Select(mut f) = std::mem::replace(&mut self.m(id).slot, Slot::Empty) else {
            unreachable!("change node without a selector")
        };
        let saved = std::mem::replace(&mut self.scope, scope);
        let r = f(self);
        self.scope = saved;
        self.m(id).slot = Slot::Select(f);
        r
    }

    fn recompute(&mut self, mut id: Id) {
        loop {
            self.stats.recomputed += 1;
            let num = self.num;
            self.m(id).recomputed_at = num;
            let step = match &self.n(id).kind {
                Kind::Const
                | Kind::Var { .. }
                | Kind::Map(_)
                | Kind::ArrayFold(_)
                | Kind::UnorderedArrayFold(_) => Step::Value,
                Kind::BindMain(b) => Step::Copy(self.binds[*b as usize].rhs),
                Kind::IfThenElse { branch, .. } => Step::Copy(*branch),
                Kind::JoinMain { rhs, .. } => Step::Copy(*rhs),
                Kind::Expert(e) => Step::Expert(*e),
                Kind::Freeze(c) => Step::Freeze(*c),
                Kind::BindLhsChange(b) => Step::BindLhs(*b),
                Kind::IfTestChange { main, .. } => Step::IfTest(*main),
                Kind::JoinLhsChange { main, .. } => Step::JoinLhs(*main),
                Kind::Invalid | Kind::Uninitialized => unreachable!("recompute of invalid node"),
            };
            let next = match step {
                Step::Value => {
                    let changed = self.run_value(id, NIL);
                    self.maybe_change(id, changed)
                }
                Step::Copy(child) => {
                    if self.is_valid(child) {
                        let changed = self.run_value(id, child);
                        self.maybe_change(id, changed)
                    } else {
                        self.invalidate_node(id);
                        self.propagate_invalidity();
                        None
                    }
                }
                Step::Expert(e) => self.recompute_expert(id, e),
                Step::Freeze(child) => {
                    let changed = self.run_value(id, child);
                    if self.n(id).value().froze() {
                        self.remove_children(id);
                        let n = self.m(id);
                        n.kind = Kind::Const;
                        n.value_mut().become_const();
                        if self.is_necessary(id) {
                            self.set_height(id, 0);
                        } else {
                            self.became_unnecessary(id);
                        }
                    }
                    self.maybe_change(id, changed)
                }
                Step::BindLhs(b) => {
                    let bind = &mut self.binds[b as usize];
                    let (old_rhs, main) = (bind.rhs, bind.main);
                    let old_first = std::mem::replace(&mut bind.first_in_scope, NIL);
                    let rhs = self.run_select(id, Scope::Bind(b));
                    self.binds[b as usize].rhs = rhs;
                    self.m(id).changed_at = num;
                    self.change_child(main, old_rhs, rhs, 1);
                    if old_rhs != NIL {
                        self.invalidate_scope(old_first);
                        self.propagate_invalidity();
                    }
                    self.maybe_change(id, true)
                }
                Step::IfTest(main) => {
                    let scope = self.scope;
                    let branch = self.run_select(id, scope);
                    let Kind::IfThenElse { branch: b, .. } = &mut self.m(main).kind else {
                        unreachable!("if main")
                    };
                    let old = std::mem::replace(b, branch);
                    self.m(id).changed_at = num;
                    self.change_child(main, old, branch, 1);
                    self.maybe_change(id, true)
                }
                Step::JoinLhs(main) => {
                    let scope = self.scope;
                    let rhs = self.run_select(id, scope);
                    let Kind::JoinMain { rhs: r, .. } = &mut self.m(main).kind else {
                        unreachable!("join main")
                    };
                    let old = std::mem::replace(r, rhs);
                    self.m(id).changed_at = num;
                    self.change_child(main, old, rhs, 1);
                    self.maybe_change(id, true)
                }
            };
            match next {
                Some(p) => id = p,
                None => return,
            }
        }
    }

    pub(crate) fn alloc_expert(&mut self) -> u32 {
        let x = Expert {
            fire_all: true,
            ..Expert::default()
        };
        if let Some(e) = self.free_experts.pop() {
            self.experts[e as usize] = x;
            e
        } else {
            self.experts.push(x);
            u32::try_from(self.experts.len() - 1).expect("expert count")
        }
    }

    fn free_expert(&mut self, e: u32) {
        let x = std::mem::take(&mut self.experts[e as usize]);
        for edge in &x.children {
            edge.index.set(NIL);
        }
        self.free_experts.push(e);
        drop(x);
    }

    fn call_edge(&mut self, e: u32, ci: usize) {
        let child = self.experts[e as usize].children[ci].child;
        let value = match &self.nodes[child as usize].slot {
            Slot::Value(v) => v.value_any(),
            Slot::Empty | Slot::Select(_) => None,
        };
        if let Some(v) = value {
            (self.experts[e as usize].children[ci].on_change)(v);
        }
    }

    fn run_edge_callback(&mut self, e: u32, ci: usize) {
        if !self.experts[e as usize].fire_all {
            self.call_edge(e, ci);
        }
    }

    fn notify_expert(&mut self, parent: Id, ci: u32) {
        if let Kind::Expert(e) = self.n(parent).kind {
            self.run_edge_callback(e, ci as usize);
        }
    }

    fn recompute_expert(&mut self, id: Id, e: u32) -> Option<Id> {
        if self.experts[e as usize].num_invalid > 0 {
            self.invalidate_node(id);
            self.propagate_invalidity();
            return None;
        }
        let x = &mut self.experts[e as usize];
        x.force_stale = false;
        if std::mem::take(&mut x.fire_all) {
            for ci in 0..self.experts[e as usize].children.len() {
                self.call_edge(e, ci);
            }
        }
        let changed = self.run_value(id, NIL);
        self.maybe_change(id, changed)
    }

    pub(crate) fn add_to_heap(&mut self, id: Id) {
        if self.is_necessary(id) && !self.n(id).in_heap() {
            self.recompute.add(&mut self.nodes, id);
        }
    }

    pub(crate) fn swap_children_except_in_kind(&mut self, parent: Id, c1: usize, c2: usize) {
        let Kind::Expert(e) = self.n(parent).kind else {
            unreachable!("swap on a node that is not an expert")
        };
        let (k1, k2) = {
            let x = &self.experts[e as usize];
            (x.children[c1].child, x.children[c2].child)
        };
        let p1 = self.n(parent).index_in_child[c1] as usize;
        let p2 = self.n(parent).index_in_child[c2] as usize;
        self.m(k1).index_in_parent[p1] = u32::try_from(c2).expect("child index");
        self.m(k2).index_in_parent[p2] = u32::try_from(c1).expect("child index");
        self.m(parent).index_in_child.swap(c1, c2);
    }

    fn notify_fold(&mut self, parent: Id, child: Id) {
        if !matches!(self.n(parent).kind, Kind::UnorderedArrayFold(_)) {
            return;
        }
        let Slot::Value(mut p) = std::mem::replace(&mut self.m(parent).slot, Slot::Empty) else {
            unreachable!("fold without a slot")
        };
        let c = self.n(child).value();
        p.child_changed(c.old_any(), c.value_any().expect("fold child has a value"));
        self.m(parent).slot = Slot::Value(p);
    }

    fn can_recompute_now(&self, node: Id, parent: Id) -> bool {
        let h = self.height(node);
        let p = self.n(parent);
        match &p.kind {
            Kind::Map(c) if c.get(1).is_none() => h > self.scope_height(p.created_in),
            Kind::BindLhsChange(_)
            | Kind::Freeze(_)
            | Kind::IfTestChange { .. }
            | Kind::JoinLhsChange { .. } => h > self.scope_height(p.created_in),
            Kind::BindMain(b) => h > self.height(self.binds[*b as usize].lhs_change),
            Kind::IfThenElse { test_change, .. } => h > self.height(*test_change),
            Kind::JoinMain { lhs_change, .. } => h > self.height(*lhs_change),
            Kind::Map(_) | Kind::ArrayFold(_) | Kind::UnorderedArrayFold(_) | Kind::Expert(_) => {
                false
            }
            Kind::Uninitialized | Kind::Invalid | Kind::Const | Kind::Var { .. } => {
                unreachable!("node without children as a parent")
            }
        }
    }

    fn maybe_change(&mut self, id: Id, changed: bool) -> Option<Id> {
        if !changed {
            return None;
        }
        let num = self.num;
        self.m(id).changed_at = num;
        self.stats.changed += 1;
        let handlers = self.n(id).handlers;
        if handlers > 0 {
            self.handle_after(id);
        }
        let mut next = None;
        let np = self.n(id).parents.len();
        if np >= 1 {
            for i in 1..np {
                let p = self.n(id).parents[i];
                self.notify_fold(p, id);
                self.notify_expert(p, self.n(id).index_in_parent[i]);
                if !self.n(p).in_heap() {
                    self.recompute.add(&mut self.nodes, p);
                }
            }
            let p = self.n(id).parents[0];
            self.notify_fold(p, id);
            self.notify_expert(p, self.n(id).index_in_parent[0]);
            if !self.n(p).in_heap() {
                if self.can_recompute_now(id, p) {
                    self.stats.recomputed_directly_because_one_child += 1;
                    next = Some(p);
                } else if self.height(p).unsigned_abs() as usize <= self.recompute.min_height() {
                    self.stats.recomputed_directly_because_min_height += 1;
                    next = Some(p);
                } else {
                    self.recompute.add(&mut self.nodes, p);
                }
            }
        }
        if handlers == 0
            && let Slot::Value(v) = &mut self.m(id).slot
        {
            v.clear_old();
        }
        next
    }

    pub(crate) fn set_now(&mut self, id: Id) {
        self.stats.var_sets += 1;
        let num = self.num;
        let Kind::Var { set_at } = &mut self.m(id).kind else {
            unreachable!("not a var")
        };
        if *set_at < num {
            *set_at = num;
            if self.is_necessary(id) && !self.n(id).in_heap() {
                self.recompute.add(&mut self.nodes, id);
            }
        }
    }

    pub(crate) fn add_handler(&mut self, id: Id, observer: bool) {
        if !observer {
            self.m(id).handlers += 1;
        }
        self.handle_after(id);
    }

    pub fn stabilize(&mut self) {
        self.ensure_not_stabilizing("stabilize");
        if let Err(p) = catch_unwind(AssertUnwindSafe(|| self.stabilize_inner())) {
            self.status = Status::Poisoned;
            resume_unwind(p);
        }
    }

    fn stabilize_inner(&mut self) {
        self.status = Status::Stabilizing;
        loop {
            self.collect_drops();
            self.add_new_observers();
            self.unlink_disallowed();
            if self.candidates.is_empty() {
                break;
            }
            self.free_candidates();
        }
        while self.recompute.len > 0 {
            let id = self.recompute.remove_min(&mut self.nodes);
            self.recompute(id);
        }
        self.num += 1;
        while let Some(id) = self.parked.pop() {
            self.m(id).value_mut().unpark();
            self.set_now(id);
        }
        while let Some(id) = self.handle_after.pop() {
            self.m(id).set(IN_HANDLE_AFTER, false);
            self.run.push(id);
        }
        self.status = Status::RunningOnUpdateHandlers;
        let now = self.num;
        while let Some(id) = self.run.pop() {
            let valid = self.is_valid(id);
            let necessary = self.is_necessary(id);
            let order = std::mem::take(&mut self.m(id).observers);
            let Slot::Value(mut v) = std::mem::replace(&mut self.m(id).slot, Slot::Empty) else {
                unreachable!("handlers on a node without a value")
            };
            let observers = &self.observers;
            v.run_handlers(valid, necessary, now, &order, &|o| {
                observers[o as usize].state == ObsState::InUse
            });
            v.clear_old();
            let n = self.m(id);
            n.slot = Slot::Value(v);
            n.observers = order;
        }
        self.status = Status::NotStabilizing;
        self.free_candidates();
    }

    fn collect_drops(&mut self) {
        loop {
            std::mem::swap(&mut self.drop_buf, &mut *self.drops.borrow_mut());
            if self.drop_buf.is_empty() {
                return;
            }
            for i in 0..self.drop_buf.len() {
                match self.drop_buf[i] {
                    Dropped::Node(id, gen_) => {
                        let n = self.m(id);
                        if n.gen_ == gen_ {
                            n.set(HANDLE_DROPPED, true);
                            self.candidates.push(id);
                        }
                    }
                    Dropped::Observer(o, gen_) => {
                        if self.observers[o as usize].gen_ == gen_ {
                            self.disallow(o);
                        }
                    }
                }
            }
            self.drop_buf.clear();
        }
    }

    fn disallow(&mut self, o: u32) {
        match self.observers[o as usize].state {
            ObsState::Disallowed | ObsState::Unlinked => {}
            ObsState::Created => {
                let node = self.observers[o as usize].node;
                self.m(node).value_mut().remove_observer_handlers(o);
                self.release_observer(o);
            }
            ObsState::InUse => {
                self.observers[o as usize].state = ObsState::Disallowed;
                self.disallowed.push(o);
            }
        }
    }

    fn release_observer(&mut self, o: u32) {
        let ob = &mut self.observers[o as usize];
        ob.state = ObsState::Unlinked;
        ob.gen_ = ob.gen_.wrapping_add(1);
        self.free_observers.push(o);
    }

    fn add_new_observers(&mut self) {
        while let Some(o) = self.new_observers.pop() {
            match self.observers[o as usize].state {
                ObsState::InUse | ObsState::Disallowed => unreachable!("new observer in use"),
                ObsState::Unlinked => {}
                ObsState::Created => {
                    self.observers[o as usize].state = ObsState::InUse;
                    let node = self.observers[o as usize].node;
                    let was_necessary = self.is_necessary(node);
                    let k = self.n(node).value().observer_handlers(o);
                    let n = self.m(node);
                    n.handlers += k;
                    n.observers.insert(0, o);
                    self.handle_after(node);
                    if !was_necessary {
                        self.became_necessary(node);
                    }
                }
            }
        }
    }

    fn unlink_disallowed(&mut self) {
        while let Some(o) = self.disallowed.pop() {
            let node = self.observers[o as usize].node;
            let n = self.m(node);
            n.observers.retain(|&x| x != o);
            let k = n.value_mut().remove_observer_handlers(o);
            n.handlers -= k;
            self.release_observer(o);
            self.check_if_unnecessary(node);
        }
    }

    fn free_candidates(&mut self) {
        while let Some(id) = self.candidates.pop() {
            let n = self.n(id);
            if n.has(HANDLE_DROPPED) && !n.has(IN_SCOPE | IN_HANDLE_AFTER) && !n.is_necessary() {
                let owned = n.owned;
                self.release(id);
                if owned != NIL {
                    self.release(owned);
                }
            }
        }
    }

    fn release(&mut self, id: Id) {
        if let Kind::Expert(e) = self.n(id).kind {
            self.free_expert(e);
        }
        let b = self.n(id).bind;
        if b != NIL {
            let mut r = std::mem::replace(&mut self.binds[b as usize].first_in_scope, NIL);
            while r != NIL {
                let n = self.m(r);
                let on_rhs = r;
                r = n.next_in_scope;
                n.next_in_scope = NIL;
                n.set(IN_SCOPE, false);
                if n.has(HANDLE_DROPPED) {
                    self.candidates.push(on_rhs);
                }
            }
            // Nodes still in this scope must not reach the ids once they are reused.
            let bind = &mut self.binds[b as usize];
            bind.main = NIL;
            bind.lhs_change = NIL;
            self.unref_bind(b);
        }
        if let Scope::Bind(s) = self.n(id).created_in {
            self.unref_bind(s);
        }
        let n = self.m(id);
        let gen_ = n.gen_.wrapping_add(1);
        let old = n.recycle(gen_, Scope::Top, Kind::Uninitialized, Slot::Empty);
        self.free.push(id);
        drop(old);
    }

    fn unref_bind(&mut self, b: u32) {
        let bind = &mut self.binds[b as usize];
        bind.refs -= 1;
        if bind.refs == 0 {
            self.free_binds.push(b);
        }
    }
}
