use crate::handle::{Incr, Observer, Var};
use crate::node::{Kids, Kind, NIL, Scope, Slot};
use crate::slot::{Compute, Cutoff, FoldUpdate, NodeUpdate, TypedSlot, Unordered, Update};
use crate::state::{ObsState, State, Status};

fn value<T: 'static>(compute: Compute<T>) -> Slot {
    Slot::Value(Box::new(TypedSlot::new(compute)))
}

impl State {
    fn node<T: 'static>(&mut self, scope: Scope, kind: Kind, slot: Slot) -> Incr<T> {
        let (id, gen_) = self.alloc(scope, kind, slot);
        Incr::new(id, gen_, &self.drops)
    }

    pub(crate) fn get<T: 'static>(&self, x: &Incr<T>) -> &T {
        self.value_at(x.id())
    }

    pub fn var<T: 'static>(&mut self, v: T) -> Var<T> {
        let num = self.num;
        let watch = self.node(
            Scope::Top,
            Kind::Var { set_at: num },
            value(Compute::Var {
                latest: Some(v),
                during: None,
            }),
        );
        Var { watch }
    }

    pub fn constant<T: 'static>(&mut self, v: T) -> Incr<T> {
        let scope = self.scope;
        self.node(scope, Kind::Const, value(Compute::Const(Some(v))))
    }

    pub fn map<A: 'static, T: 'static>(
        &mut self,
        a: &Incr<A>,
        mut f: impl FnMut(&A) -> T + 'static,
    ) -> Incr<T> {
        let (scope, ids, a) = (self.scope, Kids::new(&[a.id()]), a.clone());
        self.node(
            scope,
            Kind::Map(ids),
            value(Compute::Map(Box::new(move |s: &State| f(s.get(&a))))),
        )
    }

    pub fn map2<A: 'static, B: 'static, T: 'static>(
        &mut self,
        a: &Incr<A>,
        b: &Incr<B>,
        mut f: impl FnMut(&A, &B) -> T + 'static,
    ) -> Incr<T> {
        let ids = Kids::new(&[a.id(), b.id()]);
        let (scope, a, b) = (self.scope, a.clone(), b.clone());
        self.node(
            scope,
            Kind::Map(ids),
            value(Compute::Map(Box::new(move |s: &State| {
                f(s.get(&a), s.get(&b))
            }))),
        )
    }

    pub fn map3<A: 'static, B: 'static, C: 'static, T: 'static>(
        &mut self,
        a: &Incr<A>,
        b: &Incr<B>,
        c: &Incr<C>,
        mut f: impl FnMut(&A, &B, &C) -> T + 'static,
    ) -> Incr<T> {
        let ids = Kids::new(&[a.id(), b.id(), c.id()]);
        let (scope, a, b, c) = (self.scope, a.clone(), b.clone(), c.clone());
        self.node(
            scope,
            Kind::Map(ids),
            value(Compute::Map(Box::new(move |s: &State| {
                f(s.get(&a), s.get(&b), s.get(&c))
            }))),
        )
    }

    pub fn map4<A: 'static, B: 'static, C: 'static, D: 'static, T: 'static>(
        &mut self,
        n1: &Incr<A>,
        n2: &Incr<B>,
        n3: &Incr<C>,
        n4: &Incr<D>,
        mut f: impl FnMut(&A, &B, &C, &D) -> T + 'static,
    ) -> Incr<T> {
        let ids = Kids::new(&[n1.id(), n2.id(), n3.id(), n4.id()]);
        let (n1, n2, n3, n4) = (n1.clone(), n2.clone(), n3.clone(), n4.clone());
        let scope = self.scope;
        self.node(
            scope,
            Kind::Map(ids),
            value(Compute::Map(Box::new(move |s: &State| {
                f(s.get(&n1), s.get(&n2), s.get(&n3), s.get(&n4))
            }))),
        )
    }

    pub fn both<A: Clone + 'static, B: Clone + 'static>(
        &mut self,
        a: &Incr<A>,
        b: &Incr<B>,
    ) -> Incr<(A, B)> {
        self.map2(a, b, |a, b| (a.clone(), b.clone()))
    }

    pub fn bind<A: 'static, T: Clone + 'static>(
        &mut self,
        lhs: &Incr<A>,
        mut f: impl FnMut(&mut State, &A) -> Incr<T> + 'static,
    ) -> Incr<T> {
        let scope = self.scope;
        let b = self.alloc_bind(lhs.id());
        let lhs = lhs.clone();
        let mut _rhs: Option<Incr<T>> = None;
        let select = Box::new(move |s: &mut State| {
            let id = lhs.id();
            let v = s.typed_mut::<A>(id).value.take().expect("bind lhs value");
            let r = f(s, &v);
            s.typed_mut::<A>(id).value = Some(v);
            let rid = r.id();
            _rhs = Some(r);
            rid
        });
        let (lc, _) = self.alloc(scope, Kind::BindLhsChange(b), Slot::Select(select));
        let main = self.node::<T>(scope, Kind::BindMain(b), value(Compute::Copy(T::clone)));
        let bind = &mut self.binds[b as usize];
        bind.lhs_change = lc;
        bind.main = main.id();
        let n = self.m(main.id());
        n.owned = lc;
        n.bind = b;
        main
    }

    pub fn bind2<A: Clone + 'static, B: Clone + 'static, T: Clone + 'static>(
        &mut self,
        a: &Incr<A>,
        b: &Incr<B>,
        mut f: impl FnMut(&mut State, &A, &B) -> Incr<T> + 'static,
    ) -> Incr<T> {
        let ab = self.both(a, b);
        self.bind(&ab, move |s, (a, b)| f(s, a, b))
    }

    pub fn join<T: Clone + 'static>(&mut self, lhs: &Incr<Incr<T>>) -> Incr<T> {
        let scope = self.scope;
        let l = lhs.clone();
        let mut _rhs: Option<Incr<T>> = None;
        let select = Box::new(move |s: &mut State| {
            let r = s.get(&l).clone();
            let rid = r.id();
            _rhs = Some(r);
            rid
        });
        let (lc, _) = self.alloc(
            scope,
            Kind::JoinLhsChange {
                lhs: lhs.id(),
                main: NIL,
            },
            Slot::Select(select),
        );
        let main = self.node::<T>(
            scope,
            Kind::JoinMain {
                lhs_change: lc,
                rhs: NIL,
            },
            value(Compute::Copy(T::clone)),
        );
        if let Kind::JoinLhsChange { main: m, .. } = &mut self.m(lc).kind {
            *m = main.id();
        }
        self.m(main.id()).owned = lc;
        main
    }

    pub fn if_<T: Clone + 'static>(
        &mut self,
        test: &Incr<bool>,
        then_: &Incr<T>,
        else_: &Incr<T>,
    ) -> Incr<T> {
        let scope = self.scope;
        let (t, a, b) = (test.clone(), then_.clone(), else_.clone());
        let select = Box::new(move |s: &mut State| if *s.get(&t) { a.id() } else { b.id() });
        let (tc, _) = self.alloc(
            scope,
            Kind::IfTestChange {
                test: test.id(),
                main: NIL,
            },
            Slot::Select(select),
        );
        let main = self.node::<T>(
            scope,
            Kind::IfThenElse {
                test_change: tc,
                branch: NIL,
            },
            value(Compute::Copy(T::clone)),
        );
        if let Kind::IfTestChange { main: m, .. } = &mut self.m(tc).kind {
            *m = main.id();
        }
        self.m(main.id()).owned = tc;
        main
    }

    pub fn freeze<T: Clone + 'static>(
        &mut self,
        child: &Incr<T>,
        only_freeze_when: impl FnMut(&T) -> bool + 'static,
    ) -> Incr<T> {
        let x = self.node::<T>(
            Scope::Top,
            Kind::Freeze(child.id()),
            value(Compute::Freeze {
                copy: T::clone,
                when: Box::new(only_freeze_when),
                _child: child.clone(),
                froze: false,
            }),
        );
        self.became_necessary(x.id());
        x
    }

    pub fn array_fold<A: 'static, T: Clone + 'static>(
        &mut self,
        children: &[Incr<A>],
        init: T,
        mut f: impl FnMut(T, &A) -> T + 'static,
    ) -> Incr<T> {
        if children.is_empty() {
            return self.constant(init);
        }
        let scope = self.scope;
        let ids = Kids::many(children.iter().map(Incr::id).collect());
        let kids = children.to_vec();
        self.node(
            scope,
            Kind::ArrayFold(ids),
            value(Compute::Map(Box::new(move |s: &State| {
                let mut acc = init.clone();
                for c in &kids {
                    acc = f(acc, s.get(c));
                }
                acc
            }))),
        )
    }

    pub fn all<A: Clone + 'static>(&mut self, children: &[Incr<A>]) -> Incr<Vec<A>> {
        self.array_fold(children, Vec::new(), |mut v, a| {
            v.push(a.clone());
            v
        })
    }

    pub fn unordered_array_fold<A: 'static, T: Clone + 'static>(
        &mut self,
        children: &[Incr<A>],
        init: T,
        f: impl FnMut(T, &A) -> T + 'static,
        update: FoldUpdate<A, T>,
        full_compute_every_n_changes: usize,
    ) -> Incr<T> {
        if children.is_empty() {
            return self.constant(init);
        }
        assert!(
            full_compute_every_n_changes > 0,
            "unordered_array_fold got non-positive full_compute_every_n_changes"
        );
        let scope = self.scope;
        let ids = Kids::many(children.iter().map(Incr::id).collect());
        let fold = Unordered {
            children: children.to_vec(),
            init,
            f: Box::new(f),
            update,
            every: full_compute_every_n_changes,
            acc: None,
            changes: full_compute_every_n_changes,
        };
        self.node(
            scope,
            Kind::UnorderedArrayFold(ids),
            value(Compute::Fold(Box::new(fold))),
        )
    }

    pub fn sum<A: 'static, T: Clone + 'static>(
        &mut self,
        children: &[Incr<A>],
        zero: T,
        add: impl FnMut(T, &A) -> T + 'static,
        sub: impl FnMut(T, &A) -> T + 'static,
    ) -> Incr<T> {
        self.unordered_array_fold(
            children,
            zero,
            add,
            FoldUpdate::FInverse(Box::new(sub)),
            usize::MAX,
        )
    }

    pub fn set_cutoff<T: 'static>(&mut self, x: &Incr<T>, cutoff: Cutoff<T>) {
        self.typed_mut::<T>(x.id()).cutoff = cutoff;
    }

    pub fn observe<T: 'static>(&mut self, x: &Incr<T>) -> Observer<T> {
        let (o, gen_) = self.alloc_observer(x.id());
        self.new_observers.push(o);
        Observer::new(o, gen_, x.clone(), &self.drops)
    }

    pub fn on_update<T: 'static>(
        &mut self,
        x: &Incr<T>,
        f: impl FnMut(NodeUpdate<'_, T>) + 'static,
    ) {
        let num = self.num;
        self.typed_mut::<T>(x.id())
            .add_node_handler(Box::new(f), num);
        self.add_handler(x.id(), false);
    }

    pub fn observer_on_update<T: 'static>(
        &mut self,
        o: &Observer<T>,
        f: impl FnMut(Update<'_, T>) + 'static,
    ) {
        let num = self.num;
        let state = self.observers[o.id as usize].state;
        assert!(
            matches!(state, ObsState::Created | ObsState::InUse),
            "on_update disallowed"
        );
        self.typed_mut::<T>(o.node.id())
            .add_observer_handler(o.id, Box::new(f), num);
        if state == ObsState::InUse {
            self.m(o.node.id()).handlers += 1;
        }
        self.add_handler(o.node.id(), true);
    }

    pub fn set<T: 'static>(&mut self, v: &Var<T>, x: T) {
        let id = v.watch.id();
        match self.status {
            Status::NotStabilizing | Status::RunningOnUpdateHandlers => {
                self.typed_mut::<T>(id).var_set(x);
                self.set_now(id);
            }
            Status::Stabilizing => {
                if self.typed_mut::<T>(id).var_park(x) {
                    self.parked.push(id);
                }
            }
            Status::Poisoned => panic!("cannot set var: stabilize previously panicked"),
        }
    }

    pub fn var_value<T: 'static>(&self, v: &Var<T>) -> &T {
        let s = self.typed::<T>(v.watch.id());
        s.var_latest()
            .or(s.value.as_ref())
            .expect("var has a value")
    }

    pub fn value<T: 'static>(&self, o: &Observer<T>) -> Option<&T> {
        match self.status {
            Status::NotStabilizing | Status::RunningOnUpdateHandlers => {}
            Status::Stabilizing => panic!("Observer value called during stabilization"),
            Status::Poisoned => panic!("Observer value called after stabilize previously panicked"),
        }
        assert!(
            self.observers[o.id as usize].state == ObsState::InUse,
            "Observer value called without stabilizing"
        );
        let id = o.node.id();
        self.n(id).is_valid().then(|| self.value_at(id))
    }
}
