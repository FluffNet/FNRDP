#!/usr/bin/env python3
"""Check authored catalogs, placeholders, script choices, and Hebrew typography."""
import argparse,json,pathlib,re,sys,xml.etree.ElementTree as ET
root=pathlib.Path(__file__).resolve().parents[1]
parser=argparse.ArgumentParser();parser.add_argument('--allow-incomplete',action='store_true');args=parser.parse_args()
sources=set(json.loads((root/'translations/source-strings.json').read_text()))
languages=[line.split('\t')[0] for line in (root/'translations/languages.tsv').read_text().splitlines()[1:] if line]
errors=[];complete=[]
technical_values={'%1 ms','<1 ms','16 bit','24 bit','32 bit','CPU','NLA (CredSSP)','RDSTLS','TLS','hardware','software','GPU (shared encoder surfaces)','FreeRDP software','Negotiating','uncompressed','AV1 (full color)','H.264 AVC444v2 (native)','RDPGFX uncompressed','libx264 (color)','Extended NLA (CredSSP)','Legacy RDP security','RDS-AAD authentication','ms'}
unit_pattern=r'(?<![A-Za-z])(?:KB/s|fps|Hz|ms|bit)(?![A-Za-z])'
variants=[p.stem for p in (root/'translations/catalogs').glob('*.json') if p.stem not in languages]
for language in languages+variants:
 path=root/'translations/catalogs'/(language+'.json')
 if not path.exists():errors.append(f'{language}: missing catalog');continue
 data=json.loads(path.read_text())
 missing=sources-data.keys();extra=data.keys()-sources
 if not missing and language in languages:complete.append(language)
 if missing and not args.allow_incomplete:errors.append(f'{language}: {len(missing)} untranslated messages')
 if extra:errors.append(f'{language}: unknown messages: {sorted(extra)}')
 for source,text in data.items():
  if not isinstance(text,str) or not text:errors.append(f'{language}: empty translation for {source!r}');continue
  if source in technical_values and text!=source:errors.append(f'{language}: technical value must remain English: {source!r}')
  for unit in set(re.findall(unit_pattern,source)):
   if re.findall(unit_pattern,text).count(unit)<re.findall(unit_pattern,source).count(unit):errors.append(f'{language}: preserve the {unit} unit in {source!r}')
  for value in ['System FreeRDP 3','Qt 6 / Wayland']:
   if value in source and value not in text:errors.append(f'{language}: preserve technical data {value!r}')
  if language!='en' and source==text and len(source.split())>12:errors.append(f'{language}: untranslated English explanation in {source!r}')
  if sorted(re.findall(r'%\d+',source))!=sorted(re.findall(r'%\d+',text)):errors.append(f'{language}: placeholders changed in {source!r}')
  if '\n%1' in source and '\n%1' not in text:errors.append(f'{language}: keep the diagnostic identifier on a separate line in {source!r}')
  if '\u2013' in text or '\u2014' in text:errors.append(f'{language}: use regular hyphens in {source!r}')
  if language=='he' and re.search(r'(?<![\u0590-\u05ff])[ובכלמשה][\s\-־]+[A-Za-z]',text):errors.append(f'{language}: separated Hebrew prefix in {source!r}')
 if language=='he' and data.get('Remote Desktop')!='שולחן עבודה מרוחק':errors.append('he: incorrect settings-page name')
 if language=='sr_Latn' and any(re.search('[\u0400-\u04ff]',v) for v in data.values()):errors.append('sr_Latn: Cyrillic text in Latin catalog')
 if language in {'pa_Arab','zh_Hant','zh_Hans'} and missing and not args.allow_incomplete:errors.append(f'{language}: script catalog cannot fall back to another script')
for folder in ['qml','native','host-kcm']:
 for path in (root/folder).rglob('*'):
  if path.suffix not in {'.qml','.cpp'} or path.name=='Checks.qml':continue
  for match in re.finditer(r'\b(?:qsTr|tr|i18n)\(\s*("(?:[^"\\]|\\.)*")|\bqsTranslate\(\s*"[^"]*"\s*,\s*("(?:[^"\\]|\\.)*")',path.read_text()):
   source=json.loads(match.group(1) or match.group(2))
   if source not in sources:errors.append(f'{path.relative_to(root)}: UI message missing from source catalog: {source!r}')
# Monitor errors reach the client through Rust rather than a literal qsTr call.
# Keep each line of composed warnings separately translatable.
monitor_source=(root/'src/monitors.rs').read_text().split('#[cfg(test)]')[0]
monitor_messages=re.findall(r'\bErr\(\s*("(?:[^"\\]|\\.)*")\.into\(\)\s*,?\s*\)',monitor_source)
monitor_messages+=re.findall(r'"warning"\.into\(\),\s*("(?:[^"\\]|\\.)*")\.into\(\)',monitor_source)
for literal in monitor_messages:
 source=json.loads(literal)
 if source not in sources:errors.append(f'src/monitors.rs: displayed monitor message missing from source catalog: {source!r}')
