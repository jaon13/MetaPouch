<#
.SYNOPSIS
    Build a Windows x64 MSI installer (WiX v4) and portable ZIP archive for Meta-Pouch.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File packaging/msi/build_msi.ps1
    powershell -ExecutionPolicy Bypass -File packaging/msi/build_msi.ps1 -SkipBuild
#>
[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$OutDir = "dist",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$CargoToml = Join-Path $RepoRoot "Cargo.toml"

if ([string]::IsNullOrWhiteSpace($Version)) {
    $tomlText = Get-Content -Path $CargoToml -Raw
    if ($tomlText -match '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"') {
        $Version = $Matches[1]
    } else {
        throw "Failed to derive workspace version from $CargoToml"
    }
}

$WixCmd = Get-Command wix -ErrorAction SilentlyContinue
if (-not $WixCmd) {
    throw "WiX CLI (wix.exe) not found in PATH. Install with: dotnet tool install --global wix --version 4.0.5"
}

if (-not $SkipBuild) {
    Write-Host "Building release binaries (fastarc-cli, fastarc-gui)..." -ForegroundColor Cyan
    Push-Location $RepoRoot
    try {
        cargo build --release -p fastarc-cli -p fastarc-gui
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

$GuiExe = Join-Path $RepoRoot "target\release\metapouch-gui.exe"
$CliExe = Join-Path $RepoRoot "target\release\metapouch.exe"
if (-not (Test-Path $GuiExe)) { throw "Missing $GuiExe" }
if (-not (Test-Path $CliExe)) { throw "Missing $CliExe" }

function Convert-PngToIco {
    param(
        [Parameter(Mandatory = $true)][string]$PngPath,
        [Parameter(Mandatory = $true)][string]$IcoPath
    )
    $png = [System.IO.File]::ReadAllBytes($PngPath)
    $ms = New-Object System.IO.MemoryStream
    $bw = New-Object System.IO.BinaryWriter($ms)
    try {
        # ICONDIR (6 bytes)
        $bw.Write([uint16]0) # Reserved
        $bw.Write([uint16]1) # Type: 1 = icon
        $bw.Write([uint16]1) # Count: 1 image
        # ICONDIRENTRY (16 bytes; 0x00 means 256px)
        $bw.Write([byte]0)
        $bw.Write([byte]0)
        $bw.Write([byte]0)
        $bw.Write([byte]0)
        $bw.Write([uint16]1) # Color planes
        $bw.Write([uint16]32) # Bits per pixel
        $bw.Write([uint32]$png.Length) # Image data size
        $bw.Write([uint32]22) # Offset = 6 + 16
        # PNG payload
        $bw.Write($png)
        $bw.Flush()
        [System.IO.File]::WriteAllBytes($IcoPath, $ms.ToArray())
    } finally {
        $bw.Dispose()
        $ms.Dispose()
    }
}

$OutFull = if ([System.IO.Path]::IsPathRooted($OutDir)) { $OutDir } else { Join-Path $RepoRoot $OutDir }
$StagingDir = Join-Path $OutFull "msi_staging"
$IconTmp = Join-Path $OutFull "msi_icons_tmp"
$PortableStage = Join-Path $OutFull "portable_staging"

foreach ($d in @($StagingDir, $IconTmp, $PortableStage)) {
    if (Test-Path $d) { Remove-Item -Path $d -Recurse -Force }
}
New-Item -ItemType Directory -Path (Join-Path $StagingDir "Fonts") -Force | Out-Null
New-Item -ItemType Directory -Path $IconTmp -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $PortableStage "Fonts") -Force | Out-Null

Write-Host "Staging binaries, fonts, legal docs, icons, and License.rtf..." -ForegroundColor Cyan
Copy-Item -Force $GuiExe (Join-Path $StagingDir "metapouch-gui.exe")
Copy-Item -Force $CliExe (Join-Path $StagingDir "metapouch.exe")
Copy-Item -Force (Join-Path $RepoRoot "LICENSE-COMMERCIAL.md") (Join-Path $StagingDir "LICENSE-COMMERCIAL.md")
Copy-Item -Force (Join-Path $RepoRoot "PRIVACY.md") (Join-Path $StagingDir "PRIVACY.md")
Copy-Item -Force (Join-Path $RepoRoot "THIRD_PARTY_NOTICES.txt") (Join-Path $StagingDir "THIRD_PARTY_NOTICES.txt")

$FontSrc = Join-Path $RepoRoot "assets\fonts"
$RequiredFonts = @(
    "Pretendard-Medium.ttf",
    "PretendardJP-Medium.ttf",
    "NotoSansSC-Medium.ttf",
    "JetBrainsMono-Regular.ttf"
)
foreach ($f in $RequiredFonts) {
    $src = Join-Path $FontSrc $f
    if (-not (Test-Path $src)) { throw "Missing bundled font: $src" }
    Copy-Item -Force $src (Join-Path $StagingDir "Fonts\$f")
}

# Export 256px PNGs and wrap as Vista+ PNG-in-ICO files
$proc = Start-Process -FilePath $GuiExe -ArgumentList "--export-icon-previews", $IconTmp -Wait -PassThru
if ($proc.ExitCode -ne 0) { throw "Icon export failed with exit code $($proc.ExitCode)" }
Convert-PngToIco -PngPath (Join-Path $IconTmp "metapouch_app_256.png") -IcoPath (Join-Path $StagingDir "metapouch_app.ico")
Convert-PngToIco -PngPath (Join-Path $IconTmp "mpch_file_256.png") -IcoPath (Join-Path $StagingDir "mpch_file.ico")

$LicenseRtf = @'
{\rtf1\ansi\deff0
{\fonttbl{\f0 Segoe UI;}}
\fs20\b Meta-Pouch End-User License Agreement (Freeware)\b0\par
\par
Copyright (c) 2026 Kim Jae-eon. All rights reserved.\par
\par
1. FREE FOR EVERYONE\par
Meta-Pouch may be installed and used completely free of charge by individuals, students, non-profit organizations, all businesses (including SMBs, mid-sized companies, and large enterprises), and government or public institutions.\par
\par
2. PRIVACY & SUSTAINABILITY\par
Meta-Pouch runs locally on your PC with zero telemetry, zero cookies, and zero third-party ad SDKs. Optional brief direct-sponsor notices obey a 1-hour cooldown (<=15s) and can be dismissed immediately or turned off in Modules settings. An optional paid Pro plan may be offered separately for ad-free builds, offline deployment packages, and priority support.\par
\par
3. RESTRICTIONS & AUTHORIZED DISTRIBUTION\par
Unauthorized resale or modification is prohibited. Redistribution and installation of unmodified official packages via Microsoft Store, Snap Store, Flathub, and official MetaPouch-Public releases are expressly authorized. Third-party open-source and SIL OFL-1.1 font notices are included in THIRD_PARTY_NOTICES.txt.\par
\par
4. WARRANTY DISCLAIMER\par
This software is provided "AS IS", without warranty of any kind.\par
\par
Contact & Inquiries: https://github.com/jaon13/MetaPouch-Public/issues\par
}
'@
[System.IO.File]::WriteAllText((Join-Path $StagingDir "License.rtf"), $LicenseRtf, [System.Text.Encoding]::ASCII)

$WxsPath = Join-Path $PSScriptRoot "MetaPouch.wxs"
$OutMsi = Join-Path $OutFull "Meta-Pouch-$Version-x64.msi"
if (Test-Path $OutMsi) { Remove-Item -Force $OutMsi }

Write-Host "Building MSI with WiX v4 -> $OutMsi" -ForegroundColor Cyan
wix build $WxsPath `
    -ext WixToolset.UI.wixext `
    -arch x64 `
    -d "Version=$Version" `
    -d "StageDir=$StagingDir" `
    -o $OutMsi
if ($LASTEXITCODE -ne 0) {
    throw "wix build failed with exit code $LASTEXITCODE"
}

# Remove WiX PDB debug artifact if emitted beside MSI
$OutWixPdb = [System.IO.Path]::ChangeExtension($OutMsi, ".wixpdb")
if (Test-Path $OutWixPdb) { Remove-Item -Force $OutWixPdb }

# Build portable ZIP (binaries + Fonts + legal docs only)
Copy-Item -Force (Join-Path $StagingDir "metapouch-gui.exe") (Join-Path $PortableStage "metapouch-gui.exe")
Copy-Item -Force (Join-Path $StagingDir "metapouch.exe") (Join-Path $PortableStage "metapouch.exe")
Copy-Item -Force (Join-Path $StagingDir "LICENSE-COMMERCIAL.md") (Join-Path $PortableStage "LICENSE-COMMERCIAL.md")
Copy-Item -Force (Join-Path $StagingDir "PRIVACY.md") (Join-Path $PortableStage "PRIVACY.md")
Copy-Item -Force (Join-Path $StagingDir "THIRD_PARTY_NOTICES.txt") (Join-Path $PortableStage "THIRD_PARTY_NOTICES.txt")
Copy-Item -Force (Join-Path $StagingDir "Fonts\*.ttf") (Join-Path $PortableStage "Fonts\")

$OutZip = Join-Path $OutFull "Meta-Pouch-$Version-windows-x64-portable.zip"
if (Test-Path $OutZip) { Remove-Item -Force $OutZip }

Write-Host "Building portable ZIP -> $OutZip" -ForegroundColor Cyan
Compress-Archive -Path (Join-Path $PortableStage "*") -DestinationPath $OutZip -CompressionLevel Optimal

foreach ($d in @($StagingDir, $IconTmp, $PortableStage)) {
    if (Test-Path $d) { Remove-Item -Path $d -Recurse -Force }
}

Write-Host ""
Write-Host "SUCCESS:" -ForegroundColor Green
foreach ($artifact in @($OutMsi, $OutZip)) {
    $fi = Get-Item -LiteralPath $artifact
    $hash = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host ("  {0} ({1:N2} MiB / {2} bytes)" -f $fi.Name, ($fi.Length / 1MB), $fi.Length)
    Write-Host ("    SHA-256: {0}" -f $hash)
}
