import os, pty, sys, time, select, pyte, json
# usage: drive.py outdir keys-json cmd...
outdir=sys.argv[1]; steps=json.loads(sys.argv[2]); cmd=sys.argv[3:]
os.makedirs(outdir, exist_ok=True)
cols, rows = 140, 36
screen=pyte.Screen(cols, rows); stream=pyte.ByteStream(screen)
pid, fd = pty.fork()
if pid==0:
    os.environ['TERM']='xterm-256color'; os.environ['COLUMNS']=str(cols); os.environ['LINES']=str(rows)
    os.execvp(cmd[0], cmd)
import fcntl, termios, struct
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', rows, cols, 0, 0))
def pump(t):
    end=time.time()+t
    while time.time()<end:
        r,_,_=select.select([fd],[],[],0.1)
        if r:
            try: d=os.read(fd,65536)
            except OSError: return False
            if not d: return False
            stream.feed(d)
    return True
def dump(name):
    with open(f"{outdir}/{name}.txt","w") as f: f.write("\n".join(screen.display))
pump(1.5); dump("00-start")
for i,(keys,wait,name) in enumerate(steps):
    for k in (keys if isinstance(keys,list) else [keys]):
        os.write(fd, k.encode()); pump(0.15)
    alive=pump(wait)
    if name: dump(f"{i+1:02d}-{name}")
    if not alive: break
try: os.kill(pid,9)
except: pass
