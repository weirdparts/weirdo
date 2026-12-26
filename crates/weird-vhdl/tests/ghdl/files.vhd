library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
use std.textio.all;
use ieee.std_logic_textio.all;
entity files is end entity;
architecture sim of files is
  type mem_t is array (0 to 7) of std_logic_vector(7 downto 0);
  impure function load(name : in string) return mem_t is
    file f : text open read_mode is name;
    variable l : line;
    variable m : mem_t := (others => (others => '0'));
    variable v : std_logic_vector(7 downto 0);
  begin
    for i in mem_t'range loop
      exit when endfile(f);
      readline(f, l);
      hread(l, v);
      m(i) := v;
    end loop;
    return m;
  end function;
  signal mem : mem_t := load("mem.hex");
begin
  process
    file f : text;
    variable l : line;
    variable i, j : integer;
    variable b : std_logic_vector(3 downto 0);
    variable st : file_open_status;
  begin
    for k in mem'range loop report to_hstring(mem(k)); end loop;
    file_open(st, f, "data.txt", read_mode);
    while not endfile(f) loop
      readline(f, l);
      read(l, i);
      read(l, j);
      read(l, b);
      report integer'image(i) & " " & integer'image(j) & " " & to_string(b) & " " & integer'image(i * j);
    end loop;
    file_close(f);
    wait;
  end process;
end architecture;
