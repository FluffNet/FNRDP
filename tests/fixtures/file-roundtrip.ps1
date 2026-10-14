
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System; using System.Runtime.InteropServices;
public class FNRDPFileTest { [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int n); [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); [DllImport("user32.dll")] public static extern IntPtr GetShellWindow(); }
'@
try {
 $desktop=[Environment]::GetFolderPath('Desktop')
 $name='@NAME@'; $drop='@DROP@'; $return='@RETURN@'
 $shell=New-Object -ComObject Shell.Application
 $shell.MinimizeAll()
 [FNRDPFileTest]::SetForegroundWindow([FNRDPFileTest]::GetShellWindow()) | Out-Null
 [Windows.Forms.Clipboard]::SetText('FNRDP_FILE_TEST_READY')
 # The driver clicks the Windows Desktop and sends Paste through RDP.
 $until=[DateTime]::Now.AddSeconds(15)
 do { Start-Sleep -Milliseconds 200 } while (!(Test-Path ($desktop+'\'+$name)) -and [DateTime]::Now -lt $until)
 if (!(Test-Path ($desktop+'\'+$name))) { throw 'Windows Desktop clipboard paste did not create file' }
 if ((Get-FileHash ($desktop+'\'+$name) -Algorithm SHA256).Hash -ne '@HASH@') { throw 'Windows Desktop file content differs' }
 @CREATE_RETURN@
 $list=New-Object System.Collections.Specialized.StringCollection
 $list.Add($desktop+'\'+$return) | Out-Null
 [Windows.Forms.Clipboard]::SetFileDropList($list)
 $shell.MinimizeAll()
 Start-Sleep -Milliseconds 500
 [FNRDPFileTest]::SetForegroundWindow([FNRDPFileTest]::GetShellWindow()) | Out-Null
 $until=[DateTime]::Now.AddSeconds(120)
 do { Start-Sleep -Milliseconds 200 } while (!(Test-Path ($desktop+'\'+$drop)) -and [DateTime]::Now -lt $until)
 if (!(Test-Path ($desktop+'\'+$drop))) { throw 'Drop paste did not create file' }
 if ((Get-FileHash ($desktop+'\'+$drop) -Algorithm SHA256).Hash -ne '@HASH@') { throw 'Drop file content differs' }
 [Windows.Forms.Clipboard]::SetText('FNRDP_FILES_CHECK_PASS')
} catch { [Windows.Forms.Clipboard]::SetText('FNRDP_FILES_CHECK_FAILED: '+$_.Exception.Message) }
