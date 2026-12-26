library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
entity ddr is
  port (clk, rst, en, ce : in std_logic; d : in std_logic_vector(3 downto 0);
        q, qn, both : out std_logic_vector(3 downto 0); cnt : out integer range 0 to 9; tc : out boolean);
end entity;
architecture rtl of ddr is
  signal r1, r2 : std_logic_vector(3 downto 0) := (others => '0');
  signal sync : std_logic_vector(1 to 3) := "000";
  attribute keep : string;
  attribute keep of sync : signal is "true";
begin
  process (clk) is
    variable count : integer range 0 to 9 := 0;
  begin
    if rising_edge(clk) and en = '1' then
      if count = 9 then count := 0; else count := count + 1; end if;
      r1 <= d;
    end if;
    cnt <= count;
    tc <= count = 9;
  end process;
  process begin
    wait until falling_edge(clk);
    if rst = '1' then r2 <= "0000"; elsif ce = '1' then r2 <= d; end if;
  end process;
  process (clk, rst) begin
    if rst = '1' then
      sync <= (others => '0');
    elsif rising_edge(clk) then
      if ce = '1' then
        sync <= d(0) & sync(1 to 2);
      end if;
    end if;
  end process;
  q <= r1; qn <= not r2; both <= r1 xor r2 when sync(3) = '1' else (0 => sync(1), others => '0');
end architecture;
library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
entity edge is end entity;
architecture sim of edge is
  signal clk, rst, en, ce : std_logic := '0';
  signal d, q, qn, both : std_logic_vector(3 downto 0) := "0000";
  signal cnt : integer range 0 to 9;
  signal tc : boolean;
  signal lfsr : std_logic_vector(7 downto 0) := x"5a";
begin
  u : entity work.ddr(rtl) port map (clk => clk, rst => rst, en => en, ce => ce, d => d, q => q, qn => qn, both => both, cnt => cnt, tc => tc);
  check : assert cnt /= 7 report "seven" severity note;
  process begin
    report "start " & integer'image(cnt);
    wait for 1 ns;
    report "start " & integer'image(cnt) & " " & boolean'image(tc) & " " & to_string(q);
    for i in 0 to 40 loop
      lfsr <= lfsr(6 downto 0) & (lfsr(7) xnor lfsr(5));
      en <= lfsr(0); ce <= lfsr(1); d <= lfsr(7 downto 4);
      rst <= '1' when i mod 13 = 3 else '0';
      wait for 5 ns;
      clk <= not clk;
      wait for 5 ns;
      report to_string(q) & " " & to_string(qn) & " " & to_string(both) & " " & integer'image(cnt) & " " & boolean'image(tc);
    end loop;
    wait;
  end process;
end architecture;
