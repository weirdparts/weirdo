use super::*;

fn parse(text: &str) -> Fabric {
    toml::from_str(text).unwrap()
}

#[test]
fn external_clock_is_autonomous_and_reserves_its_pad() {
    let mut fabric = parse(
        "external_clock = { pin = \"U0_RX\", max_hz = 500000 }\n[cores.count]\nsource = \"count.v\"\nmodule = \"count\"\noutputs = { lo = \"IO14\", hi = \"IO7\" }\n",
    );
    fabric.cores.get_mut("count").unwrap().verilog = Some("module count(input clk, output lo, output hi); reg [7:0] n=0; always @(posedge clk) n<=n+1'b1; assign lo=n[0]; assign hi=n[7]; endmodule".into());
    let generated = design(&fabric).unwrap();
    assert_eq!(generated.pin_clock_hz, Some(500000));
    let mut selected = fabric.clone();
    for buffer in 0..=5 {
        selected.external_clock.as_mut().unwrap().buffer = Some(buffer);
        assert_eq!(design(&selected).is_ok(), buffer < 5);
    }
    let clock = selected.external_clock.as_mut().unwrap();
    clock.buffer = Some(1);
    clock.enable = Some("IO5".into());
    for buffer in 1..=4 {
        selected.external_clock.as_mut().unwrap().buffer = Some(buffer);
        assert!(design(&selected).unwrap().pin_enable5);
    }
    let clock = selected.external_clock.as_mut().unwrap();
    clock.enable = None;
    clock.second = Some("IO5".into());
    for a in 0..5 {
        let clock = selected.external_clock.as_mut().unwrap();
        clock.buffer = Some(a);
        clock.second_buffer = None;
        assert_eq!(clock.io5_buffer(), Some(if a == 1 { 0 } else { 1 }));
        for b in 0..=5 {
            selected.external_clock.as_mut().unwrap().second_buffer = Some(b);
            assert_eq!(design(&selected).is_ok(), a != b && b < 5);
        }
    }
    let clock = selected.external_clock.as_mut().unwrap();
    clock.second = None;
    clock.second_buffer = Some(1);
    assert!(design(&selected).is_err());
    assert_eq!(generated.clock_mhz, 10);
    assert_eq!(generated.timing_mhz, None);
    assert!(generated.pcf.contains("set_io pin_clock PIN_21"));
    assert!(
        generated
            .verilog
            .contains("AG32_PIN_CLKBUF0 external_clock_buffer")
    );
    let board = board_source(&fabric, 0x20002000, 115200).unwrap();
    assert!(board.contains("CORE_CLOCK_HZ: u32 = 500000"));
    // USB needs the PLL, which keeps running, and nothing in the circuit.
    let mut usb = fabric.clone();
    let port = parse("[cores.usb]\ncore = \"usb0\"\n");
    usb.cores.extend(port.cores);
    let generated = design(&usb).unwrap();
    assert!(generated.usb && !generated.verilog.contains("weird_usb0"));
    assert_eq!(generated.clock_mhz, 20);
    assert_eq!(usb_core(&usb), Some("usb"));
    usb.cores.remove("count");
    assert!(design(&usb).is_err());
    let mut bad = fabric.clone();
    bad.cores.get_mut("count").unwrap().registers = 1;
    assert!(design(&bad).is_err());
    let mut bad = fabric.clone();
    bad.cores
        .get_mut("count")
        .unwrap()
        .outputs
        .insert("extra".into(), "U0_RX".into());
    assert!(design(&bad).is_err());
    let mut bad = fabric.clone();
    bad.core_mhz = Some(10);
    assert!(design(&bad).is_err());
    let mut fast = fabric.clone();
    fast.external_clock.as_mut().unwrap().max_hz = 6_000_000;
    assert_eq!(design(&fast).unwrap().pin_clock_hz, Some(6_000_000));
    for rate in [0, 6_000_001] {
        let mut bad = fabric.clone();
        bad.external_clock.as_mut().unwrap().max_hz = rate;
        assert!(design(&bad).is_err());
    }
    let mut dual = fabric.clone();
    dual.external_clock.as_mut().unwrap().second = Some("IO5".into());
    let generated = design(&dual).unwrap();
    assert!(generated.pin_clock5 && !generated.pin_enable5);
    assert_eq!(generated.pin_clock2_hz, None);
    let mut rated = dual.clone();
    for hz in [1, 7_500_000] {
        rated.external_clock.as_mut().unwrap().second_max_hz = Some(hz);
        let rated_design = design(&rated).unwrap();
        assert_eq!(rated_design.pin_clock2_hz, Some(hz));
        assert_eq!(rated_design.pin_clock_hz, Some(500000));
    }
    for hz in [0, 7_500_001] {
        rated.external_clock.as_mut().unwrap().second_max_hz = Some(hz);
        assert!(design(&rated).is_err());
    }
    let mut unpaired = fabric.clone();
    unpaired.external_clock.as_mut().unwrap().second_max_hz = Some(1);
    assert!(design(&unpaired).is_err());
    unpaired.external_clock.as_mut().unwrap().enable = Some("IO5".into());
    assert!(design(&unpaired).is_err());
    assert!(generated.pcf.contains("set_io pin_clock2 PIN_5"));
    assert!(
        generated
            .verilog
            .contains("AG32_PIN_CLKBUF1 second_clock_buffer")
    );
    assert!(generated.verilog.contains(".clk2(clk2)"));
    for (port, pad) in [("clk2", "IO7"), ("other", "IO5")] {
        let mut bad = dual.clone();
        bad.cores
            .get_mut("count")
            .unwrap()
            .inputs
            .insert(port.into(), pad.into());
        assert!(design(&bad).is_err());
    }
    dual.external_clock.as_mut().unwrap().enable = Some("IO5".into());
    assert!(design(&dual).is_err());
    dual.external_clock.as_mut().unwrap().enable = None;
    dual.external_clock.as_mut().unwrap().second = Some("IO14".into());
    assert!(design(&dual).is_err());
    let mut gated = fabric.clone();
    gated.external_clock.as_mut().unwrap().enable = Some("IO5".into());
    let generated = design(&gated).unwrap();
    assert!(generated.pin_enable5);
    for mode in [EnableMode::Registered, EnableMode::Combinational] {
        let mut explicit = gated.clone();
        explicit.external_clock.as_mut().unwrap().enable_mode = Some(mode);
        let g = design(&explicit).unwrap();
        assert_eq!(g.verilog, generated.verilog);
        assert_eq!(g.pcf, generated.pcf);
        explicit.external_clock.as_mut().unwrap().enable = None;
        assert!(design(&explicit).is_err());
        explicit.external_clock.as_mut().unwrap().second = Some("IO5".into());
        assert!(design(&explicit).is_err());
    }
    assert!(generated.pcf.contains("set_io pin_clock_enable PIN_5"));
    assert!(generated.verilog.contains(".ENA(pin_clock_enable)"));
    gated
        .cores
        .get_mut("count")
        .unwrap()
        .outputs
        .insert("extra".into(), "IO5".into());
    assert!(design(&gated).is_err());
    gated
        .cores
        .get_mut("count")
        .unwrap()
        .outputs
        .remove("extra");
    gated.external_clock.as_mut().unwrap().enable = Some("IO14".into());
    assert!(design(&gated).is_err());
    let mut bad = fabric;
    bad.external_clock.as_mut().unwrap().pin = "IO14".into();
    assert!(design(&bad).is_err());
}

