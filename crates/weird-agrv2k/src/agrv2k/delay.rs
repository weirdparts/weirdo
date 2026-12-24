//! The routing delay model: witnessed per-pip delays, the admitted-graph
//! lookahead (lines 14211-14251), the delay hooks (14253-14333) and the
//! endpoint escape box the directed route bounds use (10601-10657).

use super::Arch;
use crate::ctx::BoundingBox;
use crate::delay::DelayPair;
use crate::device::{BelId, Delay, PipId, WireId};
use crate::id::{Id, ids};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

/// A min-heap entry ordered as `std::greater<std::pair<delay_t, int>>`.
#[derive(PartialEq)]
struct QueueItem(Delay, i32);

impl Eq for QueueItem {}

impl Ord for QueueItem {
    fn cmp(&self, other: &Self) -> Ordering {
        other.0.total_cmp(&self.0).then(other.1.cmp(&self.1))
    }
}

impl PartialOrd for QueueItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Arch {
    /// `timing_distances_to`: Dijkstra over `timing_uphill` from `destination`.
    pub fn timing_distances_to(&self, destination: usize) -> Vec<Delay> {
        let uphill = &self.ua.timing_uphill;
        let mut distance = vec![Delay::INFINITY; uphill.len()];
        let mut queue = BinaryHeap::new();
        distance[destination] = 0.0;
        queue.push(QueueItem(0.0, destination as i32));
        while let Some(QueueItem(current, node)) = queue.pop() {
            if current != distance[node as usize] {
                continue;
            }
            for (&predecessor, &edge) in &uphill[node as usize] {
                let candidate = current + edge;
                if candidate >= distance[predecessor as usize] {
                    continue;
                }
                distance[predecessor as usize] = candidate;
                queue.push(QueueItem(candidate, predecessor));
            }
        }
        distance
    }

