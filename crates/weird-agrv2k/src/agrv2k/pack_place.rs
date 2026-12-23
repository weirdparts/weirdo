//! Slice E: `agrv2k.cc` lines 8001-10381. Net and shared-fanin clusters, MCU
//! relative clusters, dense packing, replay bels, route-through and
//! distribution roots, the native direct-D pool, condplace, and the LUT pin
//! swap helpers. (`g_wire_external_feed` is `Ua::wire_external_feed` and
//! `wire_family_of` is in `load.rs`; `SoftRippleRegionWitness` is in `state.rs`.)
//!
//! Functions that bind bels take `&mut Arch` (binding goes through the
//! hooked `Arch` methods); a C++ parameter that is always an `AgrvImpl`
//! member (`slice_tiles`, `tile_adj`, `bram_approach`) is read from `arch.ua`.
//!
//! Order: `std::set<CellInfo *>`/`std::set<NetInfo *>` order by pointer in
//! the C++; here they are `BTreeSet<CellIdx>`/`BTreeSet<NetIdx>` (creation
//! order, which is what heap addresses usually follow). The C++ iterates
//! `tile_adj` neighbour sets (`std::unordered_set`) in hash order; here they
//! are iterated ascending, since `Ua::tile_adj` is a randomly seeded `HashSet`.

use super::cell_timing::{LUT_INPUTS, SLICE_LUT_TO_F_NS, SLICE_SETUP_NS};
use super::csv::{atoi, strtod, strtol, to_int};
use super::pack_mcu::{McuDoutLane, mcu_dout_exit_row, mcu_dout_lane, parse_after};
use super::requirements::{
    RegisterInputMode, init_depends_on, make_relative_cluster, mcu_endpoint_requirement,
    native_direct_d_pool_cell, native_direct_d_pool_count, native_direct_d_pool_site,
    native_endpoint_requirement, port_has_net, register_input_mode_name,
    register_input_requirement, string_starts_with,
};
use super::state::SoftRippleRegionWitness;
use super::{Arch, tkey};
use crate::ctx::{CellIdx, Ctx, NetIdx, Strength};
use crate::device::{BelId, Loc, PipId, PortType, WireId};
use crate::generic_cells::int_or_default;
use crate::id::ids;
use crate::property::Property;
use anyhow::{Result, bail};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

/// `getBelByName(IdStringList(ctx->id(name)))`: nextpnr asserts on an absent name.
fn bel_by_name_asserted(ctx: &Ctx, name: &str) -> BelId {
    match ctx.bel_by_name_checked(name) {
        Ok(bel) => bel,
        Err(e) => panic!("{e}"),
    }
}

/// `"X" + x + "Y" + y + "_SLICE" + z` of a tile key.
fn slice_bel_name(t: i32, z: i32) -> String {
    format!("X{}Y{}_SLICE{}", t >> 8, t & 0xff, z)
}

fn name_cmp(ctx: &Ctx, a: CellIdx, b: CellIdx) -> Ordering {
    ctx.cell_name(a).cmp(ctx.cell_name(b))
}

fn ff_used(ctx: &Ctx, c: CellIdx) -> i32 {
    int_or_default(&ctx.cell(c).params, ids::FF_USED, 0)
}

