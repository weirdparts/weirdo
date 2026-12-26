library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
entity uart_tx is
  generic (CLK_HZ : integer := 1_000_000; BAUD : integer := 115_200);
  port (clk : in std_logic; rst_n : in std_logic;
        data : in std_logic_vector(7 downto 0); start : in std_logic;
        tx : out std_logic; busy : out std_logic);
end uart_tx;
architecture Behavioral of uart_tx is
  constant DIV : integer := CLK_HZ / BAUD;
  type state_type is (IDLE, START_BIT, DATA_BITS, STOP_BIT);
  signal state, next_state : state_type := IDLE;
  signal timer : integer range 0 to DIV - 1 := 0;
  signal bit_index : integer range 0 to 7 := 0;
  signal shift : std_logic_vector(7 downto 0) := (others => '0');
  signal tick : std_logic;
begin
  tick <= '1' when timer = DIV - 1 else '0';
  sync : process (clk, rst_n)
  begin
    if rst_n = '0' then
      state <= IDLE;
      timer <= 0;
      bit_index <= 0;
    elsif clk'event and clk = '1' then
      state <= next_state;
      if state = IDLE or tick = '1' then
        timer <= 0;
      else
        timer <= timer + 1;
      end if;
      if state = IDLE and start = '1' then
        shift <= data;
        bit_index <= 0;
      elsif state = DATA_BITS and tick = '1' then
        shift <= '0' & shift(7 downto 1);
        if bit_index /= 7 then
          bit_index <= bit_index + 1;
        end if;
      end if;
    end if;
  end process sync;
  comb : process (state, start, tick, bit_index, shift)
  begin
    next_state <= state;
    tx <= '1';
    busy <= '1';
    case state is
      when IDLE =>
        busy <= '0';
        if start = '1' then
          next_state <= START_BIT;
        end if;
      when START_BIT =>
        tx <= '0';
        if tick = '1' then next_state <= DATA_BITS; end if;
      when DATA_BITS =>
        tx <= shift(0);
        if tick = '1' and bit_index = 7 then next_state <= STOP_BIT; end if;
      when STOP_BIT =>
        if tick = '1' then next_state <= IDLE; end if;
    end case;
  end process comb;
end Behavioral;

library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
use std.textio.all;
entity uart_tb is end entity;
architecture sim of uart_tb is
  signal clk : std_logic := '0';
  signal rst_n : std_logic := '0';
  signal data : std_logic_vector(7 downto 0);
  signal start, tx, busy : std_logic := '0';
  type bytes is array (natural range <>) of std_logic_vector(7 downto 0);
  constant MSG : bytes := (x"48", x"69", x"0A", x"FF");
begin
  clk <= not clk after 500 ns;
  dut : entity work.uart_tx port map (clk, rst_n, data, start, tx, busy);
  stim : process
    variable l : line;
  begin
    wait for 2 us;
    rst_n <= '1';
    for i in MSG'range loop
      wait until rising_edge(clk) and busy = '0';
      data <= MSG(i);
      start <= '1';
      wait until rising_edge(clk);
      start <= '0';
      wait until busy = '1';
    end loop;
    wait until busy = '0';
    write(l, string'("done at "));
    write(l, now / 1 us);
    write(l, ' ');
    write(l, 5, right, 4);
    write(l, true);
    write(l, data);
    hwrite(l, data);
    writeline(output, l);
    std.env.finish;
  end process;
  mon : process
    variable b : std_logic_vector(7 downto 0);
  begin
    wait until falling_edge(tx);
    wait for 4 us;
    assert tx = '0' report "start bit" severity error;
    for i in 0 to 7 loop
      wait for 8 us;
      b(i) := tx;
    end loop;
    wait for 8 us;
    assert tx = '1' report "stop bit" severity error;
    report "got " & to_hstring(b) & " '" & character'val(to_integer(unsigned(b)) mod 128) & "'";
  end process;
end architecture;
