//! Behaviour carried over from the reference engine's Python test suite: refusals,
//! packing, placement and routing rules, encodings, table properties, netlist
//! passes and the build ladder, each test naming the Python test it comes from.
//! Cases that only checked Python or C++ source text, tooling this port does
//! not have, or vendor evidence files were not carried over.

mod agrv2k_a_bram;
mod agrv2k_a_support;
mod agrv2k_b_support;

mod agrv2k_a_bram_bridges;
mod agrv2k_a_bram_constants;
mod agrv2k_a_bram_ingress;
mod agrv2k_a_bram_misc;
mod agrv2k_a_bram_outputs;
mod agrv2k_a_carry_reset_fusion;
mod agrv2k_a_external_ingress;
mod agrv2k_a_local_constants;
mod agrv2k_a_lut_pin_swap;
mod agrv2k_a_mcu_ahb;
mod agrv2k_a_native_control;
mod agrv2k_b;
mod agrv2k_b_carry;
mod agrv2k_b_control;
mod agrv2k_b_gclk0;
mod agrv2k_b_misc;
mod agrv2k_b_register;
mod agrv2k_b_special;
mod bitstream_bitgen;
mod bitstream_bram;
mod bitstream_claims;
mod bitstream_routing;
mod bitstream_special;
mod bitstream_validate;
mod emit_gates;
mod emit_graph;
mod emit_tables;
mod front_build_ladder;
mod front_build_ladder_e2e;
mod front_build_passes;
mod front_build_pcf;
mod front_build_qin;
mod logic_io_carry;
mod logic_io_control;
mod logic_io_logic;
mod logic_io_mcu;
mod logic_io_pads;
