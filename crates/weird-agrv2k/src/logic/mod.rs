//! LUT/FF core logic, dedicated carry, tile shared controls and route-through footprints, with
//! the routed-netlist validators core logic runs before claiming any bit.

pub mod carry;
pub mod carry_validate;
pub mod control_encode;
pub mod core_logic;
pub mod mcu_endpoint;
pub mod native_endpoint;
pub mod physmap;
pub mod pyval;
pub mod register_input;
pub mod route_through;
pub mod shared_control;
pub mod shared_control_graph;
