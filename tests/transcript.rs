use std::cell::RefCell;
use std::rc::Rc;

use expect_test::{expect, show_panic};
use std::collections::BTreeMap;

use incremental::expert::{Dep, Node};
use incremental::{Cutoff, FoldUpdate, Incr, NodeUpdate, State, Update, Var};

fn stats(st: &State) {
    let t = st.stats();
    println!(
        "recomputed {} changed {} nodes {}",
        t.recomputed,
        t.changed,
        st.num_nodes()
    );
}

fn basics() {
    let mut st = State::new();
    let x = st.var(3_i64);
    let y = st.var(4_i64);
    let hyp = st.map2(&x.watch(), &y.watch(), |x, y| x * x + y * y);
    let o = st.observe(&hyp);
    st.observer_on_update(&o, |update| match update {
        Update::Initialized(v) => println!("  init {v}"),
        Update::Changed(old, new) => println!("  changed {old} -> {new}"),
        Update::Invalidated => println!("  invalidated"),
    });
    st.stabilize();
    println!("{:?}", st.value(&o));
    st.set(&x, 6);
    st.set(&y, 8);
    st.stabilize();
    println!("{:?}", st.value(&o));
    st.stabilize();
    stats(&st);
    expect!(
        r"
          init 25
        Some(25)
          changed 25 -> 100
        Some(100)
        recomputed 6 changed 6 nodes 3
        "
    );
}

fn cutoff() {
    let mut st = State::new();
    let x = st.var(10_i64);
    let parity = st.map(&x.watch(), |x| x % 2);
    let shown = st.map(&parity, |p| if *p == 0 { "even" } else { "odd" });
    let o = st.observe(&shown);
    st.stabilize();
    for v in [12, 14, 15] {
        st.set(&x, v);
        st.stabilize();
        stats(&st);
    }
    st.set_cutoff(&parity, Cutoff::equal());
    for v in [17, 19, 20] {
        st.set(&x, v);
        st.stabilize();
        stats(&st);
    }
    println!("{:?}", st.value(&o));
    expect!(
        r#"
        recomputed 6 changed 6 nodes 3
        recomputed 9 changed 9 nodes 3
        recomputed 12 changed 12 nodes 3
        recomputed 14 changed 13 nodes 3
        recomputed 16 changed 14 nodes 3
        recomputed 19 changed 17 nodes 3
        Some("even")
        "#
    );
}

fn bind() {
    let mut st = State::new();
    let use_a = st.var(true);
    let a = st.var(1_i64);
    let b = st.var(100_i64);
    let leaked: Rc<RefCell<Option<Incr<i64>>>> = Rc::default();
    let (aw, bw, slot) = (a.watch(), b.watch(), leaked.clone());
    let r = st.bind(&use_a.watch(), move |st, &use_a| {
        let src = if use_a { aw.clone() } else { bw.clone() };
        let n = st.map(&src, |v| v + 1);
        *slot.borrow_mut() = Some(n.clone());
        n
    });
    st.on_update(&r, |update| match update {
        NodeUpdate::Necessary(v) => println!("  r necessary {v}"),
        NodeUpdate::Changed(old, new) => println!("  r changed {old} -> {new}"),
        NodeUpdate::Invalidated => println!("  r invalidated"),
        NodeUpdate::Unnecessary => println!("  r unnecessary"),
    });
    let o = st.observe(&r);
    st.stabilize();
    let old = leaked.borrow().clone().expect("bind ran");
    let o_old = st.observe(&old);
    st.stabilize();
    println!("{:?} {:?}", st.value(&o), st.value(&o_old));
    st.set(&use_a, false);
    st.stabilize();
    println!("{:?} {:?}", st.value(&o), st.value(&o_old));
    st.set(&a, 2);
    st.stabilize();
    stats(&st);
    drop(o);
    st.stabilize();
    expect!(
        r"
          r necessary 2
        Some(2) Some(2)
          r changed 2 -> 101
        Some(101) None
        recomputed 10 changed 10 nodes 7
          r unnecessary
        "
    );
}

