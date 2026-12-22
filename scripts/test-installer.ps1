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

$run = Start-Process "$app\unins000.exe" $quiet -Wait -PassThru
Assert ($run.ExitCode -eq 0) 'uninstalls'
for ($i = 0; $i -lt 50 -and (Test-Path "$app\tecta.exe"); $i++) { Start-Sleep -Milliseconds 200 }
Assert (-not (Test-Path "$app\tecta.exe")) 'program removed'
Assert (-not (Test-Path $menu)) 'Start menu entry removed'
Assert (-not (Test-Path $command)) 'file type removed'
