import json,os,subprocess,sys,time
results=[]
for i in range(40):
    backend='wayland' if i%2==0 else 'x11'
    code="import ctypes; g=ctypes.CDLL('libgtk-4.so.1');g.gtk_init_check.restype=ctypes.c_int; assert g.gtk_init_check(), 'GTK display initialization failed'"
    started=time.monotonic()
    p=subprocess.run([sys.executable,'-c',code],env=dict(os.environ,GDK_BACKEND=backend),stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,timeout=8)
    record={'iteration':i+1,'backend':backend,'returncode':p.returncode,'seconds':round(time.monotonic()-started,3),'stderr':p.stderr}
    results.append(record)
    if p.returncode:break
print(json.dumps({'environment':{k:os.environ.get(k) for k in ['WAYLAND_DISPLAY','DISPLAY','XAUTHORITY','XDG_SESSION_ID','XDG_VTNR']},'results':results},indent=2))
sys.exit(1 if any(r['returncode'] for r in results) else 0)
