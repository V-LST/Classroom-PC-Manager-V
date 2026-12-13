# Classroom PC manager: build the Windows installer on Windows.
# Called by build.bat (build) and windows-release.bat (build + upload to GitHub).
#
#   build.ps1            -> dist\Classroom-PC-manager-<ver>-windows-x64-setup.exe
#   build.ps1 -Upload    -> also uploads to the existing v<ver> release and updates SHA256SUMS
#
# Missing tools (Rust, C++ build tools, NSIS, gh) are installed with winget.
param(
    [switch]$Upload,
    [switch]$NoInstallTools,
    [string]$NsisPath,
    [string]$TargetDir
)
$ErrorActionPreference = "Continue"
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
Set-Location $root
New-Item -ItemType Directory -Force -Path "$root\dist" | Out-Null
$repo = "V-LST/Classroom-PC-Manager-V"
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Step($t) { Write-Host ""; Write-Host "=== $t ===" -ForegroundColor Green }

# Search PATH and the usual installation folders.
function Find-Tool($exe, $dirs) {
    $c = Get-Command $exe -ErrorAction SilentlyContinue
    if ($c) { return $c.Source }
    foreach ($d in $dirs) {
        if ($d -and (Test-Path (Join-Path $d $exe))) { return (Join-Path $d $exe) }
    }
    return $null
}

function Winget-Install($id, $extra) {
    if ($NoInstallTools) { throw "Required tool '$id' is missing. Automatic installation is disabled." }
    if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
        throw "winget not found. Install '$id' manually and try again."
    }
    $wargs = @("install", "-e", "--id", $id, "--accept-package-agreements", "--accept-source-agreements")
    if ($extra) { $wargs += $extra }
    Write-Host "Installing: $id"
    & winget @wargs
}

# Asks for a tool; installs it with winget once if it is missing.
function Require($exe, $dirs, $id, $extra) {
    $p = Find-Tool $exe $dirs
    if (-not $p) { Winget-Install $id $extra; $p = Find-Tool $exe $dirs }
    if (-not $p) { throw "$exe not found. Restart the computer and try again." }
    Write-Host "$exe : $p"
    return $p
}

try {
    $ver = (Select-String -Path "$root\Cargo.toml" -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches.Groups[1].Value
    if (-not $ver) { throw "Could not read the version from Cargo.toml." }
    $exeName = "Classroom-PC-manager-$ver-windows-x64-setup.exe"
    $exe = Join-Path $root "dist\$exeName"
    Write-Host "Classroom PC manager $ver"

    # --- Tools ---------------------------------------------------------------------------------
    Step "Tools"
    $vsw = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $vc = $null
    if (Test-Path $vsw) {
        $vc = & $vsw -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    }
    if ($vc) { Write-Host "C++ build tools: available" } else {
        Write-Host "Installing C++ build tools (large download; administrator access required)..."
        Winget-Install "Microsoft.VisualStudio.2022.BuildTools" @("--override", "--wait --quiet --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended")
    }
    $cargo = Require "cargo.exe" @("$env:USERPROFILE\.cargo\bin") "Rustlang.Rustup" $null
    $env:Path = "$(Split-Path $cargo);$env:Path"
    if (((& rustup toolchain list 2>$null) -join " ") -notmatch "x86_64-pc-windows-msvc") {
        if ($NoInstallTools) { throw "MSVC Rust toolchain is missing. Automatic installation is disabled." }
        & rustup toolchain install stable-x86_64-pc-windows-msvc --profile minimal
        & rustup default stable-x86_64-pc-windows-msvc
    }
    if ($NsisPath) {
        if (-not (Test-Path -LiteralPath $NsisPath -PathType Leaf)) { throw "NSIS compiler not found: $NsisPath" }
        $nsis = (Resolve-Path -LiteralPath $NsisPath).Path
    } else {
        $nsis = Require "makensis.exe" @("${env:ProgramFiles(x86)}\NSIS", "$env:ProgramFiles\NSIS") "NSIS.NSIS" $null
    }

    # --- Build ---------------------------------------------------------------------------------
    Step "Building programs"
    # An isolated output directory lets a new build coexist with a running older copy.
    if (-not $TargetDir) { $TargetDir = $env:CARGO_TARGET_DIR }
    if (-not $TargetDir) { $TargetDir = Join-Path $root "target" }
    if (-not [System.IO.Path]::IsPathRooted($TargetDir)) { $TargetDir = Join-Path $root $TargetDir }
    $TargetDir = [System.IO.Path]::GetFullPath($TargetDir)
    & $cargo build --release --target-dir $TargetDir -p vimora-teacher -p vimora-student
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed (see the message above)." }

    Step "Installer icon"
    & "$root\branding\tools\build_installer_icon.ps1"
    if (-not $?) { throw "Could not generate the installer icon." }

    Step "Installer (NSIS)"
    & $nsis -V2 "-DVERSION=$ver" "-DBINDIR=$TargetDir\release" "-DOUTFILE=..\..\dist\$exeName" "$root\installer\windows\vimora.nsi"
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path $exe)) { throw "NSIS could not create the installer." }
    $hash = (Get-FileHash $exe -Algorithm SHA256).Hash.ToLower()
    [System.IO.File]::WriteAllText("$root\dist\SHA256SUMS", "$hash  $exeName`n", $utf8)
    Write-Host ("Ready: dist\{0}  ({1} MB)" -f $exeName, [math]::Round((Get-Item $exe).Length / 1MB, 1)) -ForegroundColor Green

    if (-not $Upload) { exit 0 }

    # --- Upload to GitHub (windows-release.bat) ------------------------------------------------
    Step "GitHub release v$ver"
    $gh = Require "gh.exe" @("$env:ProgramFiles\GitHub CLI", "$env:LOCALAPPDATA\Programs\GitHub CLI") "GitHub.cli" $null
    & $gh auth status *> $null
    if ($LASTEXITCODE -ne 0) {
        & $gh auth login --hostname github.com --git-protocol https --web
        if ($LASTEXITCODE -ne 0) { throw "Could not sign in to GitHub." }
    }
    & $gh release view "v$ver" --repo $repo --json tagName *> $null
    if ($LASTEXITCODE -ne 0) { throw "Release v$ver was not found on GitHub (create it on Ubuntu first)." }
    # Keep the release's other lines (Ubuntu packages), replace the Windows one.
    $tmp = Join-Path $env:TEMP "vimora-release-$ver"
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    & $gh release download "v$ver" --repo $repo -p SHA256SUMS -D $tmp
    $sums = Join-Path $tmp "SHA256SUMS"
    $lines = @()
    if (Test-Path $sums) { $lines = @(Get-Content $sums | Where-Object { $_ -and ($_ -notmatch "windows-x64-setup\.exe") }) }
    $lines += "$hash  $exeName"
    [System.IO.File]::WriteAllText($sums, (($lines -join "`n") + "`n"), $utf8)
    # Student computers install only a signed list (key: %USERPROFILE%\.config\vimora-release\release.key).
    & $cargo run -q -p vimora-update --example sign -- sign $sums
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path "$sums.sig")) { throw "Could not sign SHA256SUMS: release.key is missing (copy ~/.config/vimora-release/release.key from Ubuntu)." }
    & $gh release upload "v$ver" $exe $sums "$sums.sig" --repo $repo --clobber
    if ($LASTEXITCODE -ne 0) { throw "Upload failed." }
    Write-Host "Uploaded: https://github.com/$repo/releases/tag/v$ver" -ForegroundColor Green
    exit 0
}
catch {
    Write-Host ""
    Write-Host "ERROR: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
