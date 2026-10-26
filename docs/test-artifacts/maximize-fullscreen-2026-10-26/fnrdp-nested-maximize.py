import os,pathlib,subprocess,sys,time
password=sys.stdin.readline().rstrip('\n')
root=pathlib.Path(sys.argv[1]);root.mkdir(exist_ok=False)
socket='fnrdp-maximize-qa-'+str(os.getpid())
env=dict(os.environ,WAYLAND_DISPLAY=socket,QT_QPA_PLATFORM='offscreen',XDG_SESSION_TYPE='wayland')
log=(root/'kwin.log').open('w')
p=subprocess.Popen(['kwin_wayland','--virtual','--width','1280','--height','900','--socket',socket,'--no-lockscreen','--no-global-shortcuts','--no-kactivities'],env=env,stdin=subprocess.DEVNULL,stdout=log,stderr=subprocess.STDOUT)
try:
    deadline=time.monotonic()+20
    while not pathlib.Path('/run/user/'+str(os.getuid())+'/'+socket).exists() and time.monotonic()<deadline:
        if p.poll() is not None:raise RuntimeError('Isolated compositor failed')
        time.sleep(.1)
    time.sleep(2)
    env.update(QT_QPA_PLATFORM='wayland',WAYLAND_DISPLAY=socket)
    run=subprocess.run([sys.executable,'fnrdp-maximize-check.py',str(root/'client'),'build/fnrdp','wayland'],env=env,input=password+'\n',text=True,timeout=150)
    password=''
    if run.returncode:raise SystemExit(run.returncode)
finally:
    p.terminate()
    try:p.wait(timeout=10)
    except subprocess.TimeoutExpired:p.kill();p.wait()
    log.close()
