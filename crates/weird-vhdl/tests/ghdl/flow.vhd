library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
entity flow is end entity;
architecture sim of flow is
  type matrix is array (0 to 2, 0 to 3) of integer;
  type rows is array (natural range <>) of std_logic_vector(3 downto 0);
  constant ROM : rows(0 to 5) := (x"1", x"3", x"7", x"f", others => x"0");
  constant M : matrix := ((1, 2, 3, 4), (5, 6, 7, 8), (9, 10, 11, 12));
  type color is (red, green, blue);
  type table is array (color) of natural;
  constant T : table := (red => 3, green => 5, blue => 9);
  signal grid : rows(3 downto 0) := (others => "0000");
  signal c : color := red;
  signal n : integer := 0;
  function clog2(x : positive) return natural is
  begin
    if x <= 1 then return 0; end if;
    return 1 + clog2((x + 1) / 2);
  end function;
  function first_one(v : std_logic_vector) return integer is
  begin
    for i in v'low to v'high loop
      if v(i) = '1' then return i; end if;
    end loop;
    return -1;
  end function;
  function rev(v : std_logic_vector) return std_logic_vector is
    variable r : std_logic_vector(v'reverse_range);
  begin
    for i in v'range loop r(i) := v(i); end loop;
    return r;
  end function;
  function count_ones(v : std_logic_vector) return natural is
    variable t : natural := 0;
  begin
    for i in v'range loop
      if v(i) = '1' then t := t + 1; end if;
    end loop;
    return t;
  end function;
  signal w : std_logic_vector(clog2(100) - 1 downto 0) := (others => '0');
begin
  process
    variable sum : integer := 0;
    variable k : integer;
    variable v : std_logic_vector(7 downto 0);
    variable tmp : rows(0 to 3);
    alias hi : std_logic_vector(3 downto 0) is v(7 downto 4);
  begin
    report "w'length " & integer'image(w'length);
    for i in M'range(1) loop
      for j in M'range(2) loop
        sum := sum + M(i, j) * j;
      end loop;
    end loop;
    report "sum " & integer'image(sum);
    outer : for i in 0 to 5 loop
      for j in 0 to 5 loop
        next outer when j > i;
        exit outer when i * j > 12;
        next when (i + j) mod 2 = 1;
        report integer'image(i) & "," & integer'image(j);
      end loop;
    end loop;
    k := 100;
    while k > 1 loop
      if k mod 2 = 0 then k := k / 2; else k := 3 * k + 1; end if;
      if k = 40 then report "forty"; exit; end if;
    end loop;
    loop
      k := k + 7;
      exit when k > 60;
    end loop;
    report "k " & integer'image(k);
    v := "00101100";
    report integer'image(first_one(v)) & " " & integer'image(first_one("0000")) & " " & to_string(rev(v)) & " " & integer'image(count_ones(v));
    hi := "1001";
    report to_string(v) & " " & to_string(hi);
    v(3 downto 0) := v(7 downto 4);
    v(0) := '0';
    report to_string(v);
    for i in color loop
      c <= i;
      wait for 1 ns;
      report color'image(c) & " " & integer'image(T(c)) & " " & integer'image(color'pos(c));
    end loop;
    for i in ROM'range loop
      n <= i;
      grid(i mod 4) <= ROM(i) xor "0101";
      wait for 0 ns;
      report integer'image(n) & " " & to_string(ROM(n)) & " " & to_string(grid(i mod 4));
    end loop;
    tmp := (0 => "0001", 2 => "0100", others => "1111");
    tmp(1 to 2) := tmp(0) & tmp(3);
    for i in tmp'range loop report to_string(tmp(i)); end loop;
    n <= 5;
    report "before " & integer'image(n);
    wait for 0 ns;
    report "after " & integer'image(n);
    wait;
  end process;
end architecture;