fn folds() {
    let mut st = State::new();
    let vs: Vec<_> = (1..=4).map(|i| st.var(i64::from(i))).collect();
    let ws: Vec<_> = vs.iter().map(Var::watch).collect();
    let all = st.all(&ws);
    let total = st.sum(&ws, 0_i64, |a, b| a + b, |a, b| a - b);
    let product = st.unordered_array_fold(
        &ws,
        1_i64,
        |a, b| a * b,
        FoldUpdate::Update(Box::new(|acc, old, new| acc / old * new)),
        2,
    );
    let (oa, ot, op) = (st.observe(&all), st.observe(&total), st.observe(&product));
    st.stabilize();
    println!(
        "{:?} {:?} {:?}",
        st.value(&oa),
        st.value(&ot),
        st.value(&op)
    );
    st.set(&vs[0], 10);
    st.stabilize();
    println!(
        "{:?} {:?} {:?}",
        st.value(&oa),
        st.value(&ot),
        st.value(&op)
    );
    st.set(&vs[3], 5);
    st.stabilize();
    println!(
        "{:?} {:?} {:?}",
        st.value(&oa),
        st.value(&ot),
        st.value(&op)
    );
    let none: Vec<Incr<i64>> = Vec::new();
    let empty = st.sum(&none, 0_i64, |a, b| a + b, |a, b| a - b);
    let oe = st.observe(&empty);
    st.stabilize();
    println!("{:?}", st.value(&oe));
    show_panic(|| {
        let mut st = State::new();
        let x = st.var(1_i64);
        st.unordered_array_fold(
            &[x.watch()],
            0,
            |a, b| a + b,
            FoldUpdate::FInverse(Box::new(|a, b| a - b)),
            0,
        );
    });
    expect!(
        r"
        Some([1, 2, 3, 4]) Some(10) Some(24)
        Some([10, 2, 3, 4]) Some(19) Some(240)
        Some([10, 2, 3, 5]) Some(20) Some(300)
        Some(0)
        panicked: unordered_array_fold got non-positive full_compute_every_n_changes
        "
    );
}

fn freeze() {
    let mut st = State::new();
    let x = st.var(1_i64);
    let f = st.freeze(&x.watch(), |v| v % 5 == 0);
    let o = st.observe(&f);
    for v in [3, 5, 7] {
        st.set(&x, v);
        st.stabilize();
        println!("{v} -> {:?}", st.value(&o));
    }
    expect!(
        r"
        3 -> Some(3)
        5 -> Some(5)
        7 -> Some(5)
        "
    );
}

fn reclaim() {
    let mut st = State::new();
    let x = st.var(0_i64);
    st.stabilize();
    for round in 0..3 {
        let flag = st.var(round % 2 == 0);
        let xw = x.watch();
        let r = st.bind(&flag.watch(), move |st, &f| {
            let m = st.map(&xw, move |v| if f { *v } else { -v });
            st.map(&m, |v| v * 10)
        });
        let o = st.observe(&r);
        st.set(&x, round);
        st.stabilize();
        st.set(&flag, round % 2 != 0);
        st.stabilize();
        println!("round {round}: {:?} nodes {}", st.value(&o), st.num_nodes());
        drop((o, r, flag));
        st.stabilize();
        println!("round {round}: dropped, nodes {}", st.num_nodes());
    }
    expect!(
        r"
        round 0: Some(0) nodes 8
        round 0: dropped, nodes 1
        round 1: Some(10) nodes 8
        round 1: dropped, nodes 1
        round 2: Some(-20) nodes 8
        round 2: dropped, nodes 1
        "
    );
}

