module tb;
 reg clk=0;always #50 clk=~clk;
 reg we=0;reg[4:0] addr=0;reg[31:0] wd=0;wire[31:0] a,b;
 mix_old original(clk,we,addr,wd,a);mix revised(clk,we,addr,wd,b);
 integer i,j;
 initial begin
  for(i=0;i<5000;i=i+1)begin
   @(negedge clk);we=$urandom_range(0,1);addr=$urandom;wd=$urandom;
   @(posedge clk);#1;
   for(j=0;j<32;j=j+1)begin addr=j;#1;if(a!==b)$fatal(1,"cycle %d address %d got %h expected %h",i,j,b,a);end
  end
  $display("PASS 5000 bus cycles and 160000 register comparisons");$finish;
 end
endmodule
