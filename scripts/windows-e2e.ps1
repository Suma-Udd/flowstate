<#
.SYNOPSIS
  Uses Flowstate like a person would, on a clean Windows machine. For CI only:
  it installs over and changes the real install, so never run it on your own PC.
.DESCRIPTION
  1. Installs the last Electron version, fills it with data and presses its
     real Update button. The new version has to start with everything kept.
  2. Presses the Update button of the new version too.
  3. Holds Ctrl + Win in a text box, lets go, and expects the spoken words
     there and the old clipboard back. A sound file stands in for the
     microphone, because a build machine has none.
#>
param(
  [Parameter(Mandatory = $true)][string]$Old,
  [Parameter(Mandatory = $true)][string]$Installer,
  [Parameter(Mandatory = $true)][string]$Work
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, System.Speech
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Native {
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
}
'@

function Step($text) { Write-Host "== $text" -ForegroundColor Cyan }
function Wait-Ui($milliseconds) {
  $until = (Get-Date).AddMilliseconds($milliseconds)
  while ((Get-Date) -lt $until) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 10 }
}
function Save-Screen($name) {
  $area = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $image = New-Object Drawing.Bitmap $area.Width, $area.Height
  $canvas = [Drawing.Graphics]::FromImage($image)
  $canvas.CopyFromScreen(0, 0, 0, 0, $image.Size)
  $image.Save((Join-Path $Work "$name.png"))
  $canvas.Dispose(); $image.Dispose()
}
function Stop-Flowstate {
  Get-Process Flowstate -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dir*" } | Stop-Process -Force
  Start-Sleep 2
}
function Show-Browser {
  Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe' OR Name = 'Flowstate.exe'" |
    Where-Object { $_.CommandLine -notmatch '--type=' } | ForEach-Object { Write-Host "$($_.ProcessId) $($_.CommandLine)" }
  Get-NetTCPConnection -LocalPort 9223 -ErrorAction SilentlyContinue | Format-Table | Out-String | Write-Host
  try { (Invoke-WebRequest http://127.0.0.1:9223/json -UseBasicParsing -TimeoutSec 5).Content | Write-Host } catch { Write-Host $_ }
}
function Press-Update($version, [switch]$Seed) {
  $options = @('scripts/press-update.mjs', '--dir', $dir, '--installer', $Installer, '--version', $version, '--pfx', "$Work\test.pfx")
  if ($Seed) { $options += '--seed' }
  & node @options
  if ($LASTEXITCODE -ne 0) { Show-Browser; Save-Screen 'update-failed'; throw "The update to $version did not work." }
}

New-Item -ItemType Directory -Force $Work | Out-Null
$dir = Join-Path $env:LOCALAPPDATA 'Programs\Flowstate'
$cert = New-SelfSignedCertificate -DnsName localhost -CertStoreLocation Cert:\CurrentUser\My
Export-PfxCertificate -Cert $cert -FilePath "$Work\test.pfx" -Password (ConvertTo-SecureString test -AsPlainText -Force) | Out-Null
Export-Certificate -Cert $cert -FilePath "$Work\test.cer" | Out-Null
Import-Certificate -FilePath "$Work\test.cer" -CertStoreLocation Cert:\LocalMachine\Root | Out-Null

Step 'Update the last Electron version'
Start-Process $Old -ArgumentList '/S' -Wait
Stop-Flowstate
$env:ELECTRON_RUN_AS_NODE = '1'
$seed = @"
const { createHistoryDatabase } = require('$($dir.Replace('\', '/'))/resources/app.asar/src/main/db.js');
const file = require('node:path').join(process.env.APPDATA, 'flowstate', 'flowstate.db');
require('node:fs').mkdirSync(require('node:path').dirname(file), { recursive: true });
const db = createHistoryDatabase({ filePath: file, getRetentionDays: () => 0 });
const text = 'A sentence carried over from before.';
db.append({ id: 'old-1', createdAt: new Date().toISOString(), language: 'en', text, rawText: text, finalText: text,
  cleanedText: text, snippetText: text, llmText: text, dictionaryText: text, cleanupApplied: false, durationMs: 2000 });
db.close();
"@
$seed | Set-Content "$Work\seed.cjs" -Encoding ascii
$seeding = Start-Process "$dir\Flowstate.exe" -ArgumentList "`"$Work\seed.cjs`"" -Wait -PassThru -RedirectStandardError "$Work\seed.log"
Get-Content "$Work\seed.log"
if ($seeding.ExitCode -ne 0) { throw 'The old history could not be filled.' }
Remove-Item Env:\ELECTRON_RUN_AS_NODE
Press-Update '9.0.0' -Seed
Save-Screen 'updated'
Stop-Flowstate

Step 'Update the new version'
Press-Update '9.0.1'
Stop-Flowstate

Step 'Dictate into a text box'
$format = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo 16000, Sixteen, Mono
$voice = New-Object System.Speech.Synthesis.SpeechSynthesizer
$voice.SetOutputToWaveFile("$Work\spoken.wav", $format)
$voice.Speak('Please send me the report before the meeting on Friday.')
$voice.Dispose()
$env:FLOWSTATE_TEST_WAV = "$Work\spoken.wav"
$app = Start-Process "$dir\Flowstate.exe" -PassThru
Wait-Ui 12000
Save-Screen 'home'
# Windows only lets a person bring a window to the front, so click it like one.
# On a build machine the first click now and then goes nowhere.
foreach ($try in 1..5) {
  $form = New-Object Windows.Forms.Form -Property @{ Text = 'Paste here'; Width = 700; Height = 300; TopMost = $true }
  $box = New-Object Windows.Forms.TextBox -Property @{ Multiline = $true; Dock = 'Fill' }
  $form.Controls.Add($box)
  $form.Show()
  Wait-Ui 500
  [void][Native]::SetCursorPos($form.Left + 200, $form.Top + 150)
  [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
  Wait-Ui 500
  if ([Native]::GetForegroundWindow() -eq $form.Handle) { break }
  $form.Close()
  if ($try -eq 5) { throw 'The text box did not come to the front, so nothing could be tested.' }
}
$before = 'the clipboard from before'
[Windows.Forms.Clipboard]::SetText($before)

$control = 0x11; $win = 0x5B; $up = 2
function Switch-Keys($flags) {
  foreach ($key in $control, $win) { [Native]::keybd_event($key, 0, ($flags -bor [int]($key -eq $win)), [UIntPtr]::Zero) }
}
Switch-Keys 0
Wait-Ui 1400
Save-Screen 'listening'
Switch-Keys $up
Wait-Ui 500
Save-Screen 'working'

$started = Get-Date
while (-not $box.Text -and ((Get-Date) - $started).TotalSeconds -lt 40) { Wait-Ui 20 }
$pasted = $box.Text
Wait-Ui 200
Save-Screen 'pasted'
Write-Host ("Pasted after {0:N1} s: '{1}'" -f ((Get-Date) - $started).TotalSeconds, $pasted)
Wait-Ui 1500
$after = [Windows.Forms.Clipboard]::GetText()
$inFront = [Native]::GetForegroundWindow() -eq $form.Handle
Write-Host "Clipboard afterwards: '$after'. Text box still in front: $inFront"

# A tap that is too short does nothing.
$box.Text = ''
Switch-Keys 0; Wait-Ui 100; Switch-Keys $up; Wait-Ui 2500
$tapped = $box.Text
$form.Close()
Get-Content "$env:APPDATA\flowstate\logs\flowstate.log" -Tail 12
Stop-Flowstate

Step 'Memory with the window closed'
$app = Start-Process "$dir\Flowstate.exe" -ArgumentList '--autostart' -PassThru
Start-Sleep 25
$counters = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "Name LIKE 'Flowstate%'"
$counters | ForEach-Object { Write-Host ('{0} {1}: {2:N1} MB' -f $_.Name, $_.IDProcess, ($_.WorkingSetPrivate / 1MB)) }
$browsers = @(Get-Process msedgewebview2 -ErrorAction SilentlyContinue).Count
Write-Host "Browser processes: $browsers"
Stop-Flowstate

if ($pasted -notmatch 'report.*meeting') { throw 'The words did not arrive in the text box.' }
if ($after -ne $before) { throw 'The old clipboard did not come back.' }
if (-not $inFront) { throw 'The shortcut moved the focus away.' }
if ($tapped) { throw 'A short tap pasted something.' }
Write-Host 'Everything worked.' -ForegroundColor Green