#[test]
fn a_clocked_design_without_registers_takes_the_clock_as_a_port() {
    let fabric =
        parse("[cores.led]\ncore = \"blink\"\npins = { out = \"IO18\" }\nparams = { hz = 2 }\n");
    let design = design(&fabric).unwrap();
    assert_eq!(design.pcf, "set_io led_out PIN_18\n");
    assert!(design.verilog.contains("module weird_blink"));
    assert!(
        design
            .verilog
            .contains("module top(\n  input wire clk,\n  output wire led_out\n);")
    );
    assert!(design.verilog.contains(
        "weird_blink #(.HZ(2), .CLOCK_HZ(10000000)) core_led(.clk(clk), .out(led_out));"
    ));
    assert!(!design.verilog.contains("agrv2k_mcu_ahb_port"));
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("pub led: weird_hal::chip::fabric::Core,"));
    assert!(source.contains("start(0x20002000 as *const u32, false, FABRIC_CLOCK_HZ)"));
}

#[test]
fn usb_takes_no_pins_and_raises_the_clock() {
    let fabric = parse(
        "[cores.usb]\ncore = \"usb0\"\n[cores.led]\ncore = \"blink\"\npins = { out = \"IO18\" }\n",
    );
    let design = design(&fabric).unwrap();
    assert!(design.usb);
    assert_eq!(design.clock_mhz, 20);
    assert_eq!(design.pcf, "set_io led_out PIN_18\n");
    assert!(design.verilog.contains("weird_usb0 core_usb(.clk(clk));"));
    assert!(design.verilog.contains(".CLOCK_HZ(20000000)"));
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("pub usb: weird_hal::chip::usb::UsbSerial,"));
    assert!(source.contains("pub const FABRIC_CLOCK_HZ: u32 = 20000000;"));
    let plain = parse("[cores.led]\ncore = \"blink\"\npins = { out = \"IO18\" }\n");
    assert!(!super::design(&plain).unwrap().usb);
    assert!(
        parse("[cores.usb]\ncore = \"usb0\"\npins = { dp = \"IO7\" }\n")
            .validate()
            .is_err()
    );
}

#[test]
fn core_mhz_runs_cores_on_a_second_clock() {
    let cores = "[cores.pwm]\ncore = \"pwm\"\npins = { out = \"IO18\" }\n";
    let design = design(&parse(&format!("clock_mhz = 168\ncore_mhz = 84\n{cores}"))).unwrap();
    assert_eq!(design.clock_mhz, 168);
    assert_eq!(design.timing_mhz, Some(84));
    assert_eq!(design.core_instances, ["core_pwm", "weird_bus_cdc"]);
    assert!(design.verilog.contains("module weird_bus_cdc"));
    assert!(
        design
            .verilog
            .contains("weird_pwm core_pwm(.clk(clk), .bus_we(")
    );
    let same = design_of(&format!("clock_mhz = 100\ncore_mhz = 100\n{cores}"));
    assert_eq!(same.timing_mhz, None);
    assert!(same.core_instances.is_empty());
    assert!(!same.verilog.contains("weird_bus_cdc"));
    assert!(super::design(&parse(&format!("clock_mhz = 168\ncore_mhz = 50\n{cores}"))).is_err());
    assert_eq!(
        design_of(&format!("clock_mhz = 200\ncore_mhz = 100\n{cores}")).timing_mhz,
        Some(100)
    );
    assert!(super::design(&parse(&format!("clock_mhz = 248\ncore_mhz = 124\n{cores}"))).is_err());
    assert!(super::design(&parse(&format!("clock_mhz = 45\n{cores}"))).is_ok());
    let blink = "[cores.led]\ncore = \"blink\"\npins = { out = \"IO18\" }\n";
    for mhz in [13, 45, 55, 101, 177, 199, 220, 248] {
        assert!(super::design(&parse(&format!("clock_mhz = {mhz}\n{blink}"))).is_ok());
    }
    for mhz in [2, 250] {
        assert!(super::design(&parse(&format!("clock_mhz = {mhz}\n{blink}"))).is_err());
    }
    assert_eq!(
        design_of(&format!("clock_mhz = 200\ncore_mhz = 100\n{blink}")).timing_mhz,
        Some(100)
    );
    assert_eq!(
        design_of(&format!("clock_mhz = 120\ncore_mhz = 240\n{cores}")).timing_mhz,
        Some(240)
    );
    assert!(super::design(&parse(&format!("clock_mhz = 100\ncore_mhz = 177\n{cores}"))).is_err());
}

