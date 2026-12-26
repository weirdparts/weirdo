library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
package bus_pkg is
  type op_t is (nop, rd, wr);
  type req_t is record
    op : op_t;
    addr : unsigned(3 downto 0);
    data : std_logic_vector(7 downto 0);
    valid : std_logic;
  end record;
  constant REQ_IDLE : req_t := (op => nop, addr => (others => '0'), data => x"00", valid => '0');
  type rsp_t is record
    data : std_logic_vector(7 downto 0);
    valid : std_logic;
  end record;
  type req_arr is array (natural range <>) of req_t;
  function parity(v : std_logic_vector) return std_logic;
  function make(op : op_t; a : natural; d : std_logic_vector(7 downto 0) := x"5a") return req_t;
end package;
package body bus_pkg is
  function parity(v : std_logic_vector) return std_logic is
    variable p : std_logic := '0';
  begin
    for i in v'range loop
      p := p xor v(i);
    end loop;
    return p;
  end function;
  function make(op : op_t; a : natural; d : std_logic_vector(7 downto 0) := x"5a") return req_t is
    variable r : req_t := REQ_IDLE;
  begin
    r.op := op;
    r.addr := to_unsigned(a, 4);
    r.data := d;
    r.valid := '1';
    return r;
  end function;
end package body;

library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
use work.bus_pkg.all;
entity ram is
  port (clk : in std_logic; req : in req_t; rsp : out rsp_t);
end entity;
architecture rtl of ram is
  type mem_t is array (0 to 15) of std_logic_vector(7 downto 0);
  function init return mem_t is
    variable m : mem_t;
  begin
    for i in m'range loop
      m(i) := std_logic_vector(to_unsigned(i * 17, 8));
    end loop;
    return m;
  end function;
  signal mem : mem_t := init;
begin
  process (clk) begin
    if rising_edge(clk) then
      rsp.valid <= '0';
      if req.valid = '1' then
        case req.op is
          when rd =>
            rsp.data <= mem(to_integer(req.addr));
            rsp.valid <= '1';
          when wr => mem(to_integer(req.addr)) <= req.data;
          when others => null;
        end case;
      end if;
    end if;
  end process;
end architecture;

library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
use work.bus_pkg.all;
entity recs is end entity;
architecture sim of recs is
  signal clk : std_logic := '0';
  signal req : req_t := REQ_IDLE;
  signal rsp : rsp_t;
  signal pipe : req_arr(0 to 2) := (others => REQ_IDLE);
  signal done : boolean := false;
  procedure tick(signal c : in std_logic) is
  begin
    wait until rising_edge(c);
    wait for 1 ns;
  end procedure;
begin
  clk <= not clk after 5 ns when not done else '0';
  dut : entity work.ram port map (clk, req, rsp);
  process (clk) begin
    if rising_edge(clk) then
      pipe <= req & pipe(0 to 1);
    end if;
  end process;
  process
    procedure write(a : natural; d : std_logic_vector(7 downto 0)) is
    begin
      req <= make(wr, a, d);
      tick(clk);
      req <= REQ_IDLE;
    end procedure;
    procedure read(a : in natural; d : out std_logic_vector) is
    begin
      req <= make(rd, a);
      tick(clk);
      req.valid <= '0';
      assert rsp.valid = '1' report "no answer";
      d := rsp.data;
    end procedure;
    variable d : std_logic_vector(7 downto 0);
  begin
    tick(clk);
    for i in 0 to 15 loop
      read(i, d);
      report "mem " & integer'image(i) & "=" & to_hstring(d) & " p=" & std_logic'image(parity(d));
    end loop;
    write(3, x"ab");
    write(9, "11001100");
    read(3, d);
    report to_hstring(d);
    read(9, d);
    report to_hstring(d) & " " & op_t'image(pipe(0).op) & " " & op_t'image(pipe(2).op) & " " & to_hstring(pipe(1).data);
    report "pos " & integer'image(op_t'pos(wr)) & " " & op_t'image(op_t'val(1)) & " " & op_t'image(op_t'succ(nop));
    done <= true;
    wait;
  end process;
end architecture;
