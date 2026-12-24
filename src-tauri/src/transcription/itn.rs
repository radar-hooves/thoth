//! The dictation cleanup stage: spoken forms written the Australian way
//! (`three thirty p m` becomes `3:30 pm`), fillers and the recogniser's
//! trailing artefacts dropped, US spelling made Australian. It formats; it
//! never rewords.
//!
//! The grammar is a vendored `tools/dictation-itn` (source pinned in
//! `data/dictation-itn/PIN`): three text-to-text transducers, each run as the
//! cheapest path of the text through it, one input position at a time. The
//! keyboard runs the same file; `data/dictation-itn/vectors.tsv` is what both
//! runtimes must reproduce.

use std::collections::VecDeque;
use std::sync::LazyLock;

const GRAMMAR: &[u8] = include_bytes!("../../data/dictation-itn/dictation-itn.bin");
const MAGIC: &[u8; 4] = b"ITN1";
const EPSILON: f64 = 1e-9;

static CLEANUP: LazyLock<Option<Cleanup>> = LazyLock::new(|| Cleanup::parse(GRAMMAR));

/// `text` cleaned; `text` itself where the grammar finds no path.
pub fn clean(text: &str) -> String {
    match CLEANUP.as_ref() {
        Some(cleanup) => cleanup.clean(text),
        None => text.to_string(),
    }
}

struct Cleanup(Vec<Fst>);

struct Fst {
    start: usize,
    final_weight: Vec<f32>,
    offset: Vec<usize>,
    ilabel: Vec<u8>,
    olabel: Vec<u8>,
    weight: Vec<f32>,
    next: Vec<usize>,
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    fn u32(&mut self) -> Option<usize> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?) as usize)
    }

    fn u32s(&mut self, n: usize) -> Option<Vec<usize>> {
        let bytes = self.take(n.checked_mul(4)?)?;
        Some(
            bytes
                .chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize)
                .collect(),
        )
    }

    fn f32s(&mut self, n: usize) -> Option<Vec<f32>> {
        let bytes = self.take(n.checked_mul(4)?)?;
        Some(
            bytes
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect(),
        )
    }
}

impl Cleanup {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader(bytes);
        if r.take(4)? != MAGIC {
            return None;
        }
        let count = r.u32()?;
        let mut fsts = Vec::with_capacity(count);
        for _ in 0..count {
            let start = r.u32()?;
            let states = r.u32()?;
            let arcs = r.u32()?;
            let final_weight = r.f32s(states)?;
            let offset = r.u32s(states + 1)?;
            let ilabel = r.take(arcs)?.to_vec();
            let olabel = r.take(arcs)?.to_vec();
            let weight = r.f32s(arcs)?;
            let next = r.u32s(arcs)?;
            fsts.push(Fst {
                start,
                final_weight,
                offset,
                ilabel,
                olabel,
                weight,
                next,
            });
        }
        Some(Self(fsts))
    }

    fn clean(&self, text: &str) -> String {
        let mut out = text.to_string();
        for fst in &self.0 {
            match fst.rewrite(&out) {
                Some(next) => out = next,
                None => return text.to_string(),
            }
        }
        out
    }
}

/// One lattice node: a state reached at an input position, with the node and
/// output byte it came from.
struct Node {
    state: usize,
    prev: Option<usize>,
    label: u8,
    cost: f64,
}

/// The lattice being built: nodes, and the node each state holds in the layer
/// at `pos` (valid while its stamp is `pos`).
struct Lattice {
    nodes: Vec<Node>,
    node_of: Vec<usize>,
    stamp: Vec<usize>,
    layer: Vec<usize>,
}