#[test]
fn a_master_core_on_the_core_clock_goes_through_a_handshake() {
    let mut fabric = parse(
        "clock_mhz = 168\ncore_mhz = 84\n[cores.copier]\nsource = \"copier.v\"\nmodule = \"copier\"\nmaster = true\n",
    );
    fabric.cores.get_mut("copier").unwrap().verilog = Some("module copier(); endmodule".into());
    let verilog = design(&fabric).unwrap().verilog;
    assert!(verilog.contains(".m_haddr(mc_haddr)"));
    assert!(verilog.contains("assign m_haddr = mbr_haddr;"));
    assert!(verilog.contains("module weird_master_cdc"));
}

fn design_of(text: &str) -> Design {
    design(&parse(text)).unwrap()
}

#[test]
fn fast_clocks_add_a_bus_wait_state() {
    let cores = "[cores.pwm]\ncore = \"pwm\"\npins = { out = \"IO18\" }\n";
    let slow = design(&parse(cores)).unwrap().verilog;
    assert!(slow.contains("assign hrdata = bus_core"));
    assert!(!slow.contains("bus_wait"));
    let fast = design(&parse(&format!("clock_mhz = 100\n{cores}")))
        .unwrap()
        .verilog;
    assert!(fast.contains("assign hrdata = bus_rdata;"));
    assert!(fast.contains("assign bus_mux = bus_core"));
    assert!(fast.contains("bus_write <= bus_step & bus_writing;"));
    assert!(slow.contains("wire bus_sel = htrans[1] & !haddr[31] & haddr[30] & haddr[29];"));
    assert!(fast.contains("q_hi <= !haddr[31] & haddr[30] & haddr[29];"));
    assert!(fast.contains("bus_addr <= q_addr;"));
}

#[test]
fn a_scope_watches_board_pins_and_other_cores() {
    let fabric = parse(
        "[cores.dim]\ncore = \"pwm\"\npins = { out = \"IO7\" }\n[cores.la]\ncore = \"scope\"\npins = { p0 = \"dim.out\", p2 = \"IO26\" }\n",
    );
    let design = design(&fabric).unwrap();
    assert!(design.verilog.contains(".p0(dim_out)"));
    assert!(design.verilog.contains(".p2(in_la_p2)"));
    assert!(design.verilog.contains(".p7(1'b0)"));
    assert!(design.pcf.contains("set_io la_p2 PIN_26"));
    assert!(!design.pcf.contains("la_p0"));
    assert!(
        board_source(&fabric, 0x2000_2000, 115_200)
            .unwrap()
            .contains("weird_hal::chip::fabric::Scope::at(")
    );
    for bad in ["p0 = \"nope.out\"", "p0 = \"dim.in\""] {
        let toml = format!(
            "[cores.dim]\ncore = \"pwm\"\npins = {{ out = \"IO7\" }}\n[cores.la]\ncore = \"scope\"\npins = {{ {bad} }}\n"
        );
        assert!(super::design(&parse(&toml)).is_err(), "{bad}");
    }
    let dotted = "[cores.led]\ncore = \"blink\"\npins = { out = \"dim.out\" }\n";
    assert!(super::design(&parse(dotted)).is_err());
}

