library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
entity waits is end entity;
architecture sim of waits is
  signal clk, a, b, ack : std_logic := '0';
  signal cnt : unsigned(3 downto 0) := (others => '0');
  signal bus1 : std_logic_vector(3 downto 0);
  signal en1, en2 : std_logic := '0';
  signal l : std_logic := '0';
  shared variable total : integer := 0;
begin
  clk <= not clk after 5 ns when now < 400 ns else '0';
  bus1 <= "1010" when en1 = '1' else (others => 'Z');
  bus1 <= "0110" when en2 = '1' else (others => 'Z');
  process (clk)
    variable last : integer := 0;
  begin
    if falling_edge(clk) then
      last := last + 1;
      if last = 3 then
        last := 0;
        cnt <= cnt + 1;
      end if;
    end if;
  end process;
  latch : process (a, b) begin
    if a = '1' then l <= b; end if;
  end process;
  process begin
    wait until a = '1' for 30 ns;
    report "timeout at " & integer'image(now / 1 ns);
    wait until a = '1' for 100 ns;
    report "a at " & integer'image(now / 1 ns);
    wait on b;
    report "b at " & integer'image(now / 1 ns) & " l=" & std_logic'image(l);
    wait until cnt = 5;
    report "cnt at " & integer'image(now / 1 ns);
    wait until rising_edge(clk) and cnt = 7;
    report "cnt 7 at " & integer'image(now / 1 ns);
    ack <= '1', '0' after 7 ns, '1' after 12 ns;
    wait until ack = '0';
    wait until ack = '1';
    report "ack at " & integer'image(now / 1 ns);
    wait;
  end process;
  process begin
    a <= '0';
    wait for 50 ns;
    a <= '1';
    b <= '1';
    wait for 10 ns;
    b <= '0';
    wait for 1 ns;
    a <= '0';
    b <= '1';
    wait for 1 ns;
    report "l=" & std_logic'image(l);
    en1 <= '1';
    wait for 1 ns;
    report to_string(bus1);
    en2 <= '1';
    wait for 1 ns;
    report to_string(bus1);
    en1 <= '0';
    wait for 1 ns;
    report to_string(bus1);
    en2 <= '0';
    wait for 1 ns;
    report to_string(bus1);
    total := total + 1;
    report integer'image(total);
    if bus1 = "ZZZZ" then report "free"; end if;
    wait;
  end process;
end architecture;
