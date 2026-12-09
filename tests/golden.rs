use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use incremental::expert::{Dep, Node};
use incremental::{Cutoff, FoldUpdate, Incr, NodeUpdate, Observer, State, Update, Var};

const GOLDEN: &str = include_str!("golden.txt");
const GOLDEN_EXPERT: &str = include_str!("golden_expert.txt");
const REGRESS: &str = include_str!("regress.txt");
const M: i64 = 997;

type Log = Rc<RefCell<Vec<String>>>;
type Leak = Rc<RefCell<Option<Incr<i64>>>>;

struct Expert {
    node: Node<i64>,
    acc: Rc<RefCell<i64>>,
    deps: Vec<Dep>,
}

fn cut<T: PartialEq + 'static>(e: bool) -> Cutoff<T> {
    if e { Cutoff::equal() } else { Cutoff::Never }
}

fn equal(op: &[&str]) -> bool {
    match op {
        ["fold" | "expert", c, ..] | ["usum" | "ucount", _, c, ..] => *c == "e",
        _ => op.last().is_some_and(|&c| c == "e"),
    }
}

fn even(x: i64) -> bool {
    x.rem_euclid(2) == 0
}

#[derive(Default)]
struct Prog {
    s: State,
    table: Vec<Incr<i64>>,
    vars: HashMap<usize, Var<i64>>,
    leaks: HashMap<usize, Leak>,
    observers: Vec<Option<Observer<i64>>>,
    experts: Vec<Expert>,
    log: Log,
}

impl Prog {
    fn push(&mut self, n: Incr<i64>, op: &[&str]) {
        self.s.set_cutoff(&n, cut(equal(op)));
        self.table.push(n);
    }

    fn get(&self, i: &str) -> Incr<i64> {
        self.table[num::<usize>(i)].clone()
    }

    fn run(&mut self, op: &[&str], out: &mut String) {
        match op {
            ["observe", a] => self.observe(a),
            ["onupdate", a] => self.on_update(a),
            ["unobserve", o] => self.observers[num::<usize>(o)] = None,
            ["set", v, x] => {
                let v = &self.vars[&num::<usize>(v)];
                self.s.set(v, num(x));
            }
            ["stabilize"] => self.stabilize(out),
            ["expdep", i, a] => self.add_dep(num(i), a),
            ["exprm", i, j] => {
                let x = &mut self.experts[num::<usize>(i)];
                let d = x.deps.remove(num(j));
                self.s.remove_dependency(&x.node, &d);
            }
            ["expstale", i] => self.s.make_stale(&self.experts[num::<usize>(i)].node),
            ["expert", _, kids @ ..] => {
                let acc = Rc::new(RefCell::new(0));
                let a = Rc::clone(&acc);
                let node = self.s.expert(move |_| *a.borrow());
                let watch = node.watch();
                self.experts.push(Expert {
                    node,
                    acc,
                    deps: Vec::new(),
                });
                let i = self.experts.len() - 1;
                for k in kids {
                    self.add_dep(i, k);
                }
                self.push(watch, op);
            }
            _ => {
                let n = self.node(op);
                self.push(n, op);
            }
        }
    }

