use std::hint::black_box;
use std::time::{Duration, Instant};

use incremental::{Incr, State, Var};

struct Lcg(u64);

impl Lcg {
    fn pick(&mut self, n: usize) -> usize {
        self.0 = (self.0 * 1_103_515_245 + 12_345) & 0x7fff_ffff;
        usize::try_from(self.0).expect("31 bits") % n
    }
}

fn measure(name: &str, st: &mut State, ops: u64, mut step: impl FnMut(&mut State)) {
    let mut best = Duration::MAX;
    let mut work = 0;
    for _ in 0..7 {
        let r0 = st.stats().recomputed;
        let t = Instant::now();
        for _ in 0..ops {
            step(st);
        }
        best = best.min(t.elapsed());
        work = st.stats().recomputed - r0;
    }
    let tenths = work * 10 / ops;
    println!(
        "{name:<8} {:>8} ns/op {:>6}.{} recomputed/op",
        best.as_nanos() / u128::from(ops),
        tenths / 10,
        tenths % 10
    );
}

fn chain() {
    let mut st = State::with_max_height(1100);
    let x = st.var(0_i64);
    let mut n = x.watch();
    for _ in 0..1000 {
        n = st.map(&n, |v| v + 1);
    }
    let o = st.observe(&n);
    st.stabilize();
    let mut i = 0;
    measure("chain", &mut st, 1000, |st| {
        i += 1;
        st.set(&x, i);
        st.stabilize();
        black_box(st.value(&o));
    });
}

fn fanin() {
    let mut st = State::new();
    let vs: Vec<Var<i64>> = (0..10_000).map(|i| st.var(i)).collect();
    let ws: Vec<Incr<i64>> = vs.iter().map(Var::watch).collect();
    let total = st.sum(&ws, 0, |a, b| a + b, |a, b| a - b);
    let o = st.observe(&total);
    st.stabilize();
    let (mut rng, mut i) = (Lcg(1), 0);
    measure("fanin", &mut st, 100_000, |st| {
        i += 1;
        st.set(&vs[rng.pick(vs.len())], i);
        st.stabilize();
        black_box(st.value(&o));
    });
}

fn book() {
    let mut st = State::new();
    let qty: Vec<Var<i64>> = (0..1000).map(|i| st.var(i)).collect();
    let notional: Vec<Incr<i64>> = (0..1000_i64)
        .zip(&qty)
        .map(|(px, q)| st.map(&q.watch(), move |q| q * (10_000 + px)))
        .collect();
    let total = st.sum(&notional, 0, |a, b| a + b, |a, b| a - b);
    let o = st.observe(&total);
    st.stabilize();
    let (mut rng, mut i) = (Lcg(2), 0);
    measure("book", &mut st, 100_000, |st| {
        for _ in 0..10 {
            i += 1;
            st.set(&qty[rng.pick(qty.len())], i);
        }
        st.stabilize();
        black_box(st.value(&o));
    });
}

fn bindflip() {
    let mut st = State::new();
    let flag = st.var(false);
    let base = st.var(1_i64);
    let bw = base.watch();
    let r = st.bind(&flag.watch(), move |st, &f| {
        let mut n = bw.clone();
        for k in 0..10_i64 {
            n = st.map(&n, move |v| if f { v + k } else { v - k });
        }
        n
    });
    let o = st.observe(&r);
    st.stabilize();
    let mut f = false;
    measure("bindflip", &mut st, 100_000, |st| {
        f = !f;
        st.set(&flag, f);
        st.stabilize();
        black_box(st.value(&o));
    });
}

fn create() {
    let mut st = State::new();
    measure("create", &mut st, 100_000, |st| {
        let x = st.var(1_i64);
        let m = st.map(&x.watch(), |v| v + 1);
        let o = st.observe(&m);
        st.stabilize();
        black_box(st.value(&o));
    });
}

fn main() {
    chain();
    fanin();
    book();
    bindflip();
    create();
}