#[test]
fn timing_names_cores_and_pins() {
    let cores = "[cores.dim]\ncore = \"pwm\"\npins = { out = \"IO7\" }\n[cores.led]\ncore = \"blink\"\npins = { out = \"IO18\" }\n";
    let design = design(&parse(&format!(
            "{cores}[timing]\nmulticycle = {{ dim = 2 }}\nfalse_paths = [\"led\"]\noutput_delay_ns = {{ IO7 = 2.5 }}\n"
        )))
        .unwrap();
    assert_eq!(design.multicycle["core_dim"], 2);
    assert_eq!(design.false_paths, ["core_led"]);
    assert_eq!(design.output_delay_ns["dim_out"], 2.5);
    for bad in [
        "[timing]\nmulticycle = { nope = 2 }\n",
        "[timing]\nmulticycle = { dim = 0 }\n",
        "[timing]\ninput_delay_ns = { IO26 = 1.0 }\n",
        "[timing]\noutput_delay_ns = { IO7 = -1.0 }\n",
    ] {
        assert!(
            super::design(&parse(&format!("{cores}{bad}"))).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn clock_mhz_sets_the_pll_rate() {
    let fabric =
        parse("clock_mhz = 100\n[cores.led]\ncore = \"blink\"\npins = { out = \"IO18\" }\n");
    let design = design(&fabric).unwrap();
    assert_eq!(design.clock_mhz, 100);
    assert!(design.verilog.contains(".CLOCK_HZ(100000000)"));
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("pub const FABRIC_CLOCK_HZ: u32 = 100000000;"));
    assert!(
        parse("clock_mhz = 199\n[cores.led]\ncore = \"blink\"\npins = { out = \"IO18\" }\n")
            .validate()
            .is_ok()
    );
    let usb = "[cores.usb]\ncore = \"usb0\"\n";
    assert_eq!(
        super::design(&parse(&format!("clock_mhz = 60\n{usb}")))
            .unwrap()
            .clock_mhz,
        60
    );
    for mhz in [10, 40, 120] {
        assert!(
            parse(&format!("clock_mhz = {mhz}\n{usb}"))
                .validate()
                .is_err()
        );
    }
}

#[test]
fn a_project_core_can_master_the_bus() {
    let mut fabric =
        parse("[cores.copier]\nsource = \"copier.v\"\nmodule = \"copier\"\nmaster = true\n");
    fabric.cores.get_mut("copier").unwrap().verilog = Some("module copier(); endmodule".into());
    let design = design(&fabric).unwrap();
    assert!(
        design
            .verilog
            .contains("MCU_SLAVE_AHB_HADDR31 master_haddr31(.DOUT(m_haddr[31]));")
    );
    assert!(
        design
            .verilog
            .contains("MCU_SLAVE_AHB_HRDATA0 master_hrdata0(.DIN(m_hrdata[0]));")
    );
    assert!(design.verilog.contains(".m_hready(mc_hready)"));
    assert!(design.verilog.contains("mq_rdata <= mbr_lane[31:0];"));
    let mut two = fabric.clone();
    two.cores
        .insert("other".into(), fabric.cores["copier"].clone());
    assert!(super::design(&two).is_err());
    assert!(
        parse("[cores.led]\ncore = \"blink\"\nmaster = true\npins = { out = \"IO18\" }\n")
            .validate()
            .is_err()
    );
}

#[test]
fn quad_spi_and_mac_cores() {
    let fabric = parse(
        "[cores.flash]\ncore = \"qspi0\"\npins = { sck = \"IO14\", cs = \"IO11\", io0 = \"IO8\", io1 = \"IO9\", io2 = \"IO10\", io3 = \"IO13\" }\n[cores.eth]\ncore = \"mac0\"\npins = { ref_clk = \"IO7\", crs_dv = \"IO12\", rxd0 = \"IO26\", rxd1 = \"IO27\", txd0 = \"IO28\", txd1 = \"IO29\", tx_en = \"IO31\", mdc = \"IO1\", mdio = \"IO5\" }\n",
    );
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("weird_hal::chip::spi::Spi0::new_quad()"));
    assert!(source.contains("weird_hal::chip::mac::Mac::new(clock_hz)"));
    let both = parse(
        "[cores.a]\ncore = \"spi0\"\npins = { sck = \"IO7\", mosi = \"IO8\", miso = \"IO9\", cs = \"IO10\" }\n[cores.b]\ncore = \"qspi0\"\npins = { sck = \"IO14\", cs = \"IO11\", io0 = \"IO12\", io1 = \"IO13\", io2 = \"IO26\", io3 = \"IO27\" }\n",
    );
    assert!(both.validate().is_err());
}

#[test]
fn adc_cores_request_dma_on_their_own_line() {
    let fabric = parse("[cores.a]\ncore = \"adc0\"\n[cores.b]\ncore = \"adc2\"\n");
    let design = design(&fabric).unwrap();
    assert!(design.verilog.contains("MCU_DMA_BREQ0 lane_request"));
    assert!(design.verilog.contains("MCU_DMA_CLR2 lane_clear"));
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("Adc::at(0x60000000, CORE_CLOCK_HZ, 0)"));
    assert!(source.contains("Adc::at(0x60000100, CORE_CLOCK_HZ, 2)"));
}

#[test]
fn dac_keeps_its_output_pin() {
    let fabric = parse("[cores.dac]\ncore = \"dac0\"\n");
    let built = design(&fabric).unwrap();
    assert_eq!(built.pcf, "");
    assert!(built.verilog.contains("MCU_DAC0_DIN9"));
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("pub dac: weird_hal::chip::fabric::Dac,"));
    let clash = parse(
        "[cores.dac]\ncore = \"dac0\"\n[cores.led]\ncore = \"blink\"\npins = { out = \"IO11\" }\n",
    );
    let error = design(&clash).err().unwrap().to_string();
    assert!(error.contains("both use pin IO11"), "{error}");
}

#[test]
fn uart_flow_control_pins() {
    let fabric = parse(
        "[cores.link]\ncore = \"uart1\"\npins = { tx = \"IO13\", rx = \"IO26\", cts = \"IO5\", rts = \"IO7\" }\n",
    );
    let built = design(&fabric).unwrap();
    assert!(built.verilog.contains("weird_uart1 #(.USED(15))"));
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("Uart1::new(clock_hz, 115200).with_flow_control(true, true)"));
    let rts_only = parse(
        "[cores.link]\ncore = \"uart2\"\npins = { tx = \"IO13\", rx = \"IO26\", rts = \"IO7\" }\n",
    );
    assert!(
        design(&rts_only)
            .unwrap()
            .verilog
            .contains("weird_uart2 #(.USED(7))")
    );
    let source = board_source(&rts_only, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains(".with_flow_control(false, true)"));
    let plain = parse("[cores.link]\ncore = \"uart2\"\npins = { tx = \"IO13\", rx = \"IO26\" }\n");
    assert!(
        !board_source(&plain, 0x2000_2000, 115_200)
            .unwrap()
            .contains("with_flow_control")
    );
    let no_rx = parse("[cores.link]\ncore = \"uart2\"\npins = { tx = \"IO13\", cts = \"IO26\" }\n");
    assert!(design(&no_rx).is_err());
}

