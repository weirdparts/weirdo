library ieee; use ieee.std_logic_1164.all;
entity texts2 is end entity;
architecture sim of texts2 is
  signal tx : std_logic_vector(7 downto 0);
  signal n : integer := 2;
begin
  process
    procedure send(msg : in string) is
    begin
      for i in msg'range loop
        tx <= std_logic_vector(ieee.numeric_std.to_unsigned(character'pos(msg(i)), 8));
        wait for 1 ns;
        report integer'image(i) & " " & to_hstring(tx);
      end loop;
    end procedure;
    function up(s : string) return string is
      variable r : string(s'range) := s;
    begin
      for i in s'range loop
        if s(i) >= 'a' and s(i) <= 'z' then r(i) := character'val(character'pos(s(i)) - 32); end if;
      end loop;
      return r;
    end function;
  begin
    send("Hi" & CR & LF);
    send(integer'image(n * 1000));
    report up("hello World") & up(integer'image(n) & "x");
    wait;
  end process;
end architecture;
