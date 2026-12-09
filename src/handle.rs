use std::cell::RefCell;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;

use crate::node::Id;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Dropped {
    Node(Id, u32),
    Observer(u32, u32),
}

pub(crate) type Drops = Rc<RefCell<Vec<Dropped>>>;

struct Handle {
    what: Dropped,
    drops: Drops,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.drops.borrow_mut().push(self.what);
    }
}

pub struct Incr<T> {
    id: Id,
    gen_: u32,
    h: Rc<Handle>,
    _t: PhantomData<fn() -> T>,
}

impl<T> Incr<T> {
    pub(crate) fn new(id: Id, gen_: u32, drops: &Drops) -> Incr<T> {
        Incr {
            id,
            gen_,
            h: Rc::new(Handle {
                what: Dropped::Node(id, gen_),
                drops: drops.clone(),
            }),
            _t: PhantomData,
        }
    }

    pub(crate) fn id(&self) -> Id {
        self.id
    }
}

impl<T> Clone for Incr<T> {
    fn clone(&self) -> Incr<T> {
        Incr {
            id: self.id,
            gen_: self.gen_,
            h: self.h.clone(),
            _t: PhantomData,
        }
    }
}

impl<T> Incr<T> {
    pub fn downgrade(&self) -> Weak<T> {
        Weak {
            id: self.id,
            gen_: self.gen_,
            h: Rc::downgrade(&self.h),
            _t: PhantomData,
        }
    }
}

pub struct Weak<T> {
    id: Id,
    gen_: u32,
    h: std::rc::Weak<Handle>,
    _t: PhantomData<fn() -> T>,
}

impl<T> Weak<T> {
    pub fn upgrade(&self) -> Option<Incr<T>> {
        self.h.upgrade().map(|h| Incr {
            id: self.id,
            gen_: self.gen_,
            h,
            _t: PhantomData,
        })
    }
}

impl<T> Clone for Weak<T> {
    fn clone(&self) -> Weak<T> {
        Weak {
            id: self.id,
            gen_: self.gen_,
            h: self.h.clone(),
            _t: PhantomData,
        }
    }
}

impl<T> fmt::Debug for Weak<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "weak n{}", self.id)
    }
}

impl<T> PartialEq for Incr<T> {
    fn eq(&self, other: &Incr<T>) -> bool {
        self.id == other.id && self.gen_ == other.gen_
    }
}

impl<T> Eq for Incr<T> {}

impl<T> fmt::Debug for Incr<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "n{}", self.id)
    }
}

pub struct Var<T> {
    pub(crate) watch: Incr<T>,
}

impl<T> Var<T> {
    pub fn watch(&self) -> Incr<T> {
        self.watch.clone()
    }
}

impl<T> Clone for Var<T> {
    fn clone(&self) -> Var<T> {
        Var {
            watch: self.watch.clone(),
        }
    }
}

impl<T> fmt::Debug for Var<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "var {:?}", self.watch)
    }
}

pub struct Observer<T> {
    pub(crate) id: u32,
    pub(crate) node: Incr<T>,
    h: Rc<Handle>,
}

impl<T> Observer<T> {
    pub(crate) fn new(id: u32, gen_: u32, node: Incr<T>, drops: &Drops) -> Observer<T> {
        Observer {
            id,
            node,
            h: Rc::new(Handle {
                what: Dropped::Observer(id, gen_),
                drops: drops.clone(),
            }),
        }
    }

    pub fn observing(&self) -> Incr<T> {
        self.node.clone()
    }
}

impl<T> Clone for Observer<T> {
    fn clone(&self) -> Observer<T> {
        Observer {
            id: self.id,
            node: self.node.clone(),
            h: self.h.clone(),
        }
    }
}

impl<T> fmt::Debug for Observer<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "observer {} of {:?}", self.id, self.node)
    }
}
