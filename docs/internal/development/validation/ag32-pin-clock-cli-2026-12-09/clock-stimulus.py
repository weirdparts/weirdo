import serial,sys,time
with serial.Serial('/dev/cu.usbserial-TG1118a00',115200,timeout=.1) as port:
 port.break_condition=True
 print('CLOCK HELD LOW',flush=True)
 for line in sys.stdin:
  args=line.split()
  if not args:continue
  if args[0]=='release':
   port.break_condition=False;print('CLOCK RELEASED HIGH',flush=True)
  elif args[0]=='stim':
   baud,value,count=map(int,args[1:]);port.baudrate=baud;port.write(bytes([value])*count);port.flush();time.sleep(.05);print('STIM SENT',baud,value,count,flush=True)
  elif args[0]=='quit':
   port.break_condition=False;print('CLOSED',flush=True);break
  else:raise ValueError(args)
