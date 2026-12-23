import socket,serial,sys,time,json,hashlib
from pathlib import Path
ROOT=Path('/tmp/ag32-gated-next')
def rpc(command):
 s=socket.create_connection(('127.0.0.1',6635),3);s.settimeout(20)
 s.sendall(command.encode()+b'\x1a');out=b''
 while not out.endswith(b'\x1a'):out+=s.recv(65536)
 s.close();text=out[:-1].decode();assert 'Error:' not in text,text
 return text
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1) as port:
 port.break_condition=True
 print('CLOCK LOW; READY',flush=True)
 for line in sys.stdin:
  cmd=line.split()
  if not cmd:continue
  op=cmd[0]
  if op=='load':
   mode=int(cmd[1]);assert mode in (0,1)
   raw=bytearray((ROOT/'gate5-mode0-native-raw.bin').read_bytes())
   if mode:
    raw[8+66170]|=16
    crc=0xffffffff
    for v in raw[:-4]:
     crc^=v<<24
     for _ in range(8):crc=((crc<<1)^0x04c11db7 if crc&0x80000000 else crc<<1)&0xffffffff
    raw[-4:]=(crc^0xffffffff).to_bytes(4,'big')
   image=ROOT/f'gate5-mode{mode}.bin';image.write_bytes(raw)
   fw='/tmp/ag32-parity-1209/pin-clock-loader/target/weirdo/prototype/riscv32imac-unknown-none-elf/release/app.bin'
   assert len(raw)==99944 and Path(fw).stat().st_size==532
   port.break_condition=True
   print(rpc('halt; mdw 0x03000100'),flush=True)
   print(rpc(f'reset halt; load_image {image} 0x20002000 bin; load_image {fw} 0x20000000 bin; reg pc 0x20000000; reg sp 0x20020000; resume; sleep 800; halt; mdw 0x20001000 6; resume'),flush=True)
   print('LOADED',mode,hashlib.sha256(raw).hexdigest(),flush=True)
  elif op=='enable':print('ENABLE',cmd[1],rpc('ftdi set_signal GATE_EN '+cmd[1]),flush=True)
  elif op=='low':port.break_condition=True;print('CLOCK LOW',flush=True)
  elif op=='high':port.break_condition=False;print('CLOCK HIGH',flush=True)
  elif op=='stim':
   baud,value,count=map(int,cmd[1:]);time.sleep(1.2);port.baudrate=baud;port.write(bytes([value])*count);port.flush();time.sleep(.05);print('SENT',baud,value,count,flush=True)
  elif op=='phase':
   time.sleep(1.2)
   print(rpc('ftdi set_signal GATE_EN 1'),flush=True)
   time.sleep(.1)
   print('ENABLE WHILE HIGH',flush=True)
  elif op=='quit':port.break_condition=False;break
  else:raise ValueError(cmd)