#[test]
fn cmp0_unit() {
    let unit2 = parse("[cores.cmp]\ncore = \"cmp0\"\nparams = { unit = 2 }\n");
    assert!(
        design(&unit2)
            .unwrap()
            .verilog
            .contains("weird_cmp0 #(.UNIT(2))")
    );
    let unit3 = parse("[cores.cmp]\ncore = \"cmp0\"\nparams = { unit = 3 }\n");
    assert!(design(&unit3).is_err());
}

#[test]
fn three_adcs() {
    let fabric = parse("[cores.a]\ncore = \"adc1\"\n[cores.b]\ncore = \"adc2\"\n");
    let built = design(&fabric).unwrap();
    assert!(built.verilog.contains("MCU_ADC1_EOC") && built.verilog.contains("MCU_ADC2_EOC"));
}

#[test]
fn dac1_cmp0_and_their_pins() {
    let fabric = parse("[cores.out]\ncore = \"dac1\"\n[cores.cmp]\ncore = \"cmp0\"\n");
    let built = design(&fabric).unwrap();
    assert_eq!(built.pcf, "");
    assert!(built.verilog.contains("MCU_DAC1_DIN9") && built.verilog.contains("MCU_CMP0_OUT1"));
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("weird_hal::chip::fabric::Comparator::at("));
    let clash = parse(
        "[cores.out]\ncore = \"dac1\"\n[cores.led]\ncore = \"blink\"\npins = { out = \"IO12\" }\n",
    );
    let error = design(&clash).err().unwrap().to_string();
    assert!(error.contains("both use pin IO12"), "{error}");
}

#[test]
fn adc_takes_no_pins() {
    let fabric = parse("[cores.adc]\ncore = \"adc0\"\n[cores.dac]\ncore = \"dac0\"\n");
    let built = design(&fabric).unwrap();
    assert_eq!(built.pcf, "");
    assert!(built.verilog.contains("MCU_ADC0_EOC"));
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("weird_hal::chip::fabric::Adc::at("));
}

#[test]
fn every_processor_peripheral_has_its_handle_once() {
    let fabric = parse(
        "[cores.a]\ncore = \"uart3\"\npins = { tx = \"IO13\", rx = \"IO26\" }\n[cores.b]\ncore = \"spi1\"\npins = { sck = \"IO14\", mosi = \"IO19\", cs = \"IO7\", miso = \"IO5\" }\n[cores.c]\ncore = \"i2c1\"\npins = { scl = \"IO9\", sda = \"IO8\" }\n[cores.d]\ncore = \"i2c0\"\npins = { scl = \"IO10\", sda = \"IO11\" }\n",
    );
    let design = design(&fabric).unwrap();
    assert!(design.verilog.contains("MCU_UART3_TXD txd(.DIN(tx));"));
    assert!(
        design
            .verilog
            .contains("MCU_SPI1_MISO lane_miso(.DOUT(sync));")
    );
    assert!(design.verilog.contains("MCU_I2C1_SDA_IN lane_sda_in"));
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("a: weird_hal::chip::uart::Uart3::new(clock_hz, 115200),"));
    assert!(source.contains("b: weird_hal::chip::spi::Spi1::new(),"));
    assert!(source.contains("c: weird_hal::chip::i2c::I2c1::new(clock_hz),"));
    assert!(source.contains("d: weird_hal::chip::i2c::I2c0::new(clock_hz),"));
    let twice = parse(
        "[cores.a]\ncore = \"uart2\"\npins = { tx = \"IO13\", rx = \"IO26\" }\n[cores.b]\ncore = \"uart2\"\npins = { tx = \"IO14\", rx = \"IO5\" }\n",
    );
    assert!(twice.validate().is_err());
    let pwms = parse(
        "[cores.a]\ncore = \"pwm\"\npins = { out = \"IO13\" }\n[cores.b]\ncore = \"pwm\"\npins = { out = \"IO14\" }\n",
    );
    assert!(pwms.validate().is_ok());
}

#[test]
fn timer_cores_build_only_their_used_lanes() {
    let fabric =
        parse("[cores.t]\ncore = \"gptimer1\"\npins = { ch1 = \"IO19\", in2 = \"IO26\" }\n");
    let design = design(&fabric).unwrap();
    assert!(
        design
            .verilog
            .contains("weird_gptimer1 #(.USED(66)) core_t(")
    );
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("t: weird_hal::chip::timer::Timer1::new(clock_hz, 0x42),"));
    let can = parse("[cores.bus]\ncore = \"can0\"\npins = { tx = \"IO13\", rx = \"IO14\" }\n");
    assert!(
        super::design(&can)
            .unwrap()
            .verilog
            .contains("MCU_CAN0_RX lane_rx(.DOUT(sync[1]));")
    );
    let source = board_source(&can, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("bus: weird_hal::chip::can::Can::new(clock_hz, 125_000),"));
    let keyword = parse("[cores.loop]\ncore = \"gptimer0\"\npins = { ch0 = \"IO13\" }\n");
    assert!(keyword.validate().is_err());
    let none = parse("[cores.t]\ncore = \"gptimer4\"\npins = {}\n");
    assert!(none.validate().is_err());
    let twice = parse(
        "[cores.a]\ncore = \"gptimer0\"\npins = { ch0 = \"IO13\" }\n[cores.b]\ncore = \"gptimer0\"\npins = { ch1 = \"IO14\" }\n",
    );
    assert!(twice.validate().is_err());
}