fn misuse() {
    show_panic(|| {
        let mut st = State::new();
        let x = st.var(1_i64);
        let o = st.observe(&x.watch());
        st.value(&o);
    });
    show_panic(|| {
        let mut st = State::new();
        let x = st.var(1_i64);
        let r = st.bind(&x.watch(), |st, _| {
            st.stabilize();
            st.constant(0_i64)
        });
        let _o = st.observe(&r);
        st.stabilize();
    });
    show_panic(|| {
        let mut st = State::new();
        let x = st.var(1_i64);
        let me: Rc<RefCell<Option<Incr<i64>>>> = Rc::default();
        let m = me.clone();
        let r = st.bind(&x.watch(), move |st, _| {
            let me = m.borrow().clone().expect("set");
            st.map(&me, |v| v + 1)
        });
        *me.borrow_mut() = Some(r.clone());
        let _o = st.observe(&r);
        st.stabilize();
    });
    show_panic(|| {
        let mut st = State::with_max_height(4);
        let x = st.var(0_i64);
        let mut n = x.watch();
        for _ in 0..8 {
            n = st.map(&n, |v| v + 1);
        }
        let _o = st.observe(&n);
        st.stabilize();
    });
    let mut st = State::new();
    let x = st.var(1_i64);
    let y = st.var(0_i64);
    let set_y = Rc::new(RefCell::new(None));
    let sy = set_y.clone();
    let r = st.bind(&x.watch(), move |st, &v| {
        if let Some(y) = sy.borrow().as_ref() {
            st.set(y, v * 100);
        }
        st.constant(v)
    });
    *set_y.borrow_mut() = Some(y.clone());
    let (or, oy) = (st.observe(&r), st.observe(&y.watch()));
    st.stabilize();
    println!("{:?} {:?}", st.value(&or), st.value(&oy));
    st.stabilize();
    println!("{:?} {:?}", st.value(&or), st.value(&oy));
    let p = st.map(&x.watch(), |_| -> i64 { panic!("user code") });
    let _op = st.observe(&p);
    show_panic(|| st.stabilize());
    show_panic(|| st.set(&x, 2));
    expect!(
        r"
        panicked: Observer value called without stabilizing
        panicked: cannot stabilize during stabilization
        panicked: adding edge made graph cyclic
        panicked: node with too large height: 5 > max 4
        Some(1) Some(0)
        Some(1) Some(100)
        panicked: user code
        panicked: cannot set var: stabilize previously panicked
        "
    );
}

type Rows = Rc<RefCell<BTreeMap<i64, (Incr<i64>, Dep)>>>;

fn keyed(st: &mut State, keys: &Var<Vec<i64>>, base: &Var<i64>) -> Incr<i64> {
    let acc: Rc<RefCell<BTreeMap<i64, i64>>> = Rc::default();
    let total = Rc::clone(&acc);
    let result = st.expert(move |_| total.borrow().values().sum::<i64>());
    let latest: Rc<RefCell<Vec<i64>>> = Rc::default();
    let pending = Rc::clone(&latest);
    let rows: Rows = Rc::default();
    let (res, base, out) = (result.clone(), base.watch(), Rc::clone(&acc));
    let driver = st.expert(move |st| {
        let want = pending.borrow().clone();
        let gone: Vec<i64> = rows
            .borrow()
            .keys()
            .filter(|k| !want.contains(k))
            .copied()
            .collect();
        for k in gone {
            let (_, dep) = rows.borrow_mut().remove(&k).expect("row");
            st.remove_dependency(&res, &dep);
            out.borrow_mut().remove(&k);
        }
        for &k in &want {
            if rows.borrow().contains_key(&k) {
                continue;
            }
            let row = st.map(&base, move |b| b * k);
            let o = Rc::clone(&out);
            let dep = st.add_dependency(&res, &row, move |v| {
                o.borrow_mut().insert(k, *v);
            });
            rows.borrow_mut().insert(k, (row, dep));
        }
    });
    let watch = driver.watch();
    st.set_cutoff(&watch, Cutoff::Always);
    st.add_dependency(&driver, &keys.watch(), move |k: &Vec<i64>| {
        latest.borrow_mut().clone_from(k);
    });
    st.add_dependency(&result, &watch, |()| {});
    result.watch()
}

