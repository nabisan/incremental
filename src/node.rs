use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

use crate::slot::ValueSlot;
use crate::state::State;

pub(crate) type Id = u32;
pub(crate) const NIL: Id = u32::MAX;
pub(crate) const NONE: i64 = -1;

pub(crate) const IN_SCOPE: u8 = 1;
pub(crate) const IN_HANDLE_AFTER: u8 = 2;
pub(crate) const FORCE_NECESSARY: u8 = 4;
pub(crate) const HANDLE_DROPPED: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    Top,
    Bind(u32),
}

#[derive(Debug)]
pub(crate) struct Kids {
    near: [Id; 2],
    far: Box<[Id]>,
}

impl Kids {
    pub(crate) fn new(ids: &[Id]) -> Kids {
        match *ids {
            [a] => Kids::near(a, NIL),
            [a, b] => Kids::near(a, b),
            _ => Kids::many(ids.into()),
        }
    }

    fn near(a: Id, b: Id) -> Kids {
        Kids {
            near: [a, b],
            far: Box::default(),
        }
    }

    pub(crate) fn many(far: Box<[Id]>) -> Kids {
        Kids {
            near: [NIL; 2],
            far,
        }
    }

    pub(crate) fn get(&self, i: usize) -> Option<Id> {
        if self.far.is_empty() {
            self.near.get(i).copied().filter(|&c| c != NIL)
        } else {
            self.far.get(i).copied()
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Id> {
        (0..).map_while(|i| self.get(i))
    }
}

#[derive(Debug)]
pub(crate) enum Kind {
    Uninitialized,
    Invalid,
    Const,
    Var { set_at: i64 },
    Map(Kids),
    ArrayFold(Kids),
    UnorderedArrayFold(Kids),
    Freeze(Id),
    BindLhsChange(u32),
    BindMain(u32),
    IfTestChange { test: Id, main: Id },
    IfThenElse { test_change: Id, branch: Id },
    JoinLhsChange { lhs: Id, main: Id },
    JoinMain { lhs_change: Id, rhs: Id },
    Expert(u32),
}

pub(crate) type Select = Box<dyn FnMut(&mut State) -> Id>;

pub(crate) enum Slot {
    Empty,
    Value(Box<dyn ValueSlot>),
    Select(Select),
}

pub(crate) type OnChange = Box<dyn FnMut(&dyn Any)>;

pub(crate) struct Edge {
    pub(crate) child: Id,
    pub(crate) index: Rc<Cell<u32>>,
    pub(crate) on_change: OnChange,
}

#[derive(Default)]
pub(crate) struct Expert {
    pub(crate) children: Vec<Edge>,
    pub(crate) force_stale: bool,
    pub(crate) num_invalid: u32,
    pub(crate) fire_all: bool,
}

#[derive(Debug)]
pub(crate) struct Bind {
    pub(crate) lhs: Id,
    pub(crate) lhs_change: Id,
    pub(crate) main: Id,
    pub(crate) rhs: Id,
    pub(crate) first_in_scope: Id,
    pub(crate) refs: u32,
}

pub(crate) struct Node {
    pub(crate) gen_: u32,
    pub(crate) height: i32,
    pub(crate) recomputed_at: i64,
    pub(crate) changed_at: i64,
    pub(crate) parents: Vec<Id>,
    pub(crate) index_in_parent: Vec<u32>,
    pub(crate) index_in_child: Vec<u32>,
    pub(crate) created_in: Scope,
    pub(crate) next_in_scope: Id,
    pub(crate) heap_height: i32,
    pub(crate) heap_prev: Id,
    pub(crate) heap_next: Id,
    pub(crate) adjust_height: i32,
    pub(crate) adjust_next: Id,
    pub(crate) observers: Vec<u32>,
    pub(crate) handlers: u32,
    pub(crate) flags: u8,
    pub(crate) owned: Id,
    pub(crate) bind: u32,
    pub(crate) kind: Kind,
    pub(crate) slot: Slot,
}

impl Node {
    pub(crate) fn new(gen_: u32, created_in: Scope, kind: Kind, slot: Slot) -> Node {
        Node {
            gen_,
            height: -1,
            recomputed_at: NONE,
            changed_at: NONE,
            parents: Vec::new(),
            index_in_parent: Vec::new(),
            index_in_child: Vec::new(),
            created_in,
            next_in_scope: NIL,
            heap_height: -1,
            heap_prev: NIL,
            heap_next: NIL,
            adjust_height: -1,
            adjust_next: NIL,
            observers: Vec::new(),
            handlers: 0,
            flags: 0,
            owned: NIL,
            bind: NIL,
            kind,
            slot,
        }
    }

    pub(crate) fn recycle(&mut self, gen_: u32, created_in: Scope, kind: Kind, slot: Slot) -> Node {
        let mut n = Node::new(gen_, created_in, kind, slot);
        for (to, from) in [
            (&mut n.parents, &mut self.parents),
            (&mut n.index_in_parent, &mut self.index_in_parent),
            (&mut n.index_in_child, &mut self.index_in_child),
            (&mut n.observers, &mut self.observers),
        ] {
            std::mem::swap(to, from);
            to.clear();
        }
        std::mem::replace(self, n)
    }

    pub(crate) fn is_valid(&self) -> bool {
        !matches!(self.kind, Kind::Invalid)
    }

    pub(crate) fn is_necessary(&self) -> bool {
        !self.parents.is_empty()
            || !self.observers.is_empty()
            || matches!(self.kind, Kind::Freeze(_))
            || self.has(FORCE_NECESSARY)
    }

    pub(crate) fn has(&self, f: u8) -> bool {
        self.flags & f != 0
    }

    pub(crate) fn set(&mut self, f: u8, on: bool) {
        if on {
            self.flags |= f;
        } else {
            self.flags &= !f;
        }
    }

    pub(crate) fn in_heap(&self) -> bool {
        self.heap_height >= 0
    }

    pub(crate) fn value(&self) -> &dyn ValueSlot {
        match &self.slot {
            Slot::Value(v) => v.as_ref(),
            Slot::Empty | Slot::Select(_) => unreachable!("node has no value"),
        }
    }

    pub(crate) fn value_mut(&mut self) -> &mut dyn ValueSlot {
        match &mut self.slot {
            Slot::Value(v) => v.as_mut(),
            Slot::Empty | Slot::Select(_) => unreachable!("node has no value"),
        }
    }
}