mod clusters;
pub use clusters::*;
mod replay;
pub use replay::*;
mod fixed;
pub use fixed::*;
mod constrained;
pub use constrained::*;
mod lut_swap;
pub use lut_swap::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agrv2k::Ua;
    use crate::device::Device;
    use crate::env::Env;
    use crate::id::Interner;

    fn env(vars: &[(&str, &str)]) -> Env {
        Env::from_vars(vars.iter().map(|(k, v)| (k.to_string(), v.to_string())))
    }

    #[test]
    fn lut_init_permutation() {
        let identity = [0, 1, 2, 3];
        for init in [0x0000, 0xaaaa, 0x8000, 0x6996, 0x1234] {
            assert_eq!(permute_lut_init(init, &identity), init);
        }
        // Logical I[0] on physical I[1] and vice versa: "= I[0]" becomes "= I[1]".
        assert_eq!(permute_lut_init(0xaaaa, &[1, 0, 2, 3]), 0xcccc);
        // Logical I[3] on physical I[0].
        assert_eq!(permute_lut_init(0xff00, &[3, 1, 2, 0]), 0xaaaa);
    }

    #[test]
    fn lut_swap_move_cost() {
        assert_eq!(lut_pin_swap_move_ns(2, 2, 0.05), 0.0);
        // A -> D is faster: only the bias.
        assert_eq!(lut_pin_swap_move_ns(3, 0, 0.05), 0.05);
        // D -> A is slower: bias plus the larger of the comb/setup deltas.
        let cost = lut_pin_swap_move_ns(0, 3, 0.05);
        assert!((cost - (0.05 + (1.040f64 - 0.582).max(0.608 - 0.149))).abs() < 1e-12);
    }

    #[test]
    fn lut_swap_switches() {
        let mut ctx = Ctx::default();
        assert!(lut_pin_swap_enabled(&ctx).unwrap());
        assert_eq!(lut_pin_swap_bias_ns(&ctx).unwrap(), 0.05);
        ctx.env = env(&[
            ("AGRV2K_LUT_PIN_SWAP", "0"),
            ("AGRV2K_LUT_PIN_SWAP_BIAS_NS", "0.2"),
        ]);
        assert!(!lut_pin_swap_enabled(&ctx).unwrap());
        assert_eq!(lut_pin_swap_bias_ns(&ctx).unwrap(), 0.2);
        for bad in ["", "x", "0.1x", "11", "-1", "nan"] {
            ctx.env = env(&[("AGRV2K_LUT_PIN_SWAP_BIAS_NS", bad)]);
            assert!(lut_pin_swap_bias_ns(&ctx).is_err(), "{bad:?}");
        }
        ctx.env = env(&[("AGRV2K_LUT_PIN_SWAP", "yes")]);
        assert!(lut_pin_swap_enabled(&ctx).is_err());
    }

    #[test]
    fn slot_matching() {
        assert!(slot_masks_match(&[]));
        assert!(slot_masks_match(&[0b01, 0b11]));
        assert!(!slot_masks_match(&[0b01, 0b01]));
        // Hall violation: three cells over two slots.
        assert!(!slot_masks_match(&[0b011, 0b011, 0b011]));
        // Needs an augmenting path: the first cell must move off slot 0.
        assert!(slot_masks_match(&[0b011, 0b001]));
    }

    /// A tile X14Y4 with 16 slice bels; SLICE0's I[0] has one feeding pip.
    fn slice_arch(vars: &[(&str, &str)]) -> (Arch, CellIdx) {
        let mut ids = Interner::default();
        let mut dev = Device::default();
        let src = dev.add_wire(ids.intern("SRC"), ids.intern("OMUX"), 14, 4);
        let imux = dev.add_wire(ids.intern("X14Y4_IMUX0"), ids.intern("IMUX"), 14, 4);
        dev.add_pip(
            ids.intern("SRC->IMUX0"),
            ids.intern("PIP"),
            src,
            imux,
            0.1,
            Loc::new(14, 4, 0),
        );
        for z in 0..16 {
            let bel = dev.add_bel(
                ids.intern(&format!("X14Y4_SLICE{z}")),
                ids::GENERIC_SLICE,
                Loc::new(14, 4, z),
                false,
                false,
            );
            if z == 0 {
                dev.add_bel_pin(bel, ids::I0, imux, PortType::In);
            }
        }
        let mut ctx = Ctx::new(ids, dev);
        ctx.env = env(vars);
        let name = ctx.id("lut");
        let cell = ctx.create_cell(name, ids::GENERIC_SLICE);
        ctx.add_input(cell, ids::I0);
        let net_name = ctx.id("n");
        let net = ctx.create_net(net_name);
        ctx.connect_port(cell, ids::I0, net);
        let mut ua = Ua::new(String::new());
        ua.wire_external_feed = vec![1; ctx.dev.wires.len()];
        ua.slice_tiles.insert(tkey(14, 4));
        (Arch { ctx, ua }, cell)
    }

    #[test]
    fn ingress_rule() {
        let (arch, cell) = slice_arch(&[]);
        assert!(slice_data_inputs_have_ingress(&arch, cell, BelId(0), true));

        let (arch, cell) = slice_arch(&[("AGRV2K_MIN_INPUT_INDEG", "2")]);
        assert!(!slice_data_inputs_have_ingress(&arch, cell, BelId(0), true));
        assert_eq!(
            arch.ctx.log.lines(),
            [
                "Info: agrv2k validity: cell 'lut' at X14Y4_SLICE0 has 1 admitted ingress pip(s) for I[0] (AGRV2K_MIN_INPUT_INDEG=2)"
            ]
        );

        // A locked cell keeps the graph fact (>= 1 feed) only.
        let (mut arch, cell) = slice_arch(&[("AGRV2K_MIN_INPUT_INDEG", "2")]);
        arch.ctx.cell_mut(cell).bel_strength = Strength::Locked;
        assert!(slice_data_inputs_have_ingress(&arch, cell, BelId(0), false));

        // An absent pin has no ingress.
        let (arch, cell) = slice_arch(&[]);
        assert!(!slice_data_inputs_have_ingress(
            &arch,
            cell,
            BelId(1),
            false
        ));

        // Only a same-tile OMUX feeder: a free movable cell is rejected.
        let (mut arch, cell) = slice_arch(&[]);
        arch.ua.wire_external_feed[1] = 0;
        assert!(!slice_data_inputs_have_ingress(&arch, cell, BelId(0), true));
        assert_eq!(
            arch.ctx.log.lines(),
            [
                "Info: agrv2k validity: cell 'lut' at X14Y4_SLICE0: I[0] has only same-tile OMUX feeders"
            ]
        );

        // The legacy policy admits everything.
        let (mut arch, cell) = slice_arch(&[("AGRV2K_SOURCE_TYPED_XBAR", "0")]);
        arch.ua.wire_external_feed[1] = 0;
        assert!(slice_data_inputs_have_ingress(&arch, cell, BelId(1), false));
    }

    #[test]
    fn net_cluster_binds_even_slots() {
        let (mut arch, lut) = slice_arch(&[]);
        let ctx = &mut arch.ctx;
        let drv_name = ctx.id("drv");
        let drv = ctx.create_cell(drv_name, ids::GENERIC_SLICE);
        ctx.add_output(drv, ids::F);
        let net = ctx.net_by_name(ctx.find_id("n").unwrap()).unwrap();
        ctx.connect_port(drv, ids::F, net);
        // An already placed user is left alone.
        let placed_name = ctx.id("placed");
        let placed = ctx.create_cell(placed_name, ids::GENERIC_SLICE);
        ctx.add_input(placed, ids::I1);
        ctx.connect_port(placed, ids::I1, net);
        ctx.bind_bel(BelId(2), placed, Strength::Locked);

        pack_net_cluster(&mut arch, "n", false);
        assert_eq!(arch.ctx.cell(drv).bel, BelId(0));
        assert_eq!(arch.ctx.cell(lut).bel, BelId(4));
        assert_eq!(
            arch.ctx.log.lines(),
            ["Info: agrv2k: clustered 'n' producer/consumers (2 cells) at X14Y4 even slots"]
        );
        // An unknown net is ignored.
        pack_net_cluster(&mut arch, "missing", false);
        assert_eq!(arch.ctx.log.lines().len(), 1);
    }

    #[test]
    fn replay_map_rows() {
        let dir = std::env::temp_dir().join(format!("agrv2k-replay-{}", std::process::id()));
        std::fs::write(
            &dir,
            "a,X1Y1_SLICE0\r\nno comma\nb,c,X2Y2_SLICE4\na,X3Y3_SLICE2",
        )
        .unwrap();
        let map = read_replay_map(dir.to_str().unwrap()).unwrap();
        std::fs::remove_file(&dir).unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map["a"], "X3Y3_SLICE2");
        assert_eq!(map["b,c"], "X2Y2_SLICE4");
        assert!(read_replay_map("/nonexistent/replay.csv").is_err());
    }
}