fn expert() {
    let mut st = State::new();
    let keys = st.var(vec![1_i64, 2]);
    let base = st.var(10_i64);
    let sum = keyed(&mut st, &keys, &base);
    let o = st.observe(&sum);
    let step = |st: &mut State, what: &str| {
        st.stabilize();
        let t = st.stats();
        println!(
            "{what:<14} sum {:?} recomputed {} nodes {}",
            st.value(&o),
            t.recomputed,
            st.num_nodes()
        );
    };
    step(&mut st, "keys 1 2");
    st.set(&keys, vec![1, 2, 3]);
    step(&mut st, "add 3");
    st.set(&base, 1);
    step(&mut st, "base 1");
    st.set(&keys, vec![3]);
    step(&mut st, "keep 3");
    st.stabilize();
    step(&mut st, "quiet");
    drop(o);
    st.stabilize();
    st.set(&base, 2);
    st.stabilize();
    let o = st.observe(&sum);
    st.stabilize();
    println!("observed again sum {:?}", st.value(&o));
    expect!(
        r"
        keys 1 2       sum Some(30) recomputed 6 nodes 6
        add 3          sum Some(60) recomputed 10 nodes 7
        base 1         sum Some(6) recomputed 15 nodes 7
        keep 3         sum Some(3) recomputed 18 nodes 7
        quiet          sum Some(3) recomputed 18 nodes 5
        observed again sum Some(6)
        "
    );
}

fn expert_invalid() {
    let mut st = State::new();
    let input = st.var(5_i64);
    let e: Node<i64> = st.expert(|_| 7);
    let seen = Rc::new(RefCell::new(0_i64));
    let into = Rc::clone(&seen);
    st.add_dependency(&e, &input.watch(), move |v| *into.borrow_mut() = *v);
    let shown = st.map(&e.watch(), |v| v * 2);
    let o = st.observe(&shown);
    st.stabilize();
    println!("value {:?} seen {}", st.value(&o), seen.borrow());
    st.make_stale(&e);
    st.stabilize();
    println!("after make_stale recomputed {}", st.stats().recomputed);
    st.invalidate(&e);
    st.stabilize();
    println!("after invalidate {:?}", st.value(&o));
    let d = st.add_dependency(&e, &input.watch(), |_| {});
    println!("dependency on an invalid node attached {}", d.is_attached());
    st.make_stale(&e);
    st.remove_dependency(&e, &d);
    expect!(
        r"
        value Some(14) seen 5
        after make_stale recomputed 5
        after invalidate None
        dependency on an invalid node attached false
        "
    );
}

fn expert_misuse() {
    let mut st = State::new();
    let x = st.var(1_i64);
    let e = st.expert(|_| 0_i64);
    let d = st.add_dependency(&e, &x.watch(), |_| {});
    st.remove_dependency(&e, &d);
    show_panic(|| st.remove_dependency(&e, &d));
    let other = st.expert(|_| 0_i64);
    let d2 = st.add_dependency(&other, &x.watch(), |_| {});
    show_panic(|| st.remove_dependency(&e, &d2));
    let w = e.watch();
    show_panic(|| {
        st.add_dependency(&e, &w, |_| {});
    });
    expect!(
        r"
        panicked: remove_dependency: dependency is not attached
        panicked: remove_dependency: dependency of another node
        panicked: adding edge made graph cyclic
        "
    );
}

fn weak() {
    let mut st = State::new();
    let x = st.var(2_i64);
    let doubled = st.map(&x.watch(), |v| v * 2);
    let w = doubled.downgrade();
    let o = st.observe(&doubled);
    st.stabilize();
    println!(
        "nodes {} upgrade {:?}",
        st.num_nodes(),
        w.upgrade().map(|n| n == doubled)
    );
    drop(doubled);
    st.stabilize();
    println!(
        "observed, handle dropped: upgrade {}",
        w.upgrade().is_some()
    );
    drop(o);
    st.stabilize();
    println!("nodes {} upgrade {}", st.num_nodes(), w.upgrade().is_some());
    let e = st.expert(|_| 1_i64);
    let we = e.downgrade();
    println!("expert upgrade {}", we.upgrade().is_some());
    drop(e);
    println!("expert upgrade after drop {}", we.upgrade().is_some());
    expect!(
        r"
        nodes 2 upgrade Some(true)
        observed, handle dropped: upgrade true
        nodes 1 upgrade false
        expert upgrade true
        expert upgrade after drop false
        "
    );
}

expect_test::main!(
    basics,
    cutoff,
    bind,
    folds,
    freeze,
    reclaim,
    misuse,
    expert,
    expert_invalid,
    expert_misuse,
    weak
);
