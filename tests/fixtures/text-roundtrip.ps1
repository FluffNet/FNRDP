$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
try {
 [Windows.Forms.Clipboard]::SetText('FNRDP_TEXT_TEST_READY')
 $expected="FNRDP Fluff text`nUnicode: café — שלום 🐾`nSecond line."
 $until=[DateTime]::Now.AddSeconds(40)
 do {
  Start-Sleep -Milliseconds 100
  $text=[Windows.Forms.Clipboard]::GetText().Replace("`r`n","`n")
 } while ($text -ne $expected -and [DateTime]::Now -lt $until)
 if ($text -ne $expected) { throw 'Fluff clipboard Unicode/text differs' }
 [Windows.Forms.Clipboard]::SetText("FNRDP Windows text`r`nUnicode: café — שלום 🐾`r`nSecond line.")
} catch { [Windows.Forms.Clipboard]::SetText('FNRDP_TEXT_TEST_FAILED: '+$_.Exception.Message) }