#[test]
fn gpio_port_cores_build_their_lanes_and_exclude_shared_timers() {
    let fabric = parse("[cores.p]\ncore = \"gpio2\"\npins = { o1 = \"IO13\", i3 = \"IO14\" }\n");
    let both = parse("[cores.p]\ncore = \"gpio2\"\npins = { o1 = \"IO13\", i1 = \"IO14\" }\n");
    assert!(both.validate().is_err());
    assert!(
        design(&fabric)
            .unwrap()
            .verilog
            .contains("weird_port2 #(.USED(2050)) core_p(")
    );
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("p: weird_hal::chip::port::Port2::new(0x0802),"));
    let shared = parse(
        "[cores.p]\ncore = \"gpio1\"\npins = { o0 = \"IO13\" }\n[cores.t]\ncore = \"gptimer1\"\npins = { ch0 = \"IO14\" }\n",
    );
    assert!(shared.validate().is_err());
}

#[test]
fn register_cores_share_the_bus_in_name_order() {
    let mut fabric = parse(
        "[cores.dim]\ncore = \"pwm\"\npins = { out = \"IO7\" }\n[cores.console]\ncore = \"uart0\"\npins = { tx = \"U0_TX\", rx = \"U0_RX\" }\n[cores.count]\nsource = \"fabric/count.v\"\nmodule = \"count\"\nregisters = 5\ninputs = { tick = \"IO26\" }\n",
    );
    assert!(
        fabric.validate().is_err(),
        "the project source is not read yet"
    );
    fabric.cores.get_mut("count").unwrap().verilog = Some("module count(); endmodule".into());
    let design = design(&fabric).unwrap();
    assert_eq!(
        design.pcf,
        "set_io console_rx PIN_21\nset_io console_tx PIN_20\nset_io count_tick PIN_26\nset_io dim_out PIN_7\n"
    );
    assert!(design.verilog.contains("agrv2k_mcu_ahb_port bus_port("));
    assert!(
        design
            .verilog
            .contains("module top(\n  input wire console_rx,")
    );
    assert!(design.verilog.contains(
        "assign hrdata = bus_core == 3'd0 ? rdata_count : bus_core == 3'd1 ? rdata_dim : 32'd0;"
    ));
    assert!(design.verilog.contains(
            "count core_count(.clk(clk), .bus_we(bus_write & (bus_core == 3'd0)), .bus_addr(bus_addr[2:0]), .bus_wdata(wdata), .bus_rdata(rdata_count), .tick(in_count_tick));"
        ));
    assert!(design.verilog.contains(
            "LUT #(.K(4), .INIT(16'haaaa)) buffer_count_tick(.I({3'b000, count_tick}), .Q(in_count_tick));"
        ));
    assert!(design.verilog.contains("weird_pwm core_dim(.clk(clk), .bus_we(bus_write & (bus_core == 3'd1)), .bus_addr(bus_addr[2:0])"));
    let source = board_source(&fabric, 0x2000_2000, 115_200).unwrap();
    assert!(source.contains("pub count: weird_hal::chip::fabric::Registers<5>,"));
    assert!(source.contains("count: weird_hal::chip::fabric::Registers::at(0x60000000),"));
    assert!(source.contains("dim: weird_hal::chip::fabric::Pwm::at(0x60000100, CORE_CLOCK_HZ),"));
    assert!(source.contains("console: weird_hal::chip::uart::Uart0::new(clock_hz, 115200),"));
    // IO26 is a JTAG pin until the debug port is narrowed.
    assert!(source.contains("as *const u32, true, FABRIC_CLOCK_HZ)"));
}

