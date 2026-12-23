module tb;
 reg clk=0; always #5 clk=~clk;
 reg we=0; reg[1:0] ba=0; reg[31:0] wd=0,rd=0; reg ready=1,resp=0;
 wire[31:0] a0,a1,w0,w1,r0,r1;wire[1:0] t0,t1;wire h0,h1;wire[2:0] z0,z1,b0,b1;
 streamer_old old(clk,we,ba,wd,r0,a0,t0,h0,z0,b0,w0,rd,ready,resp);
 streamer newc(clk,we,ba,wd,r1,a1,t1,h1,z1,b1,w1,rd,ready,resp);
 integer cycles=0,n=0;
 always @(negedge clk) begin ready=$urandom_range(0,3)!=0; resp=$urandom_range(0,99)==0;rd=$urandom;end
 always @(posedge clk) begin
  #1;cycles=cycles+1;
  if(r0!==r1 || t0!==t1 || h0!==h1 || w0!==w1 || (t0[1] && a0!==a1)) begin
   $display("Mismatch cycle %d addresses %h %h status %h %h",cycles,a0,a1,r0,r1);$fatal;
  end
 end
 task wr(input[1:0] a,input[31:0] d);
 begin @(negedge clk);we=1;ba=a;wd=d;@(negedge clk);we=0;repeat(2)@(negedge clk);end endtask
 initial begin
  repeat(5)@(negedge clk);
  for(n=0;n<100;n=n+1)begin
   wr(0,n<10 ? 32'hfffffff0:$urandom);wr(1,$urandom);wr(2,n==0?16384:$urandom_range(0,256));ba=3;#1;
   while(r0[31])@(negedge clk);
  end
  $display("PASS %d cycles, 100 transfers including address wrap and random waits",cycles);$finish;
 end
 initial begin #10000000;$fatal(1,"timeout");end
endmodule