for literal in re.findall(r'format!\(("(?:[^"\\]|\\.)*")\)',monitor_source):
 source=json.loads(literal)
 for line in source.split('\n'):
  if line and '{' not in line and line not in sources:errors.append(f'src/monitors.rs: composed warning missing from source catalog: {line!r}')
for name in ['src/host/graphics.rs','src/native_graphics/host.rs']:
 for match in re.finditer(r'\.(?:fail|fallback_avc420)\("([^"\\]*(?:\\.[^"\\]*)*)"', (root/name).read_text()):
  source=json.loads('"'+match.group(1)+'"')
  if source not in sources:errors.append(f'{name}: displayed graphics explanation missing from source catalog: {source!r}')
# Codec-specific diagnostics are formatted before reaching QML. Their catalog
# templates use %1, while Rust uses {} for the preserved codec name.
for name,pattern in [
 ('src/native_graphics/decoder.rs',r'decoder\.fallback\s*=\s*format!\(("(?:[^"\\]|\\.)*")'),
 ('src/native_graphics/client.rs',r'let reason\s*=\s*format!\(("(?:[^"\\]|\\.)*")'),
 ('src/native_graphics/host.rs',r'self\.fail\(&format!\(("(?:[^"\\]|\\.)*")')]:
 for literal in re.findall(pattern,(root/name).read_text()):
  source=json.loads(literal).replace('{}','%1')
  if source not in sources:errors.append(f'{name}: formatted graphics explanation missing from source catalog: {source!r}')
print(f'{len(complete)}/{len(languages)} complete catalogs; {len(sources)} source messages; {len(variants)} regional variants')
if not args.allow_incomplete:
 aliases={code:{code} for code in languages+variants}
 for row in (root/'translations/regions.tsv').read_text().splitlines()[1:]:
  if row:
   code,locale,*_=row.split('\t');aliases[code].add(locale.replace('.UTF-8','').replace('.utf8',''))
 metadata=json.loads((root/'host-kcm/kcm_fnrdphost.json').read_text())['KPlugin']
 desktop={}
 for name in ['com.flufflinux.FNRDP.desktop','com.flufflinux.FNRDP.Host.desktop']:
  pairs=[line.split('=',1) for line in (root/'packaging'/name).read_text().splitlines() if '=' in line]
  desktop[name]=dict(pairs)
  if len(desktop[name])!=len(pairs):errors.append(f'{name}: duplicate desktop-entry keys')
 policy=ET.parse(root/'packaging/com.flufflinux.fnrdp.policy').getroot().find('action')
 mime=ET.parse(root/'packaging/com.flufflinux.FNRDP.xml').getroot().find('{http://www.freedesktop.org/standards/shared-mime-info}mime-type')
 for parent,tag in [(policy,'description'),(policy,'message'),(mime,'{http://www.freedesktop.org/standards/shared-mime-info}comment')]:
  locales=[node.get('{http://www.w3.org/XML/1998/namespace}lang') for node in parent.findall(tag)]
  if len(locales)!=len(set(locales)):errors.append(f'{tag}: duplicate XML language entries')
 def localized_xml(parent,tag,locale):
  return next((node.text for node in parent.findall(tag) if node.get('{http://www.w3.org/XML/1998/namespace}lang')==locale),None)
 # Regional wording overrides the base language for its particular locale.
 expected={}
 for code in sorted(aliases):
  catalog=json.loads((root/'translations/catalogs'/(code+'.json')).read_text())
  for locale in aliases[code]:expected[locale]=catalog
 for locale,catalog in expected.items():
  fields=[(metadata.get(f'Name[{locale}]'),'Remote Desktop'),(metadata.get(f'Description[{locale}]'),'Connect to this computer using FNRDP Host'),
   (desktop['com.flufflinux.FNRDP.desktop'].get(f'GenericName[{locale}]'),'Remote Desktop Connection'),
   (desktop['com.flufflinux.FNRDP.desktop'].get(f'Comment[{locale}]'),'Connect to a Remote Desktop'),
   (desktop['com.flufflinux.FNRDP.Host.desktop'].get(f'Comment[{locale}]'),'Share your remote desktop'),
   (localized_xml(policy,'description',locale),'Configure Remote Desktop'),
   (localized_xml(policy,'message',locale),'Authentication is required to configure Remote Desktop.'),
   (localized_xml(mime,'{http://www.freedesktop.org/standards/shared-mime-info}comment',locale),'Remote Desktop connection')]
  for actual,source in fields:
   if actual!=catalog.get(source):errors.append(f'{locale}: launcher/settings/system metadata differs from catalog for {source!r}')
if errors:print('\n'.join(errors),file=sys.stderr);sys.exit(1)
