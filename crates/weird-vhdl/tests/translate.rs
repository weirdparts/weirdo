use std::collections::BTreeMap;
use weird_vhdl::{Direction, Modules, Options, Output, Root, entities, translate};

const LIBRARIES: &str = "library ieee; use ieee.std_logic_1164.all; use ieee.numeric_std.all;\n";

fn files(files: &[(&str, &str)]) -> BTreeMap<String, String> {
    files
        .iter()
        .map(|(path, text)| (path.to_string(), format!("{LIBRARIES}{text}")))
        .collect()
}

fn hardware(text: &str) -> Output {
    let options = Options {
        hardware: true,
        ..Options::default()
    };
    translate(&files(&[("a.vhd", text)]), &Modules::new(), options)
}

fn problems(output: &Output) -> Vec<String> {
    let line =
        |p: &weird_vhdl::Problem| format!("{}:{}:{}: {}", p.path, p.pos.line, p.pos.col, p.text);
    output.problems.iter().map(line).collect()
}

const COUNTER: &str = "entity Counter is
  generic (WIDTH : positive := 4);
  port (Clk, Reset : in std_logic; Count : out unsigned(WIDTH - 1 downto 0));
end entity;
architecture rtl of Counter is
  signal value : unsigned(Count'range) := (others => '0');
begin
  process (Clk) begin
    if rising_edge(Clk) then
      if Reset = '1' then value <= (others => '0'); else value <= value + 1; end if;
    end if;
  end process;
  Count <= value;
end architecture;
";

#[test]
fn an_entity_is_a_module_whose_lines_know_their_vhdl() {
    let output = hardware(COUNTER);
    assert_eq!(problems(&output), Vec::<String>::new());
    let [module] = &output.modules[..] else {
        panic!("{:?}", output.modules)
    };
    assert_eq!(module.entity, "Counter");
    assert_eq!(module.ports, ["Clk", "Reset", "Count"]);
    assert_eq!(module.text.lines().count(), module.lines.len());
    let line = |text: &str| {
        let found = module.text.lines().position(|line| line.contains(text));
        module.lines[found.unwrap_or_else(|| panic!("{}", module.text))].clone()
    };
    assert_eq!(line("posedge"), ("a.vhd".into(), 9));
    assert_eq!(line("value + "), ("a.vhd".into(), 11));
}

#[test]
fn each_set_of_generics_is_a_module() {
    let text = format!(
        "{COUNTER}{LIBRARIES}entity top is port (clk : in std_logic; q : out std_logic); end;
architecture rtl of top is
  signal a : unsigned(3 downto 0); signal b, c : unsigned(7 downto 0);
begin
  one : entity work.counter port map (clk, '0', a);
  two : entity work.counter generic map (8) port map (clk, '0', b);
  three : entity work.counter generic map (WIDTH => 8) port map (clk, '0', c);
  q <= a(3) xor b(7) xor c(7);
end;\n"
    );
    let roots = [Root {
        entity: "top".into(),
        ..Root::default()
    }];
    let options = Options {
        hardware: true,
        roots: &roots,
        read: None,
    };
    let output = translate(&files(&[("a.vhd", &text)]), &Modules::new(), options);
    assert_eq!(problems(&output), Vec::<String>::new());
    let entities: Vec<_> = output.modules.iter().map(|m| &*m.entity).collect();
    assert_eq!(entities, ["Counter", "Counter", "top"]);
    assert_ne!(output.modules[0].module, output.modules[1].module);
    assert_eq!(output.roots, [Some("top".to_owned())]);
}

#[test]
fn verilog_modules_work_like_entities() {
    let modules = Modules::from([(
        "sync".to_owned(),
        vec![
            ("clk".to_owned(), Direction::In),
            ("in".to_owned(), Direction::In),
            ("out".to_owned(), Direction::Out),
        ],
    )]);
    let entity = |map: &str| {
        let text = format!(
            "entity pad is port (clk, d : in std_logic; q : out std_logic); end;
architecture rtl of pad is begin
  s : entity work.sync port map ({map});
end;\n"
        );
        translate(&files(&[("a.vhd", &text)]), &modules, Options::default())
    };
    for map in ["clk, d, q", "clk => clk, \\in\\ => d, \\out\\ => q"] {
        let output = entity(map);
        assert_eq!(problems(&output), Vec::<String>::new(), "{map}");
        assert!(output.modules[0].text.contains("sync"));
    }
    let said = problems(&entity("clk => clk, d => d, q => q")).join("\n");
    assert!(said.contains("in") && said.contains("out"), "{said}");
}

/// Each with the statements or declarations that it is about.
#[test]
fn mistakes_have_their_places() {
    for (declared, body, problem) in [
        ("", "q <= d and e;", "7:14: `e` isn't declared"),
        ("", "n <= d;", "7:8: expected integer, found std_logic"),
        (
            "",
            "v <= v + 1;",
            "7:10: there is no `+` for std_logic_vector(3 downto 0) and integer. Use unsigned(...) or signed(...) to calculate with a std_logic_vector",
        ),
        (
            "",
            "v <= \"101\";",
            "7:8: this has 3 elements, and std_logic_vector(3 downto 0) takes 4",
        ),
        ("", "q <= d", "7:8: expected `;`, found `end`"),
        (
            "signal d2 : std_logc;",
            "q <= d;",
            "5:15: `std_logc` isn't declared",
        ),
        ("", "n <= 12;", "7:8: 12 is outside integer, from 0 to 9"),
        (
            "",
            "q <= d; q <= not d;",
            "7:11: `q` gets values from two places, here and in line 7",
        ),
        (
            "",
            "q <= d when n = 1 else 'Z'; q <= not d when n = 2 else 'Z';",
            "",
        ),
        ("", "v(1 downto 0) <= \"01\"; v(3 downto 2) <= \"10\";", ""),
        (
            "",
            "d <= '1';",
            "7:3: `d` is an input, which can't get a value here",
        ),
        ("", "q <= foo(d);", "7:8: `foo` isn't declared"),
        (
            "",
            "x : entity work.nothing port map (d);",
            "7:14: no file has the entity `nothing`, or a Verilog module with this name",
        ),
        (
            "",
            "process begin q <= d; end process;",
            "7:3: this process never waits. Add a list of signals, as in `process (clk)`, or a `wait`",
        ),
    ] {
        let text = format!(
            "entity e is port (d : in std_logic; q : out std_logic); end;
architecture rtl of e is
  signal n : integer range 0 to 9; signal v : std_logic_vector(3 downto 0);
  {declared}
begin
  {body}
end;\n"
        );
        let said = problems(&hardware(&text)).join("\n");
        assert_eq!(said.trim_start_matches("a.vhd:"), problem, "{body}");
    }
}

#[test]
fn blocks_can_have_signals_with_the_same_name() {
    let part = |name: &str| {
        format!(
            "{name} : block is
  signal n : std_logic;
begin
  process (clk) begin if rising_edge(clk) then n <= d; end if; end process;
  q({}) <= n;
end block;
",
            u8::from(name == "two")
        )
    };
    let text = format!(
        "entity e is port (clk, d : in std_logic; q : out std_logic_vector(1 downto 0)); end;
architecture rtl of e is begin
{}{}end;\n",
        part("one"),
        part("two")
    );
    assert_eq!(problems(&hardware(&text)), Vec::<String>::new());
}

#[test]
fn the_entities_of_a_file_are_found_without_reading_it_all() {
    let text = "-- entity no is\nENTITY One IS\nend; entity two is port (";
    assert_eq!(entities(text), ["One", "two"]);
}
