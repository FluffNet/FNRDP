
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
$p=$null
try {
 $until=[DateTime]::Now.AddSeconds(10)
 do { $i=[Windows.Forms.Clipboard]::GetImage(); if (!$i) { Start-Sleep -Milliseconds 150 } } while (!$i -and [DateTime]::Now -lt $until)
 if (!$i -or $i.Width -ne 160 -or $i.Height -ne 96 -or $i.GetPixel(16,16).R -ne 255 -or $i.GetPixel(144,80).G -ne 255) { throw 'Local image did not reach Windows' }
 $p=Start-Process mspaint -PassThru
 Start-Sleep -Milliseconds 1500
 $shell=New-Object -ComObject WScript.Shell
 if (!$shell.AppActivate($p.Id)) { throw 'The test Paint window could not be activated' }
 [Windows.Forms.SendKeys]::SendWait('^v')
 Start-Sleep -Milliseconds 1200
 [Windows.Forms.SendKeys]::SendWait('^c')
 Start-Sleep -Milliseconds 600
 $i=[Windows.Forms.Clipboard]::GetImage()
 if (!$i -or $i.Width -ne 160 -or $i.Height -ne 96 -or $i.GetPixel(16,16).R -ne 255 -or $i.GetPixel(144,80).G -ne 255) { throw 'Paint image paste/copy failed' }
 $i.Save($env:TEMP+'\fnrdp-paint-clipboard.png',[Drawing.Imaging.ImageFormat]::Png)
 $data=New-Object System.Windows.Forms.DataObject
 $data.SetImage($i)
 $data.SetText('FNRDP Paint image copied')
 [Windows.Forms.Clipboard]::SetDataObject($data,$true)
 Start-Sleep -Seconds 5
} catch { [Windows.Forms.Clipboard]::SetText('FNRDP_IMAGE_CHECK_FAILED: '+$_.Exception.Message) }
finally { if ($p -and !$p.HasExited) { Stop-Process -Id $p.Id } }
