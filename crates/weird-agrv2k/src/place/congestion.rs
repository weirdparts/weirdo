//! Advisory net weights from residual router2 conflicts.
//!
//! Only the nets still sharing resources gain placement weight. Physical BEL
//! capacity, timing admission and routing legality remain unchanged.
use crate::ctx::Ctx;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

#[derive(Default)]
pub struct RoutingHeat {
    nets: BTreeMap<String, f64>,
    maximum: f64,
    tiles: BTreeMap<(i32, i32), u64>,
}

fn graph_digest(ctx: &Ctx) -> String {
    let mut digest = Sha256::new();
    for wire in &ctx.dev.wires {
        if ctx.s(wire.ty) == "LUTPERM" {
            continue;
        }
        digest.update(ctx.s(wire.name).as_bytes());
        digest.update([0]);
        digest.update(wire.x.to_le_bytes());
        digest.update(wire.y.to_le_bytes());
    }
    for pip in &ctx.dev.pips {
        if ctx.s(pip.ty) == "LUTPERM" {
            continue;
        }
        digest.update(pip.src.0.to_le_bytes());
        digest.update(pip.dst.0.to_le_bytes());
        digest.update(ctx.s(pip.ty).as_bytes());
        digest.update([0]);
    }
    // LUT input permutations can change port labels, but preserve this
    // cell-to-cell connectivity. Bind the feedback to the design as well.
    let mut nets: Vec<_> = ctx.nets.values().copied().collect();
    nets.sort_by_key(|&n| ctx.net_name(n));
    for n in nets {
        digest.update(ctx.net_name(n).as_bytes());
        digest.update([0]);
        let net = ctx.net(n);
        if let Some(driver) = net.driver {
            digest.update(ctx.cell_name(driver.cell).as_bytes());
        }
        digest.update([0]);
        let mut users: Vec<_> = net
            .users
            .iter()
            .map(|(_, u)| ctx.cell_name(u.cell))
            .collect();
        users.sort_unstable();
        for user in users {
            digest.update(user.as_bytes());
            digest.update([0]);
        }
        digest.update([0xff]);
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl RoutingHeat {
    /// Keep the best complete routing progress rather than learning from a
    /// worse placement. A partially routed deadline cannot displace a report
    /// whose arcs all reached their sinks.
    pub fn write(
        ctx: &Ctx,
        path: &Path,
        usage: &[i32],
        nets: &BTreeMap<String, f64>,
        unfinished: u64,
    ) -> Result<()> {
        ensure!(
            usage.len() == ctx.dev.wires.len(),
            "routing feedback resource count mismatch"
        );
        let overuse: u64 = usage
            .iter()
            .map(|&n| n.saturating_sub(1).max(0) as u64)
            .sum();
        if nets.is_empty() || overuse == 0 {
            return Ok(());
        }
        let graph = graph_digest(ctx);
        let previous = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .filter(|old| {
                old["schema"] == 2 && old["graph_sha256"].as_str() == Some(graph.as_str())
            });
        // Decide once from the initial failed route. A broad initial route
        // keeps the baseline retry sequence even when a later retry gets close.
        let eligible = previous
            .as_ref()
            .and_then(|old| old["eligible"].as_bool())
            .unwrap_or(unfinished == 0 && overuse <= 256 && nets.len() <= 256);
        if let Some(old) = &previous
            && let (Some(old_unfinished), Some(old_overuse)) =
                (old["unfinished"].as_u64(), old["overuse"].as_u64())
            && (old_unfinished, old_overuse) <= (unfinished, overuse)
        {
            return Ok(());
        }
        let rows: Vec<_> = nets
            .iter()
            .filter(|(_, value)| **value > 0.0)
            .map(|(name, value)| serde_json::json!([name, value]))
            .collect();
        let mut tiles = BTreeMap::<(i32, i32), u64>::new();
        for (wire, &count) in ctx.dev.wires.iter().zip(usage) {
            if count > 1 && ctx.s(wire.ty) != "LUTPERM" {
                *tiles.entry((wire.x, wire.y)).or_default() += (count - 1) as u64;
            }
        }
        let tiles: Vec<_> = tiles
            .into_iter()
            .map(|((x, y), n)| [i64::from(x), i64::from(y), n as i64])
            .collect();
        let report = serde_json::json!({"schema":2,"graph_sha256":graph,"unfinished":unfinished,"overuse":overuse,"eligible":eligible,"nets":rows,"tile_overuse":tiles});
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, serde_json::to_vec(&report)?)?;
        std::fs::rename(temporary, path)?;
        Ok(())
    }

    pub fn load(ctx: &Ctx) -> Result<Self> {
        let spread = ctx.env.get("AGRV2K_ROUTING_SPREAD");
        ensure!(
            spread.is_none_or(|s| s == "0" || s == "1"),
            "AGRV2K_ROUTING_SPREAD must be 0 or 1"
        );
        let Some(path) = ctx.env.get("AGRV2K_ROUTING_HEAT") else {
            return Ok(Self::default());
        };
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error.into()),
        };
        let report: serde_json::Value = serde_json::from_slice(&bytes)?;
        ensure!(report["schema"] == 2, "unsupported routing feedback schema");
        if report["graph_sha256"].as_str() != Some(graph_digest(ctx).as_str()) {
            ctx.log
                .info("HeAP: ignored congestion feedback from a different graph or design");
            return Ok(Self::default());
        }
        ensure!(
            report["unfinished"].as_u64().is_some() && report["overuse"].as_u64().is_some(),
            "invalid routing feedback progress"
        );
        let mut heat = Self::default();
        if spread == Some("1")
            && let Some(rows) = report.get("tile_overuse")
        {
            let sites: std::collections::BTreeSet<_> =
                ctx.dev.wires.iter().map(|w| (w.x, w.y)).collect();
            let mut total = 0u64;
            for row in rows.as_array().context("invalid routing feedback tiles")? {
                let row = row
                    .as_array()
                    .filter(|r| r.len() == 3)
                    .context("invalid routing feedback tile")?;
                let x = row[0]
                    .as_i64()
                    .and_then(|x| i32::try_from(x).ok())
                    .context("invalid routing feedback x")?;
                let y = row[1]
                    .as_i64()
                    .and_then(|y| i32::try_from(y).ok())
                    .context("invalid routing feedback y")?;
                let n = row[2]
                    .as_u64()
                    .filter(|&n| n > 0)
                    .context("invalid routing feedback tile overuse")?;
                ensure!(sites.contains(&(x, y)), "foreign routing feedback tile");
                ensure!(
                    heat.tiles.insert((x, y), n).is_none(),
                    "duplicate routing feedback tile"
                );
                total = total
                    .checked_add(n)
                    .context("routing feedback tile overuse overflow")?;
            }
            ensure!(
                total <= report["overuse"].as_u64().unwrap(),
                "routing feedback tile overuse exceeds total"
            );
        }
        for row in report["nets"]
            .as_array()
            .context("routing feedback nets missing")?
        {
            let row = row
                .as_array()
                .filter(|row| row.len() == 2)
                .context("invalid routing feedback row")?;
            let name = row[0].as_str().context("invalid routing feedback net")?;
            ensure!(
                ctx.find_id(name)
                    .is_some_and(|id| ctx.nets.contains_key(&id)),
                "foreign routing feedback net"
            );
            let value = row[1]
                .as_f64()
                .filter(|h| h.is_finite() && *h > 0.0)
                .context("invalid routing feedback weight")?;
            ensure!(
                heat.nets.insert(name.into(), value).is_none(),
                "duplicate routing feedback net"
            );
            heat.maximum = heat.maximum.max(value);
        }
        // Targeted attraction is useful once a route is almost complete.
        // Broad congestion needs the ordinary placement exploration; changing
        // hundreds of net weights at once can lose a good baseline variant.
        if report["eligible"].as_bool() == Some(false)
            || report["unfinished"].as_u64() != Some(0)
            || (report["overuse"].as_u64().unwrap() > 256 || heat.nets.len() > 256)
        {
            ctx.log
                .info("HeAP: preserving baseline exploration for this routing feedback");
            heat.nets.clear();
            heat.maximum = 0.0;
            return Ok(heat);
        }
        if heat.maximum > 0.0 {
            ctx.log.info(format!(
                "HeAP: weighting {} nets involved in remaining routing conflicts",
                heat.nets.len()
            ));
        }
        Ok(heat)
    }

    /// Advisory spare slots for the spreader, without changing physical BELs.
    /// Keep at least half the bucket's global spare capacity available, and
    /// reserve at most a quarter of a tile. Rare resources are left alone.
    pub fn spreading_reservations(
        &self,
        capacities: &[(i32, i32, i32)],
        demand: i32,
    ) -> BTreeMap<(i32, i32), i32> {
        let Some(&maximum) = self.tiles.values().max() else {
            return BTreeMap::new();
        };
        let total: i64 = capacities.iter().map(|c| i64::from(c.2)).sum();
        let mut budget = (total - i64::from(demand)).max(0) / 2;
        let mut candidates: Vec<_> = capacities
            .iter()
            .filter_map(|&(x, y, count)| {
                let heat = self.tiles.get(&(x, y)).copied().unwrap_or(0);
                (count >= 4 && heat > 0).then_some((heat, x, y, count))
            })
            .collect();
        candidates.sort_by_key(|&(heat, x, y, _)| (std::cmp::Reverse(heat), x, y));
        let mut reservations = BTreeMap::new();
        for (heat, x, y, count) in candidates {
            let numerator = count as u128 * u128::from(heat);
            let denominator = 4 * u128::from(maximum);
            let wanted = numerator.div_ceil(denominator) as i64;
            let reserved = wanted.min(i64::from(count / 4)).min(budget);
            if reserved > 0 {
                reservations.insert((x, y), reserved as i32);
                budget -= reserved;
            }
        }
        reservations
    }

    /// Up to three times the usual quadratic attraction for conflicting nets.
    /// This changes no physical capacity, timing checks or placement legality.
    pub fn net_factor(&self, net: &str) -> f64 {
        if self.maximum <= 0.0 {
            return 1.0;
        }
        1.0 + 2.0 * self.nets.get(net).copied().unwrap_or(0.0) / self.maximum
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{device::Device, env::Env, id::Interner};

    #[test]
    fn spatial_feedback_preserves_spare_capacity_and_rejects_foreign_tiles() {
        let mut ids = Interner::default();
        let mut dev = Device::default();
        let ty = ids.intern("RMUX");
        for x in 1..=3 {
            let name = ids.intern(&format!("wire{x}"));
            dev.add_wire(name, ty, x, 1);
        }
        let mut ctx = Ctx::new(ids, dev);
        let id = ctx.id("net");
        ctx.create_net(id);
        let path = std::env::temp_dir().join(format!(
            "agrv2k-spatial-feedback-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        RoutingHeat::write(
            &ctx,
            &path,
            &[301, 2, 1],
            &BTreeMap::from([("net".into(), 301.0)]),
            0,
        )
        .unwrap();
        let capacities = [(1, 1, 8), (2, 1, 8), (3, 1, 8)];
        ctx.env = Env::from_vars([(
            "AGRV2K_ROUTING_HEAT".into(),
            path.to_string_lossy().into_owned(),
        )]);
        assert!(
            RoutingHeat::load(&ctx)
                .unwrap()
                .spreading_reservations(&capacities, 12)
                .is_empty()
        );
        ctx.env = Env::from_vars([
            (
                "AGRV2K_ROUTING_HEAT".into(),
                path.to_string_lossy().into_owned(),
            ),
            ("AGRV2K_ROUTING_SPREAD".into(), "1".into()),
        ]);
        let heat = RoutingHeat::load(&ctx).unwrap();
        // Broad reports keep their spatial signal but must not enable the
        // independently guarded targeted net attraction.
        assert_eq!(heat.net_factor("net"), 1.0);
        assert_eq!(
            heat.spreading_reservations(&capacities, 12),
            BTreeMap::from([((1, 1), 2), ((2, 1), 1)])
        );
        assert_eq!(
            heat.spreading_reservations(&capacities, 22),
            BTreeMap::from([((1, 1), 1)])
        );
        assert!(heat.spreading_reservations(&capacities, 24).is_empty());
        assert!(heat.spreading_reservations(&[(1, 1, 2)], 0).is_empty());
        let mut report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        report["tile_overuse"][0][0] = serde_json::json!(99);
        std::fs::write(&path, serde_json::to_vec(&report).unwrap()).unwrap();
        assert!(RoutingHeat::load(&ctx).is_err());
        report.as_object_mut().unwrap().remove("tile_overuse");
        std::fs::write(&path, serde_json::to_vec(&report).unwrap()).unwrap();
        assert!(
            RoutingHeat::load(&ctx)
                .unwrap()
                .spreading_reservations(&capacities, 12)
                .is_empty()
        );
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn feedback_is_graph_bound_and_keeps_best_progress() {
        let mut ids = Interner::default();
        let mut dev = Device::default();
        let ty = ids.intern("RMUX");
        for (name, x, y) in [("hot-wire", 1, 1), ("cold-wire", 2, 1)] {
            let name = ids.intern(name);
            dev.add_wire(name, ty, x, y);
        }
        let mut ctx = Ctx::new(ids, dev);
        for name in ["hot", "cold"] {
            let id = ctx.id(name);
            ctx.create_net(id);
        }
        let path =
            std::env::temp_dir().join(format!("agrv2k-net-feedback-{}.json", std::process::id()));
        ctx.env = Env::from_vars([(
            "AGRV2K_ROUTING_HEAT".into(),
            path.to_string_lossy().into_owned(),
        )]);
        let heat = BTreeMap::from([("hot".into(), 2.0)]);
        RoutingHeat::write(&ctx, &path, &[2, 1], &heat, 0).unwrap();
        // A worse retry must not replace the original, nearly complete route.
        RoutingHeat::write(
            &ctx,
            &path,
            &[3, 1],
            &BTreeMap::from([("cold".into(), 3.0)]),
            0,
        )
        .unwrap();
        RoutingHeat::write(
            &ctx,
            &path,
            &[2, 1],
            &BTreeMap::from([("cold".into(), 3.0)]),
            1,
        )
        .unwrap();
        let virtual_type = ctx.id("LUTPERM");
        let virtual_name = ctx.id("virtual-input");
        let pseudo = ctx.dev.add_wire(virtual_name, virtual_type, 1, 1);
        let pip_name = ctx.id("cold.virtual-input");
        ctx.dev.add_pip(
            pip_name,
            virtual_type,
            crate::device::WireId(1),
            pseudo,
            0.0,
            crate::device::Loc::new(1, 1, 0),
        );
        let loaded = RoutingHeat::load(&ctx).unwrap();
        assert_eq!(loaded.net_factor("hot"), 3.0);
        assert_eq!(loaded.net_factor("cold"), 1.0);
        assert_eq!(ctx.dev.wires.len(), 3);
        let mut report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        report["overuse"] = serde_json::json!(257);
        std::fs::write(&path, serde_json::to_vec(&report).unwrap()).unwrap();
        assert_eq!(RoutingHeat::load(&ctx).unwrap().net_factor("hot"), 1.0);
        report["overuse"] = serde_json::json!(1);
        report["unfinished"] = serde_json::json!(1);
        std::fs::write(&path, serde_json::to_vec(&report).unwrap()).unwrap();
        assert_eq!(RoutingHeat::load(&ctx).unwrap().net_factor("hot"), 1.0);
        report["unfinished"] = serde_json::json!(0);
        report["nets"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!(["hot", 1.0]));
        std::fs::write(&path, serde_json::to_vec(&report).unwrap()).unwrap();
        assert!(RoutingHeat::load(&ctx).is_err());
        ctx.dev.wires[0].x = 3;
        assert_eq!(RoutingHeat::load(&ctx).unwrap().net_factor("hot"), 1.0);
        std::fs::remove_file(&path).unwrap();
        // A later narrow report must not override a broad initial decision.
        let broad = path.with_extension("broad.json");
        RoutingHeat::write(&ctx, &broad, &[300, 1, 0], &heat, 0).unwrap();
        RoutingHeat::write(&ctx, &broad, &[2, 1, 0], &heat, 0).unwrap();
        let snapshot: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&broad).unwrap()).unwrap();
        assert_eq!(snapshot["eligible"], false);
        assert_eq!(snapshot["overuse"], 1);
        ctx.env = Env::from_vars([(
            "AGRV2K_ROUTING_HEAT".into(),
            broad.to_string_lossy().into_owned(),
        )]);
        assert_eq!(RoutingHeat::load(&ctx).unwrap().net_factor("hot"), 1.0);
        std::fs::remove_file(broad).unwrap();
    }
}
