library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
package p is
  constant LANES : integer := 3;
  subtype byte is unsigned(7 downto 0);
  type inner_t is record a : byte; ok : boolean; end record;
  type inner_a is array (0 to LANES - 1) of inner_t;
  type outer_t is record
    id : integer range 0 to 15;
    lanes : inner_a;
    tag : std_logic_vector(2 downto 0);
  end record;
  type bytes is array (natural range <>) of byte;
  constant ZERO : outer_t := (id => 0, lanes => (others => (a => x"00", ok => false)), tag => "000");
  function total(o : outer_t) return natural;
  procedure bump(signal o : inout outer_t; by : in natural);
  procedure vbump(variable o : inout outer_t; by : in natural := 1);
  component stage is
    port (clk : in std_logic; i : in outer_t; o : out outer_t; many : in bytes; best : out byte);
  end component;
end package;
package body p is
  function total(o : outer_t) return natural is
    variable t : natural := 0;
  begin
    for k in o.lanes'range loop
      if o.lanes(k).ok then t := t + to_integer(o.lanes(k).a); end if;
    end loop;
    return t + o.id;
  end;
  procedure bump(signal o : inout outer_t; by : in natural) is
  begin
    o.id <= (o.id + by) mod 16;
    for k in o.lanes'range loop
      o.lanes(k).a <= o.lanes(k).a + by + k;
      o.lanes(k).ok <= not o.lanes(k).ok;
    end loop;
  end;
  procedure vbump(variable o : inout outer_t; by : in natural := 1) is
  begin
    o.id := (o.id + by) mod 16;
    o.lanes(1).a := o.lanes(1).a - by;
  end;
end package body;
library ieee; use ieee.std_logic_1164.all; use ieee.numeric_std.all; use work.p.all;
entity stage is
  port (clk : in std_logic; i : in outer_t; o : out outer_t; many : in bytes; best : out byte);
end entity;
architecture rtl of stage is
  type pipe_t is array (1 to 2) of outer_t;
  signal pipe : pipe_t := (others => ZERO);
begin
  process (clk)
    variable v : outer_t;
  begin
    if rising_edge(clk) then
      v := i;
      v.tag := v.tag(1 downto 0) & '1';
      pipe(1) <= v;
      pipe(2) <= pipe(1);
      for k in pipe(2).lanes'range loop
        if pipe(1).lanes(k).a > 100 then pipe(2).lanes(k).a <= to_unsigned(100, 8); end if;
      end loop;
    end if;
  end process;
  o <= pipe(2);
  process (many)
    variable m : byte;
  begin
    m := (others => '0');
    for k in many'range loop
      if many(k) > m then m := many(k); end if;
    end loop;
    best <= m;
  end process;
end architecture;
library ieee; use ieee.std_logic_1164.all; use ieee.numeric_std.all; use work.p.all;
entity nest is end entity;
architecture sim of nest is
  signal clk : std_logic := '0';
  signal x : outer_t := ZERO;
  signal y : outer_t;
  signal m : bytes(0 to 4) := (others => x"00");
  signal best : byte;
begin
  s : stage port map (clk => clk, i => x, o => y, many => m, best => best);
  process
    variable z : outer_t := ZERO;
  begin
    for n in 1 to 12 loop
      bump(x, n);
      vbump(z);
      m(n mod 5) <= to_unsigned(n * 19, 8);
      x.tag <= std_logic_vector(to_unsigned(n mod 8, 3));
      wait for 1 ns; clk <= '1'; wait for 1 ns; clk <= '0'; wait for 1 ns;
      report integer'image(total(x)) & " " & integer'image(total(y)) & " " & to_string(y.tag) & " " & boolean'image(y.lanes(2).ok)
        & " " & integer'image(to_integer(best)) & " z " & integer'image(z.id) & " " & to_hstring(z.lanes(1).a) & " eq " & boolean'image(x = y);
    end loop;
    wait;
  end process;
end architecture;
