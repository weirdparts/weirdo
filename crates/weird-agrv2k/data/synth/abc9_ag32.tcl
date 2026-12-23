# Optional ABC9 hook for synth_pads.tcl, intended to be sourced immediately
# after dfflegalize and before the existing `abc -lut $LUT_K -dress` command.
#
# Invocation from the caller (do not source this in the retained/classic path):
#   source $SCRIPT_DIR/abc9_ag32.tcl
#   agrv2k_abc9_map $SCRIPT_DIR $LUT_K
# ABC9 emits ordinary `$lut` cells, so the caller then continues with its
# existing `cells_map.v` techmap.  The
# procedure leaves AG32_FA and all flop/control cells untouched because it
# deliberately does not use abc9 -dff.  This preserves dedicated carry and
# DFFE semantics already owned by the normal legalisation/packer stages.

proc agrv2k_abc9_map {script_dir lut_k} {
    if {$lut_k != 4} {
        error "AGRV2K ABC9 model supports only the AGRV2K LUT4 (got LUT_K=$lut_k)"
    }
    yosys read_verilog -lib -specify $script_dir/ag32_abc9_model.v
    set area 0
    if {[info exists ::env(AGRV2K_ABC9_AREA)]} {
        set area $::env(AGRV2K_ABC9_AREA)
    }
    if {$area ne "0" && $area ne "1"} {
        error "AGRV2K_ABC9_AREA must be 0 or 1 (got '$area')"
    }
    if {$area} {
        # Area mapping: a step-limited (deterministic) deepsyn, then two rounds
        # of &lf with the delay target relaxed.  About 5% fewer LUTs than the
        # default delay-oriented script; costs ~30 s on a 1,500-LUT design.
        set lf "&st;&dch,-f;&lf,-K,4,-R,1000,-C,16,-A,4,-F,8;&mfs"
        yosys scratchpad -set abc9.script "+&st;&deepsyn,-J,30,-S,7;$lf;$lf;&ps"
    }
    yosys abc9
    yosys clean
}
