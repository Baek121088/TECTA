# Builds the Windows release of TECTA and packages it as a zip and an installer.
#
#   powershell -ExecutionPolicy Bypass -File scripts\package.ps1 [-SkipBuild] [-SkipTests] [-RequireInstaller]
#
# The build is reproducible from the same commit, toolchain and Cargo.lock:
# dependencies come only from Cargo.lock (--locked), and BUILD-INFO.txt in
# the package records the commit, toolchain and SHA-256 hashes.
param(
    [switch]$SkipBuild,
    [switch]$SkipTests,
    [switch]$RequireInstaller
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Invoke-Checked([string]$exe, [string[]]$arguments) {
    & $exe @arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$exe $($arguments -join ' ') failed with exit code $LASTEXITCODE"
    }
}

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value
$name = "tecta-$version-windows-x64"
$dist = Join-Path $root 'dist'
# Stage outside dist: people unzip and run TECTA there, and it saves projects,
# autosaves and exports next to itself. Only our own staging copy is wiped.
$stage = Join-Path $root "target\package\$name"
$zip = Join-Path $dist "$name.zip"

# These are for trying out updates (src\update\fetch.rs), never for a release.
if ($env:TECTA_UPDATE_SOURCE -or $env:TECTA_UPDATE_AS) {
    throw 'Unset TECTA_UPDATE_SOURCE and TECTA_UPDATE_AS to package a release'
}
if (-not $SkipTests) {
    Invoke-Checked cargo @('test', '--locked')
}
if (-not $SkipBuild) {
    # The compiler writes source paths into the program. Neutral names keep the
    # builder's user name and folders out of it.
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $rustHome = (& rustc --print sysroot).Trim()
    $remap = @("$env:USERPROFILE=home", "$rustHome=rust", "$cargoHome=cargo", "$root=tecta") |
        ForEach-Object { "--remap-path-prefix=$_" }
    $env:CARGO_ENCODED_RUSTFLAGS = $remap -join [char]0x1f
    try { Invoke-Checked cargo @('build', '--release', '--locked') }
    finally { Remove-Item Env:CARGO_ENCODED_RUSTFLAGS }
}
$exe = Join-Path $root 'target\release\tecta.exe'
if (-not (Test-Path $exe)) {
    throw "Release executable not found: $exe"
}

$text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($exe))
foreach ($private in $env:USERPROFILE, $env:USERPROFILE.Replace('\', '/'), $root) {
    if ($text.IndexOf($private, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        throw "The program contains a path of this computer. Build it without -SkipBuild."
    }
}

if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
if (Test-Path $zip) { Remove-Item -Force $zip }
New-Item -ItemType Directory -Force (Join-Path $stage 'docs'), $dist | Out-Null

Copy-Item $exe $stage
Copy-Item -Recurse README.md, README.ko.md, LICENSE, SECURITY.md, THIRD-PARTY-LICENSES $stage
Copy-Item docs\user-guide.md, docs\project-files.md, docs\commands.md (Join-Path $stage 'docs')
Copy-Item -Recurse docs\images (Join-Path $stage 'docs')
# The doors, signs, lamps and so on of the Library.
New-Item -ItemType Directory -Force (Join-Path $stage 'assets') | Out-Null
Copy-Item -Recurse assets\library (Join-Path $stage 'assets')
# The module scripts import; TECTA carries its own copy for its editor.
New-Item -ItemType Directory -Force (Join-Path $stage 'python') | Out-Null
Copy-Item python\tecta.py (Join-Path $stage 'python')

function Get-Sha256([string]$path) {
    (Get-FileHash -Algorithm SHA256 $path).Hash.ToLowerInvariant()
}

$commit = (& git rev-parse HEAD).Trim()
$dirty = if ((& git status --porcelain --untracked-files=no) -ne $null) { ' (uncommitted changes)' } else { '' }
$info = @(
    "TECTA $version",
    "Commit: $commit$dirty",
    "Toolchain: $((& rustc -V).Trim()); $((& cargo -V).Trim())",
    "Target: x86_64-pc-windows-msvc",
    "Build: cargo build --release --locked",
    "Cargo.lock SHA-256: $(Get-Sha256 (Join-Path $root 'Cargo.lock'))",
    "tecta.exe SHA-256: $(Get-Sha256 (Join-Path $stage 'tecta.exe'))"
)
Set-Content -Encoding ascii -Path (Join-Path $stage 'BUILD-INFO.txt') -Value $info

Compress-Archive -Path $stage -DestinationPath $zip
$outputs = @($zip)

# The installer needs Inno Setup 6 (https://jrsoftware.org/isinfo.php).
$iscc = @(${env:ProgramFiles(x86)}, $env:ProgramFiles, "$env:LOCALAPPDATA\Programs") |
    ForEach-Object { Join-Path $_ 'Inno Setup 6\ISCC.exe' } |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iscc) {
    Invoke-Checked $iscc @('/Q', "/DVersion=$version", "/DStage=$stage", "/O$dist",
        (Join-Path $PSScriptRoot 'installer.iss'))
    $outputs += Join-Path $dist "tecta-$version-setup.exe"
} elseif ($RequireInstaller) {
    throw 'Inno Setup 6 was not found'
} else {
    Write-Warning 'Inno Setup 6 was not found: no installer was made.'
}

$sums = $outputs | ForEach-Object { "$(Get-Sha256 $_)  $(Split-Path -Leaf $_)" }
[IO.File]::WriteAllText((Join-Path $dist 'SHA256SUMS.txt'), ($sums -join "`n") + "`n")
$sums | Write-Output
