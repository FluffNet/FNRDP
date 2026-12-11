import json,os,pathlib,subprocess,sys,time
root=pathlib.Path(sys.argv[1]);root.mkdir(exist_ok=False)
password=sys.stdin.readline().rstrip('\n')
probe=pathlib.Path(__file__).with_name('fnrdp-live37-client.py')
results=[]
for i in range(12):
    started=time.monotonic()
    p=subprocess.run([sys.executable,str(probe),str(root/('cycle-%02d'%(i+1))),'/usr/bin/fnrdp'],input=password+'\n',text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=100)
    record={'cycle':i+1,'seconds':round(time.monotonic()-started,2),'returncode':p.returncode,'output':p.stdout}
    results.append(record)
    (root/'results.json').write_text(json.dumps(results,indent=2))
    print(json.dumps({'cycle':i+1,'seconds':record['seconds'],'returncode':p.returncode}),flush=True)
    if p.returncode:raise RuntimeError(p.stdout)
    time.sleep(1)
password=''