    fn node(&mut self, op: &[&str]) -> Incr<i64> {
        match op {
            ["var", v, _] => {
                let x = self.s.var(num(v));
                self.vars.insert(self.table.len(), x.clone());
                x.watch()
            }
            ["const", v, _] => self.s.constant(num(v)),
            ["map", a, mul, add, _] => {
                let (mul, add): (i64, i64) = (num(mul), num(add));
                self.s.map(&self.get(a), move |&x| (x * mul + add) % M)
            }
            ["map2", a, b, _] => self
                .s
                .map2(&self.get(a), &self.get(b), |&x, &y| (x * 3 + y) % M),
            ["fold", _, kids @ ..] => {
                let kids: Vec<_> = kids.iter().map(|k| self.get(k)).collect();
                self.s.array_fold(&kids, 0, |acc, &x| (acc + x) % M)
            }
            [kind @ ("usum" | "ucount"), every, _, kids @ ..] => {
                let kids: Vec<_> = kids.iter().map(|k| self.get(k)).collect();
                let every = match num(every) {
                    0 => usize::MAX,
                    n => n,
                };
                self.s.unordered_array_fold(
                    &kids,
                    0,
                    |acc, &x| acc + x,
                    if *kind == "usum" {
                        FoldUpdate::FInverse(Box::new(|acc, &x| acc - x))
                    } else {
                        FoldUpdate::Update(Box::new(|acc, &old, &new| acc + new - old + 1))
                    },
                    every,
                )
            }
            ["if", ctl, a, b, _] => {
                let test = self.s.map(&self.get(ctl), |&x| even(x));
                self.s.set_cutoff(&test, cut(equal(op)));
                self.s.if_(&test, &self.get(a), &self.get(b))
            }
            ["join", ctl, a, b, _] => {
                let (a, b) = (self.get(a), self.get(b));
                let test = self.s.map(
                    &self.get(ctl),
                    move |&x| {
                        if even(x) { a.clone() } else { b.clone() }
                    },
                );
                self.s.set_cutoff(&test, cut(equal(op)));
                self.s.join(&test)
            }
            ["freeze", a, k, _] => {
                let k: i64 = num(k);
                self.s.freeze(&self.get(a), move |&x| x % k == 0)
            }
            ["leak", b, mul, _] => {
                let mul: i64 = num(mul);
                let l = self.leaks[&num::<usize>(b)]
                    .borrow()
                    .clone()
                    .expect("leaked");
                self.s.map(&l, move |&x| x * mul % M)
            }
            _ => self.bind(op),
        }
    }

    fn bind(&mut self, op: &[&str]) -> Incr<i64> {
        let eq = equal(op);
        match op {
            ["bindsel", ctl, a, b, _] => {
                let (a, b) = (self.get(a), self.get(b));
                self.s.bind(
                    &self.get(ctl),
                    move |_, &x| {
                        if even(x) { a.clone() } else { b.clone() }
                    },
                )
            }
            ["bindmap", ctl, a, _] => {
                let leak = Leak::default();
                self.leaks.insert(self.table.len(), leak.clone());
                let a = self.get(a);
                self.s.bind(&self.get(ctl), move |s, &x| {
                    let n = s.map(&a, move |&y| (y + x) % M);
                    s.set_cutoff(&n, cut(eq));
                    *leak.borrow_mut() = Some(n.clone());
                    n
                })
            }
            ["bindnest", ctl, a, b, _] => {
                let leak = Leak::default();
                self.leaks.insert(self.table.len(), leak.clone());
                let (a, b) = (self.get(a), self.get(b));
                self.s.bind(&self.get(ctl), move |s, &x| {
                    let (b, leak) = (b.clone(), leak.clone());
                    let inner = s.bind(&a, move |s, &y| {
                        let n = s.map(&b, move |&z| (x + y + z) % M);
                        s.set_cutoff(&n, cut(eq));
                        *leak.borrow_mut() = Some(n.clone());
                        n
                    });
                    s.set_cutoff(&inner, cut(eq));
                    inner
                })
            }
            _ => panic!("bad op {op:?}"),
        }
    }

    fn add_dep(&mut self, i: usize, a: &str) {
        let tag: i64 = num(a);
        let child = self.get(a);
        let x = &mut self.experts[i];
        let acc = Rc::clone(&x.acc);
        let d = self.s.add_dependency(&x.node, &child, move |&v| {
            let mut acc = acc.borrow_mut();
            *acc = (*acc * 31 + v + tag) % M;
        });
        x.deps.push(d);
    }

