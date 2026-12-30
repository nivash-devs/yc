# Signs the Store package with a throwaway certificate, installs it, uses it once like a person would and removes it.
# It changes which certificates the computer trusts, so it only runs on a build machine.
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'Only for build machines' }
$out = 'src-tauri\target\store'
$seen = New-Item -ItemType Directory -Force "$out\seen"
$version = (Get-Content src-tauri\tauri.conf.json -Raw | ConvertFrom-Json).version
$package = (Get-Item "$out\*.msix").FullName
$kit = (Get-Item 'C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe' | Sort-Object FullName | Select-Object -Last 1).FullName

$certificate = New-SelfSignedCertificate -Type Custom -Subject 'CN=Entopia Test' -KeyUsage DigitalSignature -CertStoreLocation Cert:\CurrentUser\My `
  -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
Export-Certificate $certificate -FilePath "$out\test.cer" | Out-Null
Import-Certificate "$out\test.cer" -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
$signed = "$out\signed.msix"
Copy-Item $package $signed
& $kit sign /fd SHA256 /sha1 $certificate.Thumbprint $signed
if ($LASTEXITCODE) { throw 'It could not be signed' }

Add-AppxPackage $signed
$app = Get-AppxPackage Entopia.Test
$data = "$env:LOCALAPPDATA\Packages\$($app.PackageFamilyName)\LocalCache\Entopia"

Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes
function Save-Screen($name) {
  $size = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $picture = New-Object Drawing.Bitmap $size.Width, $size.Height
  [Drawing.Graphics]::FromImage($picture).CopyFromScreen(0, 0, 0, 0, $picture.Size)
  $picture.Save("$seen\$name.png")
}
function Wait-Until($what, $seconds, $test) {
  $end = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $end) {
    if (& $test) { return Write-Host "OK  $what" }
    Start-Sleep 2
  }
  Save-Screen 'failed'
  throw "Did not happen: $what"
}
function Find-Part($name) {
  $window = [Windows.Automation.AutomationElement]::RootElement.FindFirst('Children', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty, 'Entopia')))
  if ($window) { $window.FindFirst('Descendants', (New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty, $name))) }
}
function Press($name) {
  Wait-Until "there is $name" 60 { Find-Part $name }
  $part = Find-Part $name
  $how = $null
  if ($part.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$how)) { $how.Invoke() }
  elseif ($part.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$how)) { $how.Toggle() }
  else { throw "$name can't be pressed" }
  Start-Sleep 2
}

Start-Process "shell:AppsFolder\$($app.PackageFamilyName)!Entopia"
Wait-Until 'its data is in the folder Windows keeps for it' 60 { Test-Path "$data\index.db" }
Start-Sleep 6
Save-Screen '1-first-start'
Press 'Start'
Save-Screen '2-chats'
if (Find-Part 'Connect Google') { throw 'The Store version must not offer Google yet' }
Press 'Next'
Wait-Until 'the AI is downloaded and running' 900 { @(Get-Process llama-server -ErrorAction SilentlyContinue).Count -ge 1 -and (Find-Part 'New chat') }
Start-Sleep 5
Save-Screen '3-ready'

Press 'Speed'
Wait-Until 'new versions come from the Store' 20 { Find-Part "You have $version. New versions come from the Microsoft Store." }
Save-Screen '4-speed'
Press 'Shortcuts'
Press 'Start with the computer'
$state = "HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\$($app.PackageFamilyName)\EntopiaStart"
Wait-Until 'it starts with the computer' 20 { (Get-ItemProperty $state -ErrorAction SilentlyContinue).State -eq 2 }

Press 'New chat'
Wait-Until 'there is a place to write' 20 { Find-Part 'Message' }
(Find-Part 'Message').SetFocus()
[Windows.Forms.SendKeys]::SendWait('Write a short mail to Tara that the meeting moves to Friday{ENTER}')
Wait-Until 'it answers, and the answer can be reported' 240 { Find-Part 'Report' }
Save-Screen '5-answer'

Get-Process entopia, llama-server -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep 3
Remove-AppxPackage $app.PackageFullName
Wait-Until 'its data is gone with it' 30 { -not (Test-Path "$data\index.db") }