    /// `build_timing_distances`: the full `[destination][source]` table, on up
    /// to eight threads.
    pub fn build_timing_distances(&mut self) {
        let n = self.ua.timing_uphill.len();
        let workers = std::thread::available_parallelism()
            .map_or(1, |p| p.get())
            .clamp(1, 8);
        let next = AtomicUsize::new(0);
        let this = &*self;
        let mut parts: Vec<Vec<(usize, Vec<Delay>)>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    crate::parallel::spawn(s, || {
                        let mut out = Vec::new();
                        loop {
                            let d = next.fetch_add(1, AtomicOrdering::Relaxed);
                            if d >= n {
                                break out;
                            }
                            out.push((d, this.timing_distances_to(d)));
                        }
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("timing worker panicked"))
                .collect()
        });
        let mut table = vec![Vec::new(); n];
        for (d, row) in parts.iter_mut().flat_map(std::mem::take) {
            table[d] = row;
        }
        self.ua.timing_distance = table;
    }

    /// `endpoint_escape_box`: the box of the directed pips from `endpoint` (or
    /// into it, `uphill`) up to the general RMUX mesh; the whole device if the
    /// walk passes 4096 wires. Geometry only, cached.
    pub fn endpoint_escape_box(&self, endpoint: WireId, uphill: bool) -> BoundingBox {
        let key = i64::from(endpoint.0) * 2 + i64::from(uphill);
        let mut cache = self.ua.route_escape_boxes.lock().unwrap();
        if let Some(&b) = cache.get(&key) {
            return b;
        }
        let dev = &self.ctx.dev;
        let origin = dev.wire(endpoint);
        let mut b = BoundingBox {
            x0: origin.x,
            y0: origin.y,
            x1: origin.x,
            y1: origin.y,
        };
        let mut queue = vec![endpoint];
        let mut visited: HashSet<WireId> = HashSet::from([endpoint]);
        const MAX_ESCAPE_WIRES: usize = 4096;
        let mut head = 0;
        while head < queue.len() {
            let wire = queue[head];
            head += 1;
            let info = dev.wire(wire);
            b.x0 = b.x0.min(info.x);
            b.x1 = b.x1.max(info.x);
            b.y0 = b.y0.min(info.y);
            b.y1 = b.y1.max(info.y);
            if self.ctx.wire_name(wire).contains("_RMUX") {
                continue;
            }
            let pips = if uphill {
                dev.pips_uphill(wire)
            } else {
                dev.pips_downhill(wire)
            };
            for &pip in pips {
                let next = if uphill {
                    dev.pip(pip).src
                } else {
                    dev.pip(pip).dst
                };
                if next.is_some() && visited.insert(next) {
                    queue.push(next);
                }
            }
            if queue.len() > MAX_ESCAPE_WIRES {
                // A capped traversal cannot justify a partial bound.
                b = BoundingBox {
                    x0: 0,
                    y0: 0,
                    x1: self.ctx.grid_dim_x(),
                    y1: self.ctx.grid_dim_y(),
                };
                break;
            }
        }
        if cache.len() >= 4096 {
            cache.clear();
        }
        cache.insert(key, b);
        b
    }

    /// `estimateDelay` hook: the admitted-graph shortest delay between the
    /// wires' lookahead nodes; zero when unknown or unreachable.
    pub fn ua_estimate_delay(&self, src: WireId, dst: WireId) -> Delay {
        let nodes = &self.ua.timing_node_by_wire;
        if src.is_none()
            || dst.is_none()
            || src.index() >= nodes.len()
            || dst.index() >= nodes.len()
        {
            return self.ctx.delay_from_ns(0.0);
        }
        let (source, destination) = (nodes[src.index()], nodes[dst.index()]);
        if source < 0 || destination < 0 {
            return self.ctx.delay_from_ns(0.0);
        }
        let delay = self.ua.timing_distance[destination as usize][source as usize];
        // An absent path gets no invented charge: zero is admissible and leaves
        // the refusal to graph reachability.
        if delay.is_finite() {
            delay
        } else {
            self.ctx.delay_from_ns(0.0)
        }
    }

    /// `predictDelay` hook.
    pub fn ua_predict_delay(
        &self,
        src_bel: BelId,
        src_pin: Id,
        dst_bel: BelId,
        dst_pin: Id,
    ) -> Delay {
        if src_bel.is_none() || dst_bel.is_none() {
            return self.ctx.delay_from_ns(0.0);
        }
        self.ua_estimate_delay(
            self.ctx.dev.bel_pin_wire(src_bel, src_pin),
            self.ctx.dev.bel_pin_wire(dst_bel, dst_pin),
        )
    }

    /// `getRouteBoundingBox` hook: the endpoints' box, widened by both escape
    /// boxes unless `AGRV2K_ROUTE_BOUNDS=legacy`.
    pub fn ua_get_route_bounding_box(&self, src: WireId, dst: WireId) -> BoundingBox {
        let mut b = self.ctx.wire_bounding_box(src, dst);
        if !self.ctx.route_bounds_directed() || src == dst {
            return b;
        }
        for escape in [
            self.endpoint_escape_box(src, false),
            self.endpoint_escape_box(dst, true),
        ] {
            b.x0 = b.x0.min(escape.x0);
            b.x1 = b.x1.max(escape.x1);
            b.y0 = b.y0.min(escape.y0);
            b.y1 = b.y1.max(escape.y1);
        }
        b
    }

    /// `getWireDelay` hook: always zero, since source-family timing is charged
    /// once on each pip.
    pub fn ua_get_wire_delay(&self, _wire: WireId) -> Option<DelayPair> {
        Some(DelayPair::new(self.ctx.delay_from_ns(0.0)))
    }

    /// `getPipDelay` hook: the witnessed (or penalised) delay of `pip`.
    pub fn ua_get_pip_delay(&self, pip: PipId) -> Option<DelayPair> {
        self.ua
            .pip_delay_by_index
            .get(pip.index())
            .map(|&d| DelayPair::new(d))
    }

    /// `getBelBucketForCellType` hook: source-level aliases share their
    /// physical bucket.
    pub fn ua_get_bel_bucket_for_cell_type(&self, cell_type: Id) -> Id {
        if [ids::LUT, ids::DFF, ids::AG32_FA, ids::GENERIC_SLICE].contains(&cell_type) {
            return ids::GENERIC_SLICE;
        }
        if [
            ids::NEXTPNR_IBUF,
            ids::NEXTPNR_OBUF,
            ids::NEXTPNR_IOBUF,
            ids::GENERIC_IOB,
        ]
        .contains(&cell_type)
        {
            return ids::GENERIC_IOB;
        }
        cell_type
    }

    /// `isValidBelForCellType` hook.
    pub fn ua_is_valid_bel_for_cell_type(&self, cell_type: Id, bel: BelId) -> bool {
        self.ctx.dev.bel(bel).ty == self.ua_get_bel_bucket_for_cell_type(cell_type)
    }
}