#[test]
fn bidirectional_pins_interrupts_and_pull_ups() {
    let mut fabric = parse(
        "pull_ups = [\"IO5\", \"IO13\"]\n[cores.pins]\ncore = \"gpio\"\npins = { p0 = \"IO8\", p2 = \"IO26\" }\n[cores.bus]\ncore = \"i2c0\"\npins = { scl = \"IO13\", sda = \"IO5\" }\n[cores.flash]\ncore = \"spi0\"\npins = { sck = \"IO9\", mosi = \"IO10\", miso = \"IO11\", cs = \"IO12\" }\n[cores.tick]\nsource = \"t.v\"\nmodule = \"tick\"\ninterrupt = true\ninouts = { line = \"IO14\" }\n",
    );
    fabric.cores.get_mut("tick").unwrap().verilog = Some("module tick(); endmodule".into());
    let design = design(&fabric).unwrap();
    assert_eq!(design.pull_ups, "PIN_5,PIN_13");
    let pads = super::design(&parse(
            "slow_slew = [\"IO7\"]\nbus_hold = [\"IO26\", \"IO5\"]\n[cores.led]\ncore = \"blink\"\npins = { out = \"IO7\" }\n",
        ))
        .unwrap()
        .pads;
    assert_eq!(pads["slow_slew"], ["PIN_7"]);
    assert_eq!(pads["bus_hold"], ["PIN_5", "PIN_26"]);
    assert!(!pads.contains_key("open_drain"));
    assert!(design.pcf.contains("set_io bus_sda PIN_5\n"));
    assert!(design.verilog.contains("  inout wire bus_scl,\n"));
    assert!(design.verilog.contains(
        "  wire out_bus_sda, oe_bus_sda;\n  assign bus_sda = oe_bus_sda ? out_bus_sda : 1'bz;\n"
    ));
    assert!(design.verilog.contains(
        "LUT #(.K(4), .INIT(16'haaaa)) buffer_bus_sda(.I({3'b000, bus_sda}), .Q(in_bus_sda));"
    ));
    assert!(
        design
            .verilog
            .contains(".sda_in(in_bus_sda), .sda_out(out_bus_sda), .sda_oe(oe_bus_sda));")
    );
    // Pins the gpio core was not given are tied off; its interrupt is line 0.
    assert!(design.verilog.contains(".p1_in(1'b0), .p1_out(), .p1_oe()"));
    assert!(
        design
            .verilog
            .contains("MCU_IRQ0 interrupt_0(.DOUT(irq_pins));")
    );
    assert!(
        design
            .verilog
            .contains("MCU_IRQ1 interrupt_1(.DOUT(irq_tick));")
    );
    assert!(
        design
            .verilog
            .contains(".line_oe(oe_tick_line), .irq(irq_tick));")
    );
    let source = board_source(&fabric, 0x8001_0000, 115_200).unwrap();
    assert!(source.contains("pub pins: weird_hal::chip::fabric::Gpio,"));
    assert!(source.contains("pins_irq: weird_hal::chip::fabric::Interrupt::new(0),"));
    assert!(source.contains("tick_irq: weird_hal::chip::fabric::Interrupt::new(1),"));
    assert!(source.contains("bus: weird_hal::chip::i2c::I2c0::new(clock_hz),"));
    assert!(source.contains("flash: weird_hal::chip::spi::Spi0::new(),"));
    assert!(source.contains("start(0x80010000 as *const u32, true, FABRIC_CLOCK_HZ)"));
}

#[test]
fn mistakes_are_named() {
    for (text, message) in [
        ("", "at least one core"),
        ("[cores.a]\ncore = \"nope\"\n", "unknown library core nope"),
        (
            "[cores.a]\ncore = \"blink\"\n",
            "needs pins for exactly: out",
        ),
        (
            "[cores.a]\ncore = \"blink\"\npins = { out = \"IO2\" }\n",
            "IO2 is not a fabric pin",
        ),
        (
            "[cores.a]\ncore = \"blink\"\npins = { out = \"IO7\" }\n[cores.b]\ncore = \"blink\"\npins = { out = \"IO7\" }\n",
            "both use pin IO7",
        ),
        (
            "[cores.a]\ncore = \"blink\"\npins = { out = \"IO7\" }\nparams = { speed = 1 }\n",
            "no parameter speed",
        ),
        (
            "[cores.a]\ncore = \"blink\"\nsource = \"a.v\"\n",
            "exactly one of `core` and `source`",
        ),
        ("[cores.a]\nsource = \"a.v\"\n", "`source` needs `module`"),
        (
            "[cores.a]\ncore = \"gpio\"\n",
            "takes one or more of the pins",
        ),
        (
            "pull_ups = [\"IO3\"]\n[cores.a]\ncore = \"blink\"\npins = { out = \"IO7\" }\n",
            "fabric pull_ups",
        ),
        (
            "[cores.a]\ncore = \"i2c0\"\npins = { scl = \"IO7\", sda = \"IO8\" }\n[cores.b]\ncore = \"i2c0\"\npins = { scl = \"IO9\", sda = \"IO10\" }\n",
            "single `i2c0` core",
        ),
        (
            "[cores.A]\ncore = \"blink\"\npins = { out = \"IO7\" }\n",
            "lowercase Rust identifiers",
        ),
    ] {
        let error = format!("{:#}", parse(text).validate().unwrap_err());
        assert!(error.contains(message), "{text:?}: {error}");
    }
}

#[test]
fn source_specific_timing_resolves_both_cores_and_refuses_ambiguous_rules() {
    let cores = "[cores.dim]\ncore = \"pwm\"\npins = { out = \"IO7\" }\n[cores.led]\ncore = \"blink\"\npins = { out = \"IO18\" }\n";
    let d = design(&parse(&format!(
        "{cores}[timing]\npaths = [{{ from = 'led', to = 'dim', multicycle = 3 }}]\n"
    )))
    .unwrap();
    assert_eq!(d.paths[0].from, "core_led");
    assert_eq!(d.paths[0].to, "core_dim");
    assert_eq!(d.paths[0].multicycle, Some(3));
    for rule in [
        "{ from = 'nope', to = 'dim', multicycle = 2 }",
        "{ from = 'led', to = 'nope', false_path = true }",
        "{ from = 'led', to = 'dim' }",
        "{ from = 'led', to = 'dim', multicycle = 0 }",
        "{ from = 'led', to = 'dim', multicycle = 2, false_path = true }",
        "{ from = 'led', to = 'dim', multicycle = 2 }, { from = 'led', to = 'dim', false_path = true }",
    ] {
        assert!(
            design(&parse(&format!("{cores}[timing]\npaths = [{rule}]\n"))).is_err(),
            "{rule}"
        );
    }
}

const COUNTERS: &str = "// module edges (fake);
module edges #(parameter W = 4) (
  input wire clk, // the clock
  output wire out
);
  reg [15:0] count = 0;
  wire \"endmodule\";
  half #(.N(2)) inner (.clk(clk), .seen(out));
  always @(posedge clk) count <= count + 1;
endmodule
module half (clk, seen);
  input clk;
  output seen;
  reg [3:0] slow;
