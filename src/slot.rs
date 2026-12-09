use std::any::Any;
use std::fmt;

use crate::handle::Incr;
use crate::node::Id;
use crate::state::State;

type Compare<T> = Box<dyn Fn(&T, &T) -> bool>;
type UpdateFn<A, T> = Box<dyn FnMut(T, &A, &A) -> T>;
pub(crate) type NodeHandler<T> = Box<dyn FnMut(NodeUpdate<'_, T>)>;
pub(crate) type ObserverHandler<T> = Box<dyn FnMut(Update<'_, T>)>;

pub enum Cutoff<T> {
    Never,
    Always,
    Equal(fn(&T, &T) -> bool),
    Custom(Compare<T>),
}

impl<T: PartialEq> Cutoff<T> {
    pub fn equal() -> Cutoff<T> {
        Cutoff::Equal(T::eq)
    }
}

impl<T> Cutoff<T> {
    fn should_cutoff(&self, old: &T, new: &T) -> bool {
        match self {
            Cutoff::Never => false,
            Cutoff::Always => true,
            Cutoff::Equal(f) => f(old, new),
            Cutoff::Custom(f) => f(old, new),
        }
    }
}

impl<T> fmt::Debug for Cutoff<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Cutoff::Never => "Never",
            Cutoff::Always => "Always",
            Cutoff::Equal(_) => "Equal",
            Cutoff::Custom(_) => "Custom",
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Update<'a, T> {
    Initialized(&'a T),
    Changed(&'a T, &'a T),
    Invalidated,
}

#[derive(Debug, PartialEq, Eq)]
pub enum NodeUpdate<'a, T> {
    Necessary(&'a T),
    Changed(&'a T, &'a T),
    Invalidated,
    Unnecessary,
}

type Fold<A, T> = Box<dyn FnMut(T, &A) -> T>;

pub enum FoldUpdate<A, T> {
    FInverse(Fold<A, T>),
    Update(UpdateFn<A, T>),
}

impl<A, T> fmt::Debug for FoldUpdate<A, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FoldUpdate::FInverse(_) => "FInverse",
            FoldUpdate::Update(_) => "Update",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Necessary,
    Changed,
    Invalidated,
    Unnecessary,
}

enum HandlerFn<T> {
    Node(NodeHandler<T>),
    Observer(u32, ObserverHandler<T>),
}

struct Handler<T> {
    f: HandlerFn<T>,
    prev: Option<Event>,
    created_at: i64,
}

impl<T> Handler<T> {
    fn run(&mut self, ev: Event, value: Option<&T>, old: Option<&T>, now: i64) {
        if self.created_at >= now {
            return;
        }
        let ev = match (self.prev, ev) {
            (Some(Event::Invalidated), _)
            | (Some(Event::Changed | Event::Necessary), Event::Necessary)
            | (Some(Event::Unnecessary), Event::Unnecessary) => return,
            (None | Some(Event::Unnecessary), Event::Changed) => Event::Necessary,
            (_, ev) => ev,
        };
        self.prev = Some(ev);
        let v = || value.expect("necessary node has a value");
        match &mut self.f {
            HandlerFn::Node(f) => f(match ev {
                Event::Necessary => NodeUpdate::Necessary(v()),
                Event::Changed => NodeUpdate::Changed(old.expect("old value"), v()),
                Event::Invalidated => NodeUpdate::Invalidated,
                Event::Unnecessary => NodeUpdate::Unnecessary,
            }),
            HandlerFn::Observer(_, f) => f(match ev {
                Event::Necessary => Update::Initialized(v()),
                Event::Changed => Update::Changed(old.expect("old value"), v()),
                Event::Invalidated => Update::Invalidated,
                Event::Unnecessary => unreachable!("observed node is necessary"),
            }),
        }
    }
}

pub(crate) trait Folder<T> {
    fn compute(&mut self, s: &State) -> T;
    fn child_changed(&mut self, old: Option<&dyn Any>, new: &dyn Any);
    fn force_full(&mut self);
}

pub(crate) struct Unordered<A, T> {
    pub(crate) children: Vec<Incr<A>>,
    pub(crate) init: T,
    pub(crate) f: Fold<A, T>,
    pub(crate) update: FoldUpdate<A, T>,
    pub(crate) every: usize,
    pub(crate) acc: Option<T>,
    pub(crate) changes: usize,
}

impl<A: 'static, T: Clone> Folder<T> for Unordered<A, T> {
    fn compute(&mut self, s: &State) -> T {
        if self.changes == self.every {
            self.changes = 0;
            let mut acc = self.init.clone();
            for c in &self.children {
                acc = (self.f)(acc, s.get(c));
            }
            self.acc = Some(acc);
        }
        self.acc.clone().expect("fold value")
    }

    fn child_changed(&mut self, old: Option<&dyn Any>, new: &dyn Any) {
        if self.changes < self.every - 1 {
            self.changes += 1;
            let old = old.expect("fold child had a value");
            let old = old.downcast_ref::<A>().expect("child type");
            let new = new.downcast_ref::<A>().expect("child type");
            let acc = self.acc.take().expect("fold value");
            self.acc = Some(match &mut self.update {
                FoldUpdate::FInverse(inv) => (self.f)(inv(acc, old), new),
                FoldUpdate::Update(u) => u(acc, old, new),
            });
        } else if self.changes < self.every {
            self.force_full();
        }
    }

    fn force_full(&mut self) {
        self.acc = None;
        self.changes = self.every;
    }
}

