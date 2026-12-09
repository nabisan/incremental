use std::any::Any;
use std::cell::Cell;
use std::fmt;
use std::rc::Rc;

use crate::handle::Incr;
use crate::node::{Edge, Id, Kind, NIL, Slot};
use crate::slot::{Compute, TypedSlot};
use crate::state::State;

pub struct Node<T> {
    watch: Incr<T>,
}

impl<T> Node<T> {
    pub fn watch(&self) -> Incr<T> {
        self.watch.clone()
    }
}

impl<T> Node<T> {
    pub fn downgrade(&self) -> Weak<T> {
        Weak {
            watch: self.watch.downgrade(),
        }
    }
}

pub struct Weak<T> {
    watch: crate::handle::Weak<T>,
}

impl<T> Weak<T> {
    pub fn upgrade(&self) -> Option<Node<T>> {
        self.watch.upgrade().map(|watch| Node { watch })
    }
}

impl<T> Clone for Weak<T> {
    fn clone(&self) -> Weak<T> {
        Weak {
            watch: self.watch.clone(),
        }
    }
}

impl<T> fmt::Debug for Weak<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("expert::Weak").field(&self.watch).finish()
    }
}

impl<T> Clone for Node<T> {
    fn clone(&self) -> Node<T> {
        Node {
            watch: self.watch.clone(),
        }
    }
}

impl<T> fmt::Debug for Node<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("expert::Node").field(&self.watch).finish()
    }
}

pub struct Dep {
    node: Id,
    index: Rc<Cell<u32>>,
}

impl Dep {
    pub fn is_attached(&self) -> bool {
        self.index.get() != NIL
    }
}

impl fmt::Debug for Dep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("expert::Dep")
            .field("attached", &self.is_attached())
            .finish()
    }
}

enum Target {
    Expert(u32),
    Invalid,
}

impl State {
    fn target(&self, id: Id, name: &str) -> Target {
        match self.n(id).kind {
            Kind::Expert(e) => Target::Expert(e),
            Kind::Invalid => Target::Invalid,
            _ => panic!("{name}: not an expert node"),
        }
    }

    pub fn expert<T: 'static>(&mut self, f: impl FnMut(&mut State) -> T + 'static) -> Node<T> {
        let scope = self.scope;
        let e = self.alloc_expert();
        let slot = Slot::Value(Box::new(TypedSlot::new(Compute::Expert(Box::new(f)))));
        let (id, gen_) = self.alloc(scope, Kind::Expert(e), slot);
        Node {
            watch: Incr::new(id, gen_, &self.drops),
        }
    }

    pub fn add_dependency<T, C: 'static>(
        &mut self,
        node: &Node<T>,
        child: &Incr<C>,
        mut on_change: impl FnMut(&C) + 'static,
    ) -> Dep {
        let id = node.watch.id();
        let Target::Expert(e) = self.target(id, "add_dependency") else {
            return Dep {
                node: id,
                index: Rc::new(Cell::new(NIL)),
            };
        };
        assert!(child.id() != id, "adding edge made graph cyclic");
        let x = &mut self.experts[e as usize];
        let ci = x.children.len();
        let index = Rc::new(Cell::new(u32::try_from(ci).expect("child index")));
        let keep = child.clone();
        x.children.push(Edge {
            child: child.id(),
            index: Rc::clone(&index),
            on_change: Box::new(move |v: &dyn Any| {
                let _ = &keep;
                on_change(v.downcast_ref::<C>().expect("dependency value type"));
            }),
        });
        x.force_stale = true;
        if self.is_necessary(id) {
            self.add_parent(child.id(), id, ci);
            self.add_to_heap(id);
        }
        Dep { node: id, index }
    }

    pub fn remove_dependency<T>(&mut self, node: &Node<T>, dep: &Dep) {
        let id = node.watch.id();
        let Target::Expert(e) = self.target(id, "remove_dependency") else {
            return;
        };
        assert!(
            dep.node == id,
            "remove_dependency: dependency of another node"
        );
        let ci = dep.index.get();
        assert!(ci != NIL, "remove_dependency: dependency is not attached");
        let ci = ci as usize;
        let last = self.experts[e as usize].children.len() - 1;
        let necessary = self.is_necessary(id);
        if ci != last {
            if necessary {
                self.swap_children_except_in_kind(id, ci, last);
            }
            let x = &mut self.experts[e as usize];
            x.children.swap(ci, last);
            x.children[ci]
                .index
                .set(u32::try_from(ci).expect("child index"));
        }
        let x = &mut self.experts[e as usize];
        let edge = x.children.pop().expect("expert child");
        edge.index.set(NIL);
        x.force_stale = true;
        if necessary {
            self.remove_edge(edge.child, id, last);
            self.check_if_unnecessary(edge.child);
            self.add_to_heap(id);
            if !self.is_valid(edge.child) {
                self.experts[e as usize].num_invalid -= 1;
            }
        }
        drop(edge);
    }

    pub fn make_stale<T>(&mut self, node: &Node<T>) {
        let id = node.watch.id();
        let Target::Expert(e) = self.target(id, "make_stale") else {
            return;
        };
        let x = &mut self.experts[e as usize];
        if !x.force_stale {
            x.force_stale = true;
            self.add_to_heap(id);
        }
    }

    pub fn invalidate<T>(&mut self, node: &Node<T>) {
        let id = node.watch.id();
        if let Target::Expert(_) = self.target(id, "invalidate") {
            self.invalidate_node(id);
            self.propagate_invalidity();
        }
    }
}
