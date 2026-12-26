library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
entity mult is
  generic (A_W, B_W : positive := 8; LAT : natural := 2; SIGNED_OP : boolean := true; COEF : std_logic_vector(3 downto 0) := "1010");
  port (clk : in std_logic; a : in std_logic_vector(A_W - 1 downto 0); b : in std_logic_vector(B_W - 1 downto 0);
    p : out std_logic_vector(A_W + B_W - 1 downto 0));
end mult;
architecture rtl of mult is
  type pipe_t is array (natural range <>) of std_logic_vector(p'range);
  signal pipe : pipe_t(0 to LAT) := (others => (others => '0'));
  signal full : std_logic_vector(p'length - 1 downto 0);
begin
  gen_s : if SIGNED_OP generate
    full <= std_logic_vector(signed(a) * signed(b));
  end generate gen_s;
  gen_u : if not SIGNED_OP generate
    signal x : unsigned(a'range);
  begin
    x <= unsigned(a) + unsigned(COEF);
    full <= std_logic_vector(x * unsigned(b));
  end generate gen_u;
  pipe(0) <= full;
  g : for i in 1 to LAT generate
    process (clk) begin
      if rising_edge(clk) then pipe(i) <= pipe(i - 1); end if;
    end process;
  end generate;
  p <= pipe(LAT);
end architecture;
library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
entity conf is end entity;
architecture sim of conf is
  constant T : time := 20 ns;
  signal clk : std_logic := '1';
  signal a : std_logic_vector(5 downto 0);
  signal b : std_logic_vector(4 downto 0);
  type res_t is array (0 to 2) of std_logic_vector(10 downto 0);
  signal r : res_t;
  signal running : boolean := true;
begin
  clkgen : process begin
    while running loop
      wait for T / 2; clk <= not clk;
    end loop;
    wait;
  end process;
  m : for i in 0 to 2 generate
    k : if i = 0 generate
      u : entity work.mult generic map (6, 5, 1) port map (clk, a, b, r(i));
    elsif i = 1 generate
      u : entity work.mult generic map (A_W => 6, B_W => 5, LAT => 3, SIGNED_OP => false) port map (clk, a, b, r(i));
    else generate
      u : entity work.mult generic map (A_W => 6, B_W => 5, LAT => 0, SIGNED_OP => false, COEF => x"3") port map (clk, a, b, r(i));
    end generate;
  end generate;
  process
    procedure go(x, y : integer) is
    begin
      a <= std_logic_vector(to_signed(x, 6));
      b <= std_logic_vector(to_signed(y, 5));
      wait until clk = '1';
      report integer'image(x) & "*" & integer'image(y) & " " & integer'image(to_integer(signed(r(0)))) & " " & to_string(r(1)) & " " & integer'image(to_integer(unsigned(r(2))));
    end procedure;
  begin
    go(0, 0); go(0, 0); go(0, 0); go(0, 0); go(0, 0);
    for i in -4 to 4 loop go(i * 7, i * 3 - 2); end loop;
    go(-32, -16); go(31, 15); go(0, 0); go(0, 0); go(0, 0);
    running <= false;
    wait;
  end process;
end architecture;
