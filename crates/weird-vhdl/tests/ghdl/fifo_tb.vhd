library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
use ieee.math_real.all;
entity fifo is
  generic (DEPTH : positive := 16; W : positive := 8);
  port (clk, rst : in std_logic;
        push, pop : in std_logic;
        din : in std_logic_vector(W - 1 downto 0);
        dout : out std_logic_vector(W - 1 downto 0);
        full, empty : out std_logic;
        level : out natural range 0 to DEPTH);
end entity;
architecture rtl of fifo is
  constant AW : natural := integer(ceil(log2(real(DEPTH))));
  type ram_t is array (0 to DEPTH - 1) of std_logic_vector(W - 1 downto 0);
  signal ram : ram_t;
  signal head, tail : unsigned(AW - 1 downto 0) := (others => '0');
  signal count : natural range 0 to DEPTH := 0;
  signal full_i, empty_i : std_logic;
begin
  full_i <= '1' when count = DEPTH else '0';
  empty_i <= '1' when count = 0 else '0';
  full <= full_i;
  empty <= empty_i;
  level <= count;
  dout <= ram(to_integer(tail));
  p : process (clk)
    variable next_count : natural range 0 to DEPTH;
  begin
    if rising_edge(clk) then
      if rst = '1' then
        head <= (others => '0');
        tail <= (others => '0');
        count <= 0;
      else
        next_count := count;
        if push = '1' and full_i = '0' then
          ram(to_integer(head)) <= din;
          head <= head + 1;
          next_count := next_count + 1;
        end if;
        if pop = '1' and empty_i = '0' then
          tail <= tail + 1;
          next_count := next_count - 1;
        end if;
        count <= next_count;
      end if;
    end if;
  end process;
end architecture;

library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
use ieee.math_real.uniform;
entity fifo_tb is end entity;
architecture sim of fifo_tb is
  signal clk, rst, push, pop : std_logic := '0';
  signal din, dout : std_logic_vector(7 downto 0) := (others => '0');
  signal full, empty : std_logic;
  signal level : natural range 0 to 4;
begin
  clk <= not clk after 5 ns;
  dut : entity work.fifo generic map (DEPTH => 4) port map (clk => clk, rst => rst, push => push, pop => pop, din => din, dout => dout, full => full, empty => empty, level => level);
  process
    variable seed : unsigned(15 downto 0) := x"ace1";
  begin
    rst <= '1';
    wait until rising_edge(clk);
    wait until rising_edge(clk);
    rst <= '0';
    for i in 0 to 40 loop
      seed := seed(14 downto 0) & (seed(15) xor seed(13) xor seed(12) xor seed(10));
      push <= seed(0);
      pop <= seed(3) and seed(1);
      din <= std_logic_vector(to_unsigned(i, 8));
      wait until rising_edge(clk);
      wait for 1 ns;
      report integer'image(i) & ": level=" & integer'image(level) & " full=" & std_logic'image(full) & " empty=" & std_logic'image(empty) & " dout=" & to_string(dout);
    end loop;
    std.env.stop;
  end process;
end architecture;
