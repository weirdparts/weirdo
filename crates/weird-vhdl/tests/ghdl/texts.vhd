library ieee; use ieee.std_logic_1164.all; use ieee.numeric_std.all; use std.textio.all;
entity texts is end entity;
architecture sim of texts is
  constant HEX : string := "0123456789ABCDEF";
  type names_t is array (0 to 2) of string(1 to 5);
  constant NAMES : names_t := ("alpha", "beta ", "gamma");
  function hx(v : std_logic_vector) return string is
    variable r : string(1 to v'length / 4);
    alias a : std_logic_vector(v'length - 1 downto 0) is v;
  begin
    for i in r'range loop
      r(i) := HEX(to_integer(unsigned(a(a'length - 4 * i + 3 downto a'length - 4 * i))) + 1);
    end loop;
    return r;
  end function;
  procedure say(msg : string; n : integer := 0) is
  begin
    report "[" & msg & "] " & integer'image(n) & " " & integer'image(msg'length);
  end procedure;
  function yn(b : boolean) return string is
  begin
    if b then return "yes"; end if;
    return "no";
  end function;
  signal s : std_logic_vector(15 downto 0) := x"BEEF";
  signal n : integer := 1;
begin
  process
    variable t : string(1 to 8) := "abcdefgh";
    variable l : line;
  begin
    wait for 1 ns;
    say(hx(s)); say("const", 3); say(NAMES(n)); say(NAMES(2), n);
    say(t(3 to 5)); t(2) := 'X'; t(5 to 6) := "--"; say(t); say(t & "|" & HEX(1 to 4));
    say(yn(s = x"BEEF") & "/" & yn(n = 2));
    write(l, string'("x=")); write(l, n); write(l, string'(" ")); write(l, s);
    say(l.all); writeline(output, l);
    for i in t'range loop
      if t(i) = '-' then n <= i; end if;
    end loop;
    wait for 1 ns;
    say(integer'image(n) & HEX(n) & character'image('q'));
    wait;
  end process;
end architecture;
