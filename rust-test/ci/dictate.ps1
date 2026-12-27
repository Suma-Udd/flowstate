# Checks the whole path on a real Windows desktop: holds Win + Alt in a text
# box, lets go, and expects the spoken words there and the old clipboard back.
# The microphone is replaced by a sound file, because a build machine has none.
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [Parameter(Mandatory = $true)][string]$Wav,
  [Parameter(Mandatory = $true)][string]$Expect,
  [Parameter(Mandatory = $true)][string]$Shots
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Native {
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
}
'@

function Wait-Ui($milliseconds) {
  $until = (Get-Date).AddMilliseconds($milliseconds)
  while ((Get-Date) -lt $until) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 10 }
}
function Save-Screen($name) {
  $area = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $image = New-Object Drawing.Bitmap $area.Width, $area.Height
  $canvas = [Drawing.Graphics]::FromImage($image)
  $canvas.CopyFromScreen(0, 0, 0, 0, $image.Size)
  $image.Save((Join-Path $Shots "$name.png"))
  $canvas.Dispose(); $image.Dispose()
}

New-Item -ItemType Directory -Force $Shots | Out-Null
$env:FLOWSTATE_RUST_TEST_WAV = $Wav
$app = Start-Process $Exe -PassThru
try {
  Wait-Ui 25000
  Save-Screen 'window'
  $form = New-Object Windows.Forms.Form -Property @{ Text = 'Paste here'; Width = 700; Height = 300; TopMost = $true }
  $box = New-Object Windows.Forms.TextBox -Property @{ Multiline = $true; Dock = 'Fill' }
  $form.Controls.Add($box)
  $form.Show(); $form.Activate(); [void][Native]::SetForegroundWindow($form.Handle); [void]$box.Focus()
  Wait-Ui 500
  $before = 'the clipboard from before'
  [Windows.Forms.Clipboard]::SetText($before)
  Write-Host "Text box is in front: $([Native]::GetForegroundWindow() -eq $form.Handle)"

  $win = 0x5B; $alt = 0x12; $up = 2
  [Native]::keybd_event($win, 0, 1, [UIntPtr]::Zero)
  [Native]::keybd_event($alt, 0, 0, [UIntPtr]::Zero)
  Wait-Ui 900
  Save-Screen 'listening'
  [Native]::keybd_event($alt, 0, $up, [UIntPtr]::Zero)
  [Native]::keybd_event($win, 0, 1 -bor $up, [UIntPtr]::Zero)

  $started = Get-Date
  while (-not $box.Text -and ((Get-Date) - $started).TotalSeconds -lt 40) { Wait-Ui 50 }
  $pasted = $box.Text
  Write-Host ("Pasted after {0:N1} s: '{1}'" -f ((Get-Date) - $started).TotalSeconds, $pasted)
  Wait-Ui 1500
  Save-Screen 'pasted'
  $after = [Windows.Forms.Clipboard]::GetText()
  Write-Host "Clipboard afterwards: '$after'"
  $inFront = [Native]::GetForegroundWindow() -eq $form.Handle
  Write-Host "Text box still in front: $inFront"
  $form.Close()

  if ($pasted -notmatch $Expect) { throw 'The words did not arrive in the text box.' }
  if ($after -ne $before) { throw 'The old clipboard did not come back.' }
  if (-not $inFront) { throw 'The shortcut moved the focus away.' }
} finally {
  Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
  Remove-Item Env:\FLOWSTATE_RUST_TEST_WAV
}
