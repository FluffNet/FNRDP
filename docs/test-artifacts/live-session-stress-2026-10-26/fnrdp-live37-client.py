import base64,json,pathlib,subprocess,sys,time,os
root=pathlib.Path(sys.argv[1]); root.mkdir(parents=True,exist_ok=True)
agent=root/'agent';agent.mkdir(exist_ok=True)
(agent/'command.json').write_text(json.dumps({'seq':0,'action':'snapshot'}))
password=sys.stdin.readline().rstrip('\n')
env=dict(os.environ,QT_QPA_PLATFORM='offscreen',QT_QUICK_BACKEND='software',QSG_RENDER_LOOP='basic',XDG_CONFIG_HOME=str(root/'config'),XDG_DATA_HOME=str(root/'data'),XDG_RUNTIME_DIR='/run/user/'+str(os.getuid()))
client=sys.argv[2] if len(sys.argv)>2 else '/usr/bin/fnrdp'
log=(root/'client.log').open('w')
p=subprocess.Popen([client,'--smoke-test','192.168.0.37','fluff',str(root/'startup.png'),'--keep-open','--ui-agent',str(agent)],env=env,stdin=subprocess.PIPE,stdout=log,stderr=subprocess.STDOUT,text=True)
p.stdin.write(password+'\n');p.stdin.close();password=''
def command(seq,action,**kw):
    tmp=agent/'command.tmp';tmp.write_text(json.dumps(dict(seq=seq,action=action,**kw)));tmp.replace(agent/'command.json')
    deadline=time.monotonic()+12
    while time.monotonic()<deadline:
        try:
            reply=json.loads((agent/'response.json').read_text())
            if reply.get('seq')==seq:return reply
        except (OSError,ValueError):pass
        if p.poll() is not None:raise RuntimeError('Client ended: '+str(p.returncode))
        time.sleep(.1)
    raise RuntimeError('Agent response timeout')
try:
    deadline=time.monotonic()+65
    while not (root/'startup.png').exists() and time.monotonic()<deadline:
        if p.poll() is not None:raise RuntimeError('Connection failed: '+str(p.returncode))
        time.sleep(.25)
    if not (root/'startup.png').exists():raise RuntimeError('No connection image')
    time.sleep(3)
    if len(sys.argv)>3:time.sleep(float(sys.argv[3]))
    reply=command(1,'save-framebuffer',path=str(root/'frame.b64'))
    (root/'snapshot.json').write_text(json.dumps(reply,indent=2))
    png=base64.b64decode((root/'frame.b64').read_text())
    assert png.startswith(b'\x89PNG\r\n\x1a\n'), 'Invalid framebuffer PNG'
    (root/'frame.png').write_bytes(png)
    print(json.dumps({'state':reply['snapshot']['state'],'graphics':reply['snapshot']['graphics'],'framebufferBytes':len(png)},indent=2))
    command(2,'quit');p.wait(timeout=15)
finally:
    if p.poll() is None:
        p.terminate()
        try:p.wait(timeout=10)
        except subprocess.TimeoutExpired:p.kill();p.wait()
    log.close()
