<#
.SYNOPSIS
    Build a Microsoft Store-ready MSIX package (x64) for MetaPouch using Windows SDK makeappx.exe.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File packaging/msix/build_msix.ps1
    powershell -ExecutionPolicy Bypass -File packaging/msix/build_msix.ps1 -PackageName "12345MyOrg.MetaPouch" -Publisher "CN=XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX" -PublisherDisplayName "MyOrg"
    powershell -ExecutionPolicy Bypass -File packaging/msix/build_msix.ps1 -SideloadSign
#>
[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$DisplayName = "Meta-Pouch",
    [string]$PackageName = "D4E04E6D.Meta-Pouch",
    [string]$Publisher = "CN=3696A6FC-A199-4193-AA3D-8544CCBA5AD6",
    [string]$PublisherDisplayName = "$([char]0xAE40)$([char]0xC81C)$([char]0xC5B8)",
    [string]$OutDir = "dist",
    [switch]$SkipBuild,
    [switch]$SideloadSign,
    [string]$CertPath = "",
    [string]$CertPassword = ""
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$CargoToml = Join-Path $RepoRoot "Cargo.toml"

if ([string]::IsNullOrWhiteSpace($Version)) {
    $tomlText = Get-Content -Path $CargoToml -Raw
    if ($tomlText -match '(?m)^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"') {
        $Version = "$($Matches[1]).$($Matches[2]).$($Matches[3]).0"
    } else {
        throw "Failed to derive workspace version from $CargoToml"
    }
}

function Find-WinSdkTool([string]$ToolName) {
    $candidates = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\$ToolName" -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending
    if ($candidates) {
        return $candidates[0].FullName
    }
    $onPath = Get-Command $ToolName -ErrorAction SilentlyContinue
    if ($onPath) {
        return $onPath.Source
    }
    throw "Windows SDK tool not found: $ToolName"
}

$MakeAppx = Find-WinSdkTool "makeappx.exe"
Write-Host "Using makeappx.exe: $MakeAppx" -ForegroundColor Cyan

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

$OutFull = if ([System.IO.Path]::IsPathRooted($OutDir)) { $OutDir } else { Join-Path $RepoRoot $OutDir }
$StagingDir = Join-Path $OutFull "msix_staging"
$AssetsDir = Join-Path $StagingDir "Assets"
if (Test-Path $StagingDir) {
    Remove-Item -Path $StagingDir -Recurse -Force
}
New-Item -ItemType Directory -Path $AssetsDir -Force | Out-Null

Write-Host "Exporting Microsoft Store visual assets..." -ForegroundColor Cyan
$exportProc = Start-Process -FilePath $GuiExe -ArgumentList @("--export-store-assets", "`"$AssetsDir`"") -Wait -PassThru -NoNewWindow
if ($exportProc.ExitCode -ne 0) {
    throw "metapouch-gui.exe --export-store-assets failed with exit code $($exportProc.ExitCode)"
}

Copy-Item -Path $GuiExe -Destination (Join-Path $StagingDir "metapouch-gui.exe") -Force
Copy-Item -Path $CliExe -Destination (Join-Path $StagingDir "metapouch.exe") -Force
foreach ($legalFile in @("LICENSE-COMMERCIAL.md", "THIRD_PARTY_NOTICES.txt")) {
    $srcLegal = Join-Path $RepoRoot $legalFile
    if (Test-Path $srcLegal) {
        Copy-Item -Path $srcLegal -Destination (Join-Path $StagingDir $legalFile) -Force
    }
}

$FontsSrc = Join-Path $RepoRoot "assets\fonts"
if (Test-Path $FontsSrc) {
    $FontsDst = Join-Path $StagingDir "Fonts"
    New-Item -ItemType Directory -Path $FontsDst -Force | Out-Null
    Copy-Item -Path (Join-Path $FontsSrc "*.ttf") -Destination $FontsDst -Force
}

$TemplatePath = Join-Path $PSScriptRoot "AppxManifest.template.xml"
$Manifest = Get-Content -Path $TemplatePath -Raw -Encoding UTF8
$Manifest = $Manifest.Replace('${DISPLAY_NAME}', $DisplayName)
$Manifest = $Manifest.Replace('${PACKAGE_NAME}', $PackageName)
$Manifest = $Manifest.Replace('${PUBLISHER}', $Publisher)
$Manifest = $Manifest.Replace('${PUBLISHER_DISPLAY_NAME}', $PublisherDisplayName)
$Manifest = $Manifest.Replace('${VERSION}', $Version)
$ManifestOut = Join-Path $StagingDir "AppxManifest.xml"
[System.IO.File]::WriteAllText($ManifestOut, $Manifest, (New-Object System.Text.UTF8Encoding($false)))

$MsixPath = Join-Path $OutFull "Meta-Pouch_${Version}_x64.msix"
Write-Host "Packing MSIX: $MsixPath" -ForegroundColor Cyan
& $MakeAppx pack /o /d $StagingDir /p $MsixPath
if ($LASTEXITCODE -ne 0) {
    throw "makeappx.exe pack failed with exit code $LASTEXITCODE"
}

if ($CertPath) {
    $SignTool = Find-WinSdkTool "signtool.exe"
    Write-Host "Signing MSIX with custom certificate: $CertPath" -ForegroundColor Cyan
    $signArgs = @("sign", "/fd", "SHA256", "/f", $CertPath)
    if ($CertPassword) {
        $signArgs += @("/p", $CertPassword)
    }
    $signArgs += $MsixPath
    & $SignTool @signArgs
    if ($LASTEXITCODE -ne 0) {
        throw "signtool.exe failed with exit code $LASTEXITCODE"
    }
} elseif ($SideloadSign) {
    $SignTool = Find-WinSdkTool "signtool.exe"
    Write-Host "Creating temporary self-signed certificate for local sideload testing..." -ForegroundColor Yellow
    $cert = New-SelfSignedCertificate -Type Custom -Subject $Publisher -KeyUsage DigitalSignature `
        -FriendlyName "MetaPouch Local Dev Signing" -CertStoreLocation "Cert:\CurrentUser\My" `
        -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
    $pfxPath = Join-Path $OutFull "MetaPouch_DevSideload.pfx"
    $cerPath = Join-Path $OutFull "MetaPouch_DevSideload.cer"
    $secPw = ConvertTo-SecureString -String "metapouch-dev" -Force -AsPlainText
    Export-PfxCertificate -Cert $cert -FilePath $pfxPath -Password $secPw | Out-Null
    Export-Certificate -Cert $cert -FilePath $cerPath | Out-Null
    & $SignTool sign /fd SHA256 /f $pfxPath /p "metapouch-dev" $MsixPath
    if ($LASTEXITCODE -ne 0) {
        throw "signtool.exe sideload signing failed with exit code $LASTEXITCODE"
    }
    Write-Host "Self-signed sideload cert exported to $cerPath" -ForegroundColor Yellow
} else {
    Write-Host "Note: Package left unsigned (recommended when uploading directly to Microsoft Partner Center, which re-signs with the Store certificate)." -ForegroundColor Gray
}

$Hash = (Get-FileHash -Path $MsixPath -Algorithm SHA256).Hash.ToLowerInvariant()
$HashFile = "${MsixPath}.sha256"
[System.IO.File]::WriteAllText($HashFile, "$Hash  $([System.IO.Path]::GetFileName($MsixPath))`n", [System.Text.Encoding]::ASCII)

$SizeMB = [Math]::Round((Get-Item $MsixPath).Length / 1MB, 2)
Write-Host "SUCCESS: $MsixPath ($SizeMB MiB)" -ForegroundColor Green
Write-Host "SHA-256: $Hash" -ForegroundColor Green