impl Lattice {
    /// Reach `state` at `pos`; the node id where it is new or cheaper.
    fn reach(
        &mut self,
        pos: usize,
        state: usize,
        cost: f64,
        prev: Option<usize>,
        label: u8,
    ) -> Option<usize> {
        if self.stamp[state] == pos {
            let id = self.node_of[state];
            if cost >= self.nodes[id].cost - EPSILON {
                return None;
            }
            self.nodes[id] = Node {
                state,
                prev,
                label,
                cost,
            };
            return Some(id);
        }
        let id = self.nodes.len();
        self.nodes.push(Node {
            state,
            prev,
            label,
            cost,
        });
        self.stamp[state] = pos;
        self.node_of[state] = id;
        self.layer.push(id);
        Some(id)
    }
}

impl Fst {
    /// The cheapest path of `text` through the FST, or `None` where there is
    /// no path. An arc that reads a byte moves to the next position; an arc
    /// that reads nothing is relaxed within its position until no state
    /// improves. Ties keep the first path found.
    fn rewrite(&self, text: &str) -> Option<String> {
        let input = text.as_bytes();
        let states = self.final_weight.len();
        let mut lat = Lattice {
            nodes: Vec::new(),
            node_of: vec![0; states],
            stamp: vec![usize::MAX; states],
            layer: Vec::new(),
        };
        lat.reach(0, self.start, 0.0, None, 0);
        for pos in 0..=input.len() {
            let mut work: VecDeque<usize> = lat.layer.iter().copied().collect();
            while let Some(id) = work.pop_front() {
                let q = lat.nodes[id].state;
                for k in self.offset[q]..self.offset[q + 1] {
                    if self.ilabel[k] != 0 {
                        break;
                    }
                    let cost = lat.nodes[id].cost + f64::from(self.weight[k]);
                    if let Some(node) = lat.reach(pos, self.next[k], cost, Some(id), self.olabel[k])
                    {
                        work.push_back(node);
                    }
                }
            }
            if pos == input.len() {
                break;
            }
            let settled = std::mem::take(&mut lat.layer);
            let byte = input[pos];
            for id in settled {
                let q = lat.nodes[id].state;
                let arcs = &self.ilabel[self.offset[q]..self.offset[q + 1]];
                let first = self.offset[q] + arcs.partition_point(|&l| l < byte);
                for k in first..self.offset[q + 1] {
                    if self.ilabel[k] != byte {
                        break;
                    }
                    let cost = lat.nodes[id].cost + f64::from(self.weight[k]);
                    lat.reach(pos + 1, self.next[k], cost, Some(id), self.olabel[k]);
                }
            }
            if lat.layer.is_empty() {
                return None;
            }
        }
        let mut best: Option<(f64, usize)> = None;
        for &id in &lat.layer {
            let total = lat.nodes[id].cost + f64::from(self.final_weight[lat.nodes[id].state]);
            if total.is_finite() && best.is_none_or(|(c, _)| total < c) {
                best = Some((total, id));
            }
        }
        let mut id = best?.1;
        let mut reversed = Vec::new();
        loop {
            if lat.nodes[id].label != 0 {
                reversed.push(lat.nodes[id].label);
            }
            match lat.nodes[id].prev {
                Some(prev) => id = prev,
                None => break,
            }
        }
        reversed.reverse();
        String::from_utf8(reversed).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn data(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/data/dictation-itn/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn grammar_is_the_pinned_artefact() {
        let pin = data("PIN");
        let pinned = pin
            .lines()
            .find_map(|l| l.strip_prefix("sha256"))
            .unwrap()
            .trim();
        let hash: String = Sha256::digest(GRAMMAR)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hash, pinned);
        assert!(CLEANUP.is_some(), "the pinned grammar must parse");
    }

    #[test]
    fn reproduces_every_vector() {
        let vectors = data("vectors.tsv");
        let mut checked = 0;
        for line in vectors
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let (input, expected) = line.split_once('\t').expect("input TAB expected");
            assert_eq!(clean(input), expected, "input: {input}");
            checked += 1;
        }
        assert!(checked >= 140, "vectors.tsv read {checked} lines");
    }
}