endmodule
";

fn capturing(signals: &str) -> Result<Fabric> {
    let mut fabric: Fabric = toml::from_str(&format!(
        "[capture]\nsignals = {signals}\n[cores.edges]\nsource = \"fabric/edges.v\"\nmodule = \"edges\"\noutputs = {{ out = \"IO7\" }}\n[cores.lights]\ncore = \"gpio\"\npins = {{ p0 = \"IO18\" }}\n[cores.usb]\ncore = \"usb0\"\n"
    ))?;
    fabric.read_sources(&|_| Ok(COUNTERS.into()))?;
    Ok(fabric)
}

#[test]
fn captured_signals_come_out_of_their_modules() {
    let fabric =
        capturing("[\"edges.count[7:0]\", \"edges.inner.slow[3]\", \"lights.p0\"]").unwrap();
    let design = design(&fabric).unwrap();
    let v = &design.verilog;
    for line in [
        "  output wire out\n, output wire [7:0] weird_tap_0, output wire [0:0] weird_tap_1);",
        "  half #(.N(2)) inner (.weird_tap_1(weird_tap_1), .clk(clk), .seen(out));",
        "assign weird_tap_0 = count[7:0]; endmodule",
        "module half (clk, seen, weird_tap_1); output wire [0:0] weird_tap_1;",
        "assign weird_tap_1 = slow[3]; endmodule",
        "  wire [7:0] weird_tap_0;\n  wire [0:0] weird_tap_1;",
        "core_edges(.clk(clk), .weird_tap_0(weird_tap_0), .weird_tap_1(weird_tap_1), ",
        ".probes({in_lights_p0, weird_tap_1, weird_tap_0})",
        "weird_capture #(.WIDTH(10), .KEY(",
    ] {
        assert!(v.contains(line), "{line}\n{v}");
    }
    // Lines stay where they were.
    let part = &design.parts[0];
    assert_eq!(part.lines, COUNTERS.lines().count());
    // The recorder comes after the cores that the program uses, and has no handle.
    assert_eq!(
        addresses(&fabric).unwrap(),
        [("lights".to_owned(), 0x6000_0000)]
    );
    assert!(v.contains("bus_core == 3'd1 ? rdata_weird_capture"));
    let board = board_source(&fabric, 0, 0).unwrap();
    assert!(board.contains("UsbSerial::new().with_capture()"));
    assert!(!board.contains("weird_capture"));

    let recorder = recorder(&fabric).unwrap().unwrap();
    assert_eq!(recorder.hz, core_hz(&fabric));
    assert_eq!(
        recorder.signals.iter().map(|s| s.width).collect::<Vec<_>>(),
        [8, 1, 1]
    );
    assert!(v.contains(&format!(".KEY({})", recorder.key)));
    let other = capturing("[\"edges.count[8:1]\"]").unwrap();
    assert_ne!(super::recorder(&other).unwrap().unwrap().key, recorder.key);
}

#[test]
fn a_capture_that_cannot_work_says_why() {
    for (signals, reason) in [
        ("[]", "at least one signal"),
        ("[\"count\"]", "can't read \"count\""),
        ("[\"edges.count[a]\"]", "can't read"),
        ("[\"other.x\"]", "no core \"other\""),
        ("[\"edges.nothing\"]", "module edges has no signal nothing"),
        ("[\"edges.gone.x\"]", "module edges has no part gone"),
        ("[\"lights.enable\"]", "only shows its pins"),
        (
            "[\"edges.count[15:0]\", \"edges.count[16:0]\"]",
            "up to 18 bits, and its signals have 33",
        ),
    ] {
        let error = capturing(signals)
            .and_then(|fabric| design(&fabric))
            .unwrap_err();
        assert!(
            format!("{error:#}").contains(reason),
            "{signals}: {error:#}"
        );
    }
    let mut fabric = capturing("[\"edges.out\"]").unwrap();
    fabric.cores.remove("usb");
    assert!(
        design(&fabric)
            .unwrap_err()
            .to_string()
            .contains("Add a core with core = \"usb0\"")
    );
}

#[test]
fn arduino_and_python_get_a_list_of_what_the_circuit_connects() {
    let fabric = parse(
        "[cores.bus]\ncore = \"spi\"\npins = { sck = \"IO9\", mosi = \"IO10\" }\n[cores.link]\ncore = \"uart1\"\npins = { tx = \"U0_TX\", rx = \"U0_RX\" }\n[cores.motor]\ncore = \"gptimer4\"\npins = { ch1 = \"IO12\" }\n[cores.more]\ncore = \"gpio\"\npins = { p0 = \"IO1\" }\n[cores.port]\ncore = \"gpio1\"\npins = { o0 = \"IO19\", i1 = \"IO26\" }\n",
    );
    const NONE: u32 = u32::MAX;
    assert_eq!(
        connections(&fabric).unwrap(),
        [
            // An unused MISO reads 0.
            [0x0003_0003, 0x6000_0000, 0xffff_0a09, NONE, NONE, NONE],
            [0x0005_0102, 0, 0xff15_ff14, NONE, NONE, NONE],
            [0, 0x6000_0100, 0xffff_ff01, NONE, NONE, NONE],
            [0x0002_0406, 0, 0xffff_0cff, NONE, NONE, NONE],
            [0x0201_0101, 0, 0xffff_ff13, NONE, 0xffff_1aff, NONE],
        ]
    );
    assert!(design(&fabric).unwrap().verilog.contains(".miso(1'b0)"));
    assert_eq!(usb_core(&fabric), None);
}
