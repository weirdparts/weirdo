library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
use std.env.all;
entity arith is end entity;
architecture sim of arith is
  signal a, b : signed(7 downto 0);
  signal u : unsigned(7 downto 0);
  signal s16 : signed(15 downto 0);
  signal i : integer range -100 to 100 := 0;
begin
  process
    variable v : unsigned(8 downto 0);
    variable n : natural;
    variable sl : std_logic_vector(3 downto 0);
    variable r : real;
  begin
    for x in -3 to 3 loop
      for y in -2 to 2 loop
        a <= to_signed(x * 37, 8);
        b <= to_signed(y * 5 + 1, 8);
        u <= to_unsigned(abs (x * y) + 100, 8);
        i <= x * y;
        wait for 1 ns;
        s16 <= a * b;
        wait for 1 ns;
        report "a=" & integer'image(to_integer(a)) & " b=" & integer'image(to_integer(b)) & " a*b=" & integer'image(to_integer(s16))
          & " a+b=" & to_string(a + b) & " a-b=" & to_string(a - b) & " a/b=" & integer'image(to_integer(a / b))
          & " mod=" & integer'image(to_integer(a mod b)) & " rem=" & integer'image(to_integer(a rem b));
        report "lt=" & boolean'image(a < b) & " ge=" & boolean'image(a >= b) & " u>a=" & boolean'image(u > 101)
          & " abs=" & to_string(abs a) & " neg=" & to_string(-a) & " sra=" & to_string(shift_right(a, 2)) & " sll=" & to_string(shift_left(a, 1));
        v := resize(u, 9) + ('0' & u);
        n := to_integer(v) / 3;
        report "v=" & to_hstring(v) & " n=" & integer'image(n) & " nmod=" & integer'image(n mod 7) & " i=" & integer'image(i) & " imod=" & integer'image(i mod 4) & " irem=" & integer'image(i rem 4) & " idiv=" & integer'image(i / 4);
        report "resize=" & to_string(resize(a, 12)) & " " & to_string(resize(a, 5)) & " " & to_string(resize(u, 4));
      end loop;
    end loop;
    sl := "1010";
    report to_string(sl) & " " & to_string(not sl) & " " & to_string(sl and "0110") & " " & to_string(sl(3 downto 1) & '1') & " " & to_string(sl xor x"f");
    report "and=" & std_logic'image(and sl) & " or=" & std_logic'image(or sl) & " xor=" & std_logic'image(xor sl);
    report "rol=" & to_string(sl rol 1) & " ror=" & to_string(rotate_right(unsigned(sl), 1)) & " srl=" & to_string(sl srl 2);
    r := 3.5 * real(4);
    report "r=" & integer'image(integer(r)) & " 2**5=" & integer'image(2**5);
    report "max=" & integer'image(maximum(3, 9)) & " min=" & integer'image(minimum(3, 9));
    report "time " & integer'image(now / 1 ns);
    stop;
  end process;
end architecture;
