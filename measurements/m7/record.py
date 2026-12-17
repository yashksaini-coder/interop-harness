import os, pty, sys, time, select, pyte, json, fcntl, termios, struct
# usage: record.py outdir cast-file steps-json cmd...
# steps: [keys, pause_after_s, screen_name|null]; keys are typed one by one 0.25 s apart.
outdir, cast = sys.argv[1], sys.argv[2]; steps = json.loads(sys.argv[3]); cmd = sys.argv[4:]
os.makedirs(outdir, exist_ok=True)
cols, rows = 140, 36
screen = pyte.Screen(cols, rows); stream = pyte.ByteStream(screen)
pid, fd = pty.fork()
if pid == 0:
    os.environ['TERM'] = 'xterm-256color'; os.environ['COLUMNS'] = str(cols); os.environ['LINES'] = str(rows)
    os.execvp(cmd[0], cmd)
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', rows, cols, 0, 0))
t0 = time.time()
out = open(cast, 'w')
out.write(json.dumps({"version": 2, "width": cols, "height": rows, "timestamp": int(t0), "title": "peermatrix: pick, save a preset, run, failures, history", "env": {"TERM": "xterm-256color", "SHELL": "/bin/sh"}}) + "\n")
def pump(t):
    end = time.time() + t
    while time.time() < end:
        r, _, _ = select.select([fd], [], [], 0.05)
        if r:
            try: d = os.read(fd, 65536)
            except OSError: return False
            if not d: return False
            stream.feed(d)
            out.write(json.dumps([round(time.time() - t0, 3), "o", d.decode('utf-8', 'replace')]) + "\n")
    return True
def dump(name):
    with open(f"{outdir}/{name}.txt", "w") as f: f.write("\n".join(l.rstrip() for l in screen.display) + "\n")
def wait_for(text, limit):
    end = time.time() + limit
    while time.time() < end:
        if not pump(0.5): return False
        if any(text in l for l in screen.display): return True
    return False
pump(2.5); dump("00-start")
for i, step in enumerate(steps):
    keys, wait, name = step[0], step[1], step[2]
    for k in (keys if isinstance(keys, list) else [keys]):
        os.write(fd, k.encode()); pump(0.25)
    if len(step) > 3:  # wait until this text shows (a run finishing)
        wait_for(step[3], 300)
    alive = pump(wait)
    if name: dump(f"{i+1:02d}-{name}")
    if not alive: break
pump(0.5)
try: os.kill(pid, 9)
except: pass
out.close()
