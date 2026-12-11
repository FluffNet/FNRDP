#!/usr/bin/env python3
"""Refresh launcher and KCM labels from the same authored application catalogs."""
import json,pathlib,xml.etree.ElementTree as ET
root=pathlib.Path(__file__).resolve().parents[1]
rows=[line.split('\t') for line in (root/'translations/regions.tsv').read_text().splitlines()[1:] if line]
aliases={}
for code,locale,*_ in rows:
 name=locale.replace('.UTF-8','').replace('.utf8','')
 aliases.setdefault(code,set()).add(name)
for code in [line.split('\t')[0] for line in (root/'translations/languages.tsv').read_text().splitlines()[1:] if line]:aliases.setdefault(code,set()).add(code)
metadata=root/'host-kcm/kcm_fnrdphost.json';data=json.loads(metadata.read_text())
for key in list(data['KPlugin']):
 if key.startswith(('Name[','Description[')):del data['KPlugin'][key]
catalogs={}
for path in (root/'translations/catalogs').glob('*.json'):
 catalog=json.loads(path.read_text())
 if 'Remote Desktop' in catalog and 'Connect to this computer using FNRDP Host' in catalog:catalogs[path.stem]=catalog
localized={}
for code,catalog in sorted(catalogs.items()):
 for locale in sorted(aliases.get(code,{code})):
  localized[locale]=catalog
for locale,catalog in sorted(localized.items()):
 data['KPlugin']['Name['+locale+']']=catalog['Remote Desktop']
 data['KPlugin']['Description['+locale+']']=catalog['Connect to this computer using FNRDP Host']
metadata.write_text(json.dumps(data,ensure_ascii=False,indent=4)+'\n')
for filename,fields in [('com.flufflinux.FNRDP.desktop',{'GenericName':'Remote Desktop Connection','Comment':'Connect to a Remote Desktop'}),('com.flufflinux.FNRDP.Host.desktop',{'Comment':'Share your remote desktop'})]:
 path=root/'packaging'/filename
 lines=[line for line in path.read_text().splitlines() if not any(line.startswith(key+'[') for key in fields)]
 result=[]
 for line in lines:
  result.append(line)
  key=line.partition('=')[0]
  if key not in fields:continue
  for locale,catalog in sorted(localized.items()):
   text=catalog[fields[key]].replace('\\','\\\\').replace('\n','\\n')
   result.append(f'{key}[{locale}]={text}')
 path.write_text('\n'.join(result)+'\n')
print(f'Updated metadata from {len(catalogs)} authored catalogs')
policy=root/'packaging/com.flufflinux.fnrdp.policy'
tree=ET.parse(policy);action=tree.getroot().find('action')
for tag,source in [('description','Configure Remote Desktop'),('message','Authentication is required to configure Remote Desktop.')]:
 for element in list(action.findall(tag)):
  if element.get('{http://www.w3.org/XML/1998/namespace}lang'):action.remove(element)
 position=list(action).index(action.find(tag))+1
 for locale,catalog in sorted(localized.items()):
  if source not in catalog:continue
  element=ET.Element(tag,{'{http://www.w3.org/XML/1998/namespace}lang':locale});element.text=catalog[source]
  action.insert(position,element);position+=1
ET.indent(tree,space='  ')
doctype='<!DOCTYPE policyconfig PUBLIC "-//freedesktop//DTD PolicyKit Policy Configuration 1.0//EN" "http://www.freedesktop.org/standards/PolicyKit/1.0/policyconfig.dtd">'
policy.write_text('<?xml version="1.0" encoding="UTF-8"?>\n'+doctype+'\n'+ET.tostring(tree.getroot(),encoding='unicode')+'\n')
mime=root/'packaging/com.flufflinux.FNRDP.xml';namespace='http://www.freedesktop.org/standards/shared-mime-info'
ET.register_namespace('',namespace);tree=ET.parse(mime);node=tree.getroot().find('{'+namespace+'}mime-type')
for element in list(node.findall('{'+namespace+'}comment')):
 if element.get('{http://www.w3.org/XML/1998/namespace}lang'):node.remove(element)
for locale,catalog in sorted(localized.items()):
 if 'Remote Desktop connection' not in catalog:continue
 element=ET.Element('{'+namespace+'}comment',{'{http://www.w3.org/XML/1998/namespace}lang':locale});element.text=catalog['Remote Desktop connection'];node.append(element)
ET.indent(tree,space='  ');mime.write_text('<?xml version="1.0" encoding="UTF-8"?>\n'+ET.tostring(tree.getroot(),encoding='unicode')+'\n')
