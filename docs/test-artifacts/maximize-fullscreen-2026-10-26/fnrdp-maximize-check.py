import base64,json,pathlib,subprocess,sys,time,os
root=pathlib.Path(sys.argv[1]).resolve(); root.mkdir(parents=True,exist_ok=False)
agent=root/'agent';agent.mkdir(exist_ok=True)
(agent/'command.json').write_text(json.dumps({'seq':0,'action':'snapshot'}))
password=sys.stdin.readline().rstrip('\n')
env=dict(os.environ,QT_QPA_PLATFORM='offscreen',QT_QUICK_BACKEND='software',QSG_RENDER_LOOP='basic',XDG_CONFIG_HOME=str(root/'config'),XDG_DATA_HOME=str(root/'data'),XDG_RUNTIME_DIR='/run/user/'+str(os.getuid()))
client=sys.argv[2] if len(sys.argv)>2 else '/usr/bin/fnrdp'
if len(sys.argv)>3 and sys.argv[3]=='wayland':
    env.pop('QT_QUICK_BACKEND',None)
    env.update(QT_QPA_PLATFORM='wayland',WAYLAND_DISPLAY=os.environ.get('WAYLAND_DISPLAY','wayland-0'),DBUS_SESSION_BUS_ADDRESS=os.environ.get('DBUS_SESSION_BUS_ADDRESS',''),QT_QPA_PLATFORMTHEME='kde',XDG_CURRENT_DESKTOP='KDE')
log=(root/'client.log').open('w')
p=subprocess.Popen([client,'--smoke-test','192.168.0.24','sy',str(root/'startup.png'),'--keep-open','--ui-agent',str(agent)],env=env,stdin=subprocess.PIPE,stdout=log,stderr=subprocess.STDOUT,text=True)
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
    assert (root/'startup.png').exists(), 'No connection image'
    sequence=0;results=[]
    def act(action,**kw):
        global sequence
        sequence+=1
        reply=command(sequence,action,**kw)
        results.append({'action':action,'arguments':kw,'snapshot':reply['snapshot']})
        (root/'progress.json').write_text(json.dumps(results,indent=2))
        return reply['snapshot']
    def settle():
        time.sleep(.6)
        return act('snapshot')
    def controls(s,visible):assert all(c['visible']==visible for c in s['barWindowControls']),s['barWindowControls']
    def capture(name,target=None):
        time.sleep(.3)
        act('capture',path=str(root/name),**({'name':target} if target else {}))
    s=settle();assert s['config']['maximizeToFullscreen']=='1'
    act('restore',width=1080,height=700)
    s=settle();assert not s['fullscreen'];controls(s,False)
    capture('windowed-default.png')
    act('quick');capture('quick-display.png','quickSettingsWindow')
    act('close',name='quickSettingsDialog')
    act('maximize');s=settle();assert s['fullscreen'],s['windowVisibility'];controls(s,True)
    capture('fullscreen-default.png')
    act('click',name='connectionBarFullscreenButton');s=settle();assert not s['fullscreen'];controls(s,False)
    act('quick');act('click',name='quickMaximizeToFullscreen');s=settle()
    assert s['config']['maximizeToFullscreen']=='0' and not s['reconnectRequired'];controls(s,True)
    capture('quick-display-unchecked.png','quickSettingsWindow')
    act('close',name='quickSettingsDialog')
    act('maximize');s=settle();assert not s['fullscreen'] and s['windowVisibility']==4;controls(s,True)
    capture('maximized-legacy.png')
    act('click',name='connectionBarFullscreenButton');s=settle();assert s['fullscreen'];controls(s,True)
    act('click',name='connectionBarFullscreenButton');s=settle();assert not s['fullscreen'];controls(s,True)
    act('quick');act('click',name='quickMaximizeToFullscreen');act('close',name='quickSettingsDialog')
    s=settle();assert s['config']['maximizeToFullscreen']=='1';controls(s,False)
    act('maximize');s=settle();assert s['fullscreen'];controls(s,True)
    act('confirmation',enabled=False);act('disconnect');time.sleep(1)
    s=settle()
    if not s['launcher']['expanded']:act('click',name='optionsButton',animate=True)
    s=settle();assert s['launcher']['expanded'] and s['launcher']['tab']==0
    act('tab',index=1);s=settle();assert s['launcher']['tab']==1
    capture('expanded-display.png')
    # The second checkbox edits the same preference, including persistence.
    act('click',name='maximizeToFullscreen');s=settle();assert s['config']['maximizeToFullscreen']=='0'
    act('click',name='maximizeToFullscreen');s=settle();assert s['config']['maximizeToFullscreen']=='1'
    (root/'results.json').write_text(json.dumps(results,indent=2))
    print(json.dumps({'checks':'passed','commands':sequence,'screenshots':sorted(x.name for x in root.glob('*.png'))}),flush=True)
    act('quit');p.wait(timeout=15)
finally:
    if p.poll() is None:
        p.terminate()
        try:p.wait(timeout=10)
        except subprocess.TimeoutExpired:p.kill();p.wait()
    log.close()
