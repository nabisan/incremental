use crate::node::{Id, NIL, Node};

fn level(h: i32) -> usize {
    usize::try_from(h).expect("necessary node")
}

#[derive(Debug)]
pub(crate) struct RecomputeHeap {
    by_height: Vec<Id>,
    pub(crate) len: usize,
    lower: usize,
}

impl RecomputeHeap {
    pub(crate) fn new(max_height: usize) -> RecomputeHeap {
        RecomputeHeap {
            by_height: vec![NIL; max_height + 1],
            len: 0,
            lower: max_height + 1,
        }
    }

    pub(crate) fn max_height(&self) -> usize {
        self.by_height.len() - 1
    }

    pub(crate) fn set_max_height(&mut self, max_height: usize) {
        assert!(
            self.by_height[max_height + 1..].iter().all(|&n| n == NIL),
            "set_max_height_allowed below a height in use"
        );
        self.by_height.resize(max_height + 1, NIL);
        self.lower = self.lower.min(max_height + 1);
    }

    fn link(&mut self, nodes: &mut [Node], id: Id) {
        let h = level(nodes[id as usize].height);
        let next = self.by_height[h];
        let n = &mut nodes[id as usize];
        n.heap_height = n.height;
        n.heap_next = next;
        if next != NIL {
            nodes[next as usize].heap_prev = id;
        }
        self.by_height[h] = id;
    }

    fn unlink(&mut self, nodes: &mut [Node], id: Id) {
        let n = &nodes[id as usize];
        let (prev, next, h) = (n.heap_prev, n.heap_next, level(n.heap_height));
        if self.by_height[h] == id {
            self.by_height[h] = next;
        }
        if next != NIL {
            nodes[next as usize].heap_prev = prev;
        }
        if prev != NIL {
            nodes[prev as usize].heap_next = next;
        }
        nodes[id as usize].heap_prev = NIL;
    }

    pub(crate) fn add(&mut self, nodes: &mut [Node], id: Id) {
        let h = level(nodes[id as usize].height);
        if h < self.lower {
            self.lower = h;
        }
        self.link(nodes, id);
        self.len += 1;
    }

    pub(crate) fn remove(&mut self, nodes: &mut [Node], id: Id) {
        self.unlink(nodes, id);
        let n = &mut nodes[id as usize];
        n.heap_next = NIL;
        n.heap_height = -1;
        self.len -= 1;
    }

    pub(crate) fn increase_height(&mut self, nodes: &mut [Node], id: Id) {
        self.unlink(nodes, id);
        self.link(nodes, id);
    }

    pub(crate) fn min_height(&mut self) -> usize {
        if self.len == 0 {
            self.lower = self.by_height.len();
        } else {
            while self.by_height[self.lower] == NIL {
                self.lower += 1;
            }
        }
        self.lower
    }

    pub(crate) fn remove_min(&mut self, nodes: &mut [Node]) -> Id {
        while self.by_height[self.lower] == NIL {
            self.lower += 1;
        }
        let id = self.by_height[self.lower];
        let n = &mut nodes[id as usize];
        let next = n.heap_next;
        n.heap_height = -1;
        n.heap_next = NIL;
        self.len -= 1;
        self.by_height[self.lower] = next;
        if next != NIL {
            nodes[next as usize].heap_prev = NIL;
        }
        id
    }
}

#[derive(Debug)]
pub(crate) struct AdjustHeap {
    by_height: Vec<Id>,
    pub(crate) len: usize,
    pub(crate) lower: usize,
    pub(crate) max_seen: i32,
}

impl AdjustHeap {
    pub(crate) fn new(max_height: usize) -> AdjustHeap {
        AdjustHeap {
            by_height: vec![NIL; max_height + 1],
            len: 0,
            lower: 0,
            max_seen: 0,
        }
    }

    pub(crate) fn max_height(&self) -> usize {
        self.by_height.len() - 1
    }

    pub(crate) fn set_max_height(&mut self, max_height: usize) {
        assert!(
            level(self.max_seen) <= max_height,
            "set_max_height_allowed below the max height seen"
        );
        self.by_height.resize(max_height + 1, NIL);
    }

    pub(crate) fn add_unless_mem(&mut self, nodes: &mut [Node], id: Id) {
        let n = &mut nodes[id as usize];
        if n.adjust_height == -1 {
            let h = level(n.height);
            n.adjust_height = n.height;
            n.adjust_next = self.by_height[h];
            self.by_height[h] = id;
            self.len += 1;
        }
    }

    pub(crate) fn remove_min(&mut self, nodes: &mut [Node]) -> Id {
        while self.by_height[self.lower] == NIL {
            self.lower += 1;
        }
        let id = self.by_height[self.lower];
        let n = &mut nodes[id as usize];
        n.adjust_height = -1;
        self.by_height[self.lower] = n.adjust_next;
        n.adjust_next = NIL;
        self.len -= 1;
        id
    }
}
