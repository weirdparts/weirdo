library ieee;
use ieee.std_logic_1164.all;
entity fa is port (a, b, c : in std_logic; s, co : out std_logic); end entity;
architecture x of fa is begin
  s <= a xor b xor c;
  co <= (a and b) or (c and (a or b));
end architecture;
library ieee;
use ieee.std_logic_1164.all;
entity adder is
  generic (N : integer := 4; KIND : string := "ripple"; REGISTERED : boolean := false);
  port (clk : in std_logic := '0'; a, b : in std_logic_vector(N-1 downto 0); s : out std_logic_vector(N downto 0));
end entity;
architecture x of adder is
  component fa is port (a, b, c : in std_logic; s, co : out std_logic); end component;
  signal c : std_logic_vector(N downto 0);
  signal r : std_logic_vector(N downto 0);
begin
  c(0) <= '0';
  ripple : if KIND = "ripple" generate
    bits : for i in 0 to N-1 generate
      f : fa port map (a => a(i), b => b(i), c => c(i), s => r(i), co => c(i+1));
    end generate;
    r(N) <= c(N);
  else generate
    r <= (others => '1');
  end generate;
  g : if REGISTERED generate
    process (clk) begin if rising_edge(clk) then s <= r; end if; end process;
  end generate;
  h : if not REGISTERED generate
    s <= r;
  end generate;
end architecture;
library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
entity gener is end entity;
architecture sim of gener is
  signal a, b : std_logic_vector(5 downto 0) := (others => '0');
  signal s1, s2, s3 : std_logic_vector(6 downto 0);
  signal clk : std_logic := '0';
  signal onehot : std_logic_vector(7 downto 0);
  signal sel : std_logic_vector(2 downto 0) := "000";
  signal enc : integer range 0 to 8;
begin
  d1 : entity work.adder generic map (N => 6) port map (a => a, b => b, s => s1);
  d2 : entity work.adder generic map (6, "other") port map (a => a, b => b, s => s2);
  d3 : entity work.adder generic map (N => 6, REGISTERED => true) port map (clk => clk, a => a, b => b, s => s3);
  with sel select onehot <=
    "00000001" when "000",
    "00000010" when "001",
    "00000100" when "010" | "011",
    (7 => '1', others => '0') when others;
  process (all) begin
    enc <= 8;
    for i in onehot'low to onehot'high loop
      if onehot(i) = '1' then enc <= i; exit; end if;
    end loop;
  end process;
  process begin
    for i in 0 to 12 loop
      a <= std_logic_vector(to_unsigned(i * 5 mod 64, 6));
      b <= std_logic_vector(to_unsigned(i * 11 mod 64, 6));
      sel <= std_logic_vector(to_unsigned(i mod 8, 3));
      wait for 2 ns;
      clk <= '1';
      wait for 2 ns;
      clk <= '0';
      wait for 2 ns;
      report integer'image(to_integer(unsigned(s1))) & " " & to_string(s2) & " " & integer'image(to_integer(unsigned(s3))) & " " & to_string(onehot) & " " & integer'image(enc);
    end loop;
    wait;
  end process;
end architecture;
