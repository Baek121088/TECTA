# Installs TECTA silently, checks what was installed, and removes it again.
# It changes the current user's installation: meant for a clean build machine.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'

function Assert([bool]$ok, [string]$what) {
    if (-not $ok) { throw "Failed: $what" }
    Write-Output "ok: $what"
}

$app = Join-Path $env:TEMP 'tecta-install-test'
$command = 'HKCU:\Software\Classes\TECTA.Project\shell\open\command'
$menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'TECTA.lnk'
$quiet = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'

$run = Start-Process $Setup ($quiet + "/DIR=`"$app`"") -Wait -PassThru
Assert ($run.ExitCode -eq 0) 'installs'
Assert (Test-Path "$app\tecta.exe") 'program'
Assert (Test-Path "$app\installed.txt") 'installed marker'
Assert (Test-Path "$app\LICENSE") 'license'
Assert (Test-Path $menu) 'Start menu entry'
Assert ((Get-Item $command).GetValue('') -eq "`"$app\tecta.exe`" `"%1`"") '.tecta files open with TECTA'

# The program starts and answers without a window.
$ping = '{"jsonrpc":"2.0","id":1,"method":"ping"}'
$answer = $ping | & "$app\tecta.exe" --mcp | Out-String
Assert ($answer -match '"result":\{\}') 'program answers'

# An update from inside TECTA (src\update\install.rs), while a program still
# uses the old one: that one goes on, and the new TECTA opens the project.
$start = New-Object Diagnostics.ProcessStartInfo "$app\tecta.exe", '--mcp'
$start.UseShellExecute = $false
$start.RedirectStandardInput = $true
$start.RedirectStandardOutput = $true
$relay = [Diagnostics.Process]::Start($start)
Start-Sleep -Seconds 2
Assert (-not $relay.HasExited) 'a program uses TECTA'
$project = Join-Path $env:TEMP 'tecta update test.tecta'
$run = Start-Process $Setup ('/SILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOCLOSEAPPLICATIONS',
    '/NOCANCEL', '/TECTAUPDATE=1', "`"/DIR=$app`"", "`"/PROJECT=$project`"") -PassThru
$null = $run.Handle
$opened = $null
for ($i = 0; $i -lt 1200 -and -not $opened; $i++) {
    $opened = Get-CimInstance Win32_Process -Filter "Name='tecta.exe'" |
        Where-Object { $_.CommandLine -like "*$project*" }
    if (-not $opened) { Start-Sleep -Milliseconds 200 }
}
Assert ([bool]$opened) 'opens the project after an update'
Stop-Process -Id $opened.ProcessId -Force -ErrorAction SilentlyContinue
$run.WaitForExit()
Assert ($run.ExitCode -eq 0) 'updates'
Assert (-not $relay.HasExited) 'leaves a running TECTA alone'
Assert (Test-Path "$app\tecta.old-1.exe") 'moves the program in use aside'
Assert (($ping | & "$app\tecta.exe" --mcp | Out-String) -match '"result":\{\}') 'updated program answers'
$relay.StandardInput.Close()
$relay.WaitForExit()

$run = Start-Process "$app\unins000.exe" $quiet -Wait -PassThru
Assert ($run.ExitCode -eq 0) 'uninstalls'
for ($i = 0; $i -lt 50 -and (Test-Path "$app\tecta.exe"); $i++) { Start-Sleep -Milliseconds 200 }
Assert (-not (Test-Path "$app\tecta.exe")) 'program removed'
Assert (-not (Test-Path "$app\tecta.old-1.exe")) 'earlier program removed'
Assert (-not (Test-Path $menu)) 'Start menu entry removed'
Assert (-not (Test-Path $command)) 'file type removed'