pub(crate) enum Compute<T> {
    Var {
        latest: Option<T>,
        during: Option<T>,
    },
    Const(Option<T>),
    Map(Box<dyn FnMut(&State) -> T>),
    Copy(fn(&T) -> T),
    Freeze {
        copy: fn(&T) -> T,
        when: Box<dyn FnMut(&T) -> bool>,
        _child: Incr<T>,
        froze: bool,
    },
    Fold(Box<dyn Folder<T>>),
    Expert(Box<dyn FnMut(&mut State) -> T>),
}

pub(crate) struct TypedSlot<T> {
    pub(crate) value: Option<T>,
    old: Option<T>,
    pub(crate) cutoff: Cutoff<T>,
    pub(crate) compute: Compute<T>,
    handlers: Vec<Handler<T>>,
}

impl<T> TypedSlot<T> {
    pub(crate) fn new(compute: Compute<T>) -> TypedSlot<T> {
        TypedSlot {
            value: None,
            old: None,
            cutoff: Cutoff::Never,
            compute,
            handlers: Vec::new(),
        }
    }

    pub(crate) fn var_latest(&self) -> Option<&T> {
        match &self.compute {
            Compute::Var { latest, .. } => latest.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn var_set(&mut self, v: T) {
        if let Compute::Var { latest, .. } = &mut self.compute {
            *latest = Some(v);
        }
    }

    pub(crate) fn var_park(&mut self, v: T) -> bool {
        let Compute::Var { during, .. } = &mut self.compute else {
            unreachable!("not a var")
        };
        during.replace(v).is_none()
    }

    pub(crate) fn add_node_handler(&mut self, f: NodeHandler<T>, now: i64) {
        self.handlers.push(Handler {
            f: HandlerFn::Node(f),
            prev: None,
            created_at: now,
        });
    }

    pub(crate) fn add_observer_handler(&mut self, o: u32, f: ObserverHandler<T>, now: i64) {
        self.handlers.push(Handler {
            f: HandlerFn::Observer(o, f),
            prev: None,
            created_at: now,
        });
    }
}

pub(crate) trait ValueSlot {
    fn recompute(&mut self, s: &mut State, child: Id) -> bool;
    fn froze(&self) -> bool;
    fn become_const(&mut self);
    fn child_changed(&mut self, old: Option<&dyn Any>, new: &dyn Any);
    fn force_full_compute(&mut self);
    fn old_any(&self) -> Option<&dyn Any>;
    fn value_any(&self) -> Option<&dyn Any>;
    fn clear_old(&mut self);
    fn invalidate(&mut self);
    fn unpark(&mut self);
    fn run_handlers(
        &mut self,
        valid: bool,
        necessary: bool,
        now: i64,
        observers: &[u32],
        in_use: &dyn Fn(u32) -> bool,
    );
    fn observer_handlers(&self, o: u32) -> u32;
    fn remove_observer_handlers(&mut self, o: u32) -> u32;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: 'static> ValueSlot for TypedSlot<T> {
    fn recompute(&mut self, s: &mut State, child: Id) -> bool {
        let new = match &mut self.compute {
            Compute::Var { latest, .. } => latest.take().expect("var was set"),
            Compute::Const(v) => v.take().expect("const computes once"),
            Compute::Map(f) => f(s),
            Compute::Copy(copy) => copy(s.value_at(child)),
            Compute::Freeze {
                copy, when, froze, ..
            } => {
                let v = copy(s.value_at(child));
                *froze = when(&v);
                v
            }
            Compute::Fold(f) => f.compute(s),
            Compute::Expert(f) => f(s),
        };
        match &self.value {
            Some(old) if self.cutoff.should_cutoff(old, &new) => {
                if let Compute::Var { latest, .. } = &mut self.compute {
                    *latest = Some(new);
                }
                false
            }
            _ => {
                self.old = self.value.replace(new);
                true
            }
        }
    }

    fn froze(&self) -> bool {
        matches!(self.compute, Compute::Freeze { froze: true, .. })
    }

    fn become_const(&mut self) {
        self.compute = Compute::Const(None);
    }

    fn child_changed(&mut self, old: Option<&dyn Any>, new: &dyn Any) {
        let Compute::Fold(f) = &mut self.compute else {
            unreachable!("child_changed on a node that is not an unordered fold")
        };
        f.child_changed(old, new);
    }

    fn force_full_compute(&mut self) {
        if let Compute::Fold(f) = &mut self.compute {
            f.force_full();
        }
    }

    fn old_any(&self) -> Option<&dyn Any> {
        self.old.as_ref().map(|v| v as &dyn Any)
    }

    fn value_any(&self) -> Option<&dyn Any> {
        self.value.as_ref().map(|v| v as &dyn Any)
    }

    fn clear_old(&mut self) {
        self.old = None;
    }

    fn invalidate(&mut self) {
        self.value = None;
        self.old = None;
        self.compute = Compute::Const(None);
    }

    fn unpark(&mut self) {
        if let Compute::Var { latest, during } = &mut self.compute {
            *latest = during.take();
        }
    }

    fn run_handlers(
        &mut self,
        valid: bool,
        necessary: bool,
        now: i64,
        observers: &[u32],
        in_use: &dyn Fn(u32) -> bool,
    ) {
        let ev = if !valid {
            Event::Invalidated
        } else if !necessary {
            Event::Unnecessary
        } else if self.old.is_some() {
            Event::Changed
        } else {
            Event::Necessary
        };
        let (value, old) = (self.value.as_ref(), self.old.as_ref());
        for h in self.handlers.iter_mut().rev() {
            if matches!(h.f, HandlerFn::Node(_)) {
                h.run(ev, value, old, now);
            }
        }
        for &o in observers {
            for h in self.handlers.iter_mut().rev() {
                if matches!(h.f, HandlerFn::Observer(x, _) if x == o) && in_use(o) {
                    h.run(ev, value, old, now);
                }
            }
        }
    }

    fn observer_handlers(&self, o: u32) -> u32 {
        let n = self
            .handlers
            .iter()
            .filter(|h| matches!(h.f, HandlerFn::Observer(x, _) if x == o))
            .count();
        u32::try_from(n).expect("handler count")
    }

    fn remove_observer_handlers(&mut self, o: u32) -> u32 {
        let n = self.observer_handlers(o);
        self.handlers
            .retain(|h| !matches!(h.f, HandlerFn::Observer(x, _) if x == o));
        n
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