    fn observe(&mut self, a: &str) {
        let i = self.observers.len();
        let o = self.s.observe(&self.get(a));
        let log = self.log.clone();
        self.s.observer_on_update(&o, move |u| {
            log.borrow_mut().push(match u {
                Update::Initialized(v) => format!("o{i} init {v}"),
                Update::Changed(old, new) => format!("o{i} changed {old} {new}"),
                Update::Invalidated => format!("o{i} inv"),
            });
        });
        self.observers.push(Some(o));
    }

    fn on_update(&mut self, a: &str) {
        let log = self.log.clone();
        let a = num::<usize>(a);
        self.s.on_update(&self.table[a], move |u| {
            log.borrow_mut().push(match u {
                NodeUpdate::Necessary(v) => format!("h{a} necessary {v}"),
                NodeUpdate::Changed(old, new) => format!("h{a} changed {old} {new}"),
                NodeUpdate::Invalidated => format!("h{a} inv"),
                NodeUpdate::Unnecessary => format!("h{a} unnecessary"),
            });
        });
    }

    fn stabilize(&mut self, out: &mut String) {
        self.s.stabilize();
        for l in self.log.borrow_mut().drain(..) {
            writeln!(out, "{l}").unwrap();
        }
        for (i, o) in self.observers.iter().enumerate() {
            if let Some(o) = o {
                match self.s.value(o) {
                    Some(v) => writeln!(out, "o{i} = {v}").unwrap(),
                    None => writeln!(out, "o{i} = inv").unwrap(),
                }
            }
        }
        let t = self.s.stats();
        writeln!(
            out,
            "stats {} {} {} {} {} {} {} {} {}",
            t.became_necessary,
            t.became_unnecessary,
            t.changed,
            t.created,
            t.invalidated,
            t.recomputed,
            t.recomputed_directly_because_one_child,
            t.recomputed_directly_because_min_height,
            t.var_sets
        )
        .unwrap();
    }
}

fn num<T: std::str::FromStr>(s: &str) -> T {
    s.parse().unwrap_or_else(|_| panic!("bad number {s}"))
}

fn message(p: &(dyn std::any::Any + Send)) -> &str {
    p.downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| p.downcast_ref::<&str>().copied())
        .unwrap_or("?")
}

#[test]
fn matches_ocaml() {
    let file = std::env::var("INCR_GOLDEN")
        .ok()
        .map(|p| std::fs::read_to_string(p).unwrap());
    if let Some(f) = file.as_deref() {
        replay(f);
    } else {
        replay(GOLDEN);
        replay(GOLDEN_EXPERT);
    }
    replay(REGRESS);
}

fn replay(golden: &str) {
    let mut out = String::new();
    let mut prog = Prog::default();
    let mut lines = golden.lines().peekable();
    std::panic::set_hook(Box::new(|_| {}));
    while let Some(line) = lines.next() {
        if let Some(n) = line.strip_prefix("prog ") {
            prog = Prog::default();
            writeln!(out, "prog {n}").unwrap();
        } else if let Some(op) = line.strip_prefix("> ") {
            writeln!(out, "{line}").unwrap();
            let op: Vec<&str> = op.split(' ').collect();
            let undefined = lines.peek() == Some(&"! undefined");
            let mut buf = String::new();
            match catch_unwind(AssertUnwindSafe(|| prog.run(&op, &mut buf))) {
                Ok(()) if undefined => out.push_str("! undefined\n"),
                Ok(()) => out.push_str(&buf),
                Err(p) => writeln!(out, "! {}", message(p.as_ref())).unwrap(),
            }
        }
    }
    drop(std::panic::take_hook());
    let mut prog_start = 0;
    for (i, (want, got)) in golden.lines().zip(out.lines()).enumerate() {
        if want.starts_with("prog ") {
            prog_start = i;
        }
        assert!(
            want == got,
            "line {}: want {want:?} got {got:?}\n{}",
            i + 1,
            out.lines()
                .skip(prog_start)
                .take(i + 12 - prog_start)
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    assert_eq!(golden.lines().count(), out.lines().count());
}
