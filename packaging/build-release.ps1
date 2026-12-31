<#
.SYNOPSIS
  Build reproducible Windows release artifacts for VeloPWL:
  - VeloPWL-v<ver>-windows-x86_64.zip        (portable + remote auto-update payload)
  - VeloPWL-Setup-v<ver>-windows-x86_64.exe  (Inno Setup 6 per-user installer)
  - manifest.json                            (remote auto-updater manifest with SHA-256)
  - SHA256SUMS.txt                           (standard SHA-256 checksums)
#>
[CmdletBinding()]
param(
    [string]$Repo = "Liuxd-1230/VeloPWL",
    [string]$OutputDirectory,
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $Root

# 1. Read workspace version from Cargo.toml
$cargoToml = Get-Content (Join-Path $Root "Cargo.toml") -Raw
if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
    $Version = $Matches[1]
} else {
    throw "Could not parse workspace version from Cargo.toml"
}
$Tag = "v$Version"
Write-Host "==> Building VeloPWL Release $Tag ($Repo)" -ForegroundColor Cyan

# 2. Build frontend + Rust release binaries
if (-not $SkipBuild) {
    Write-Host "==> Building web frontend production bundle..." -ForegroundColor Cyan
    & npm.cmd --prefix (Join-Path $Root "web") run build
    if ($LASTEXITCODE -ne 0) { throw "Frontend build failed" }

    Write-Host "==> Building Rust release binaries (VeloPWL desktop, velopwl-server, velopwl-mcp)..." -ForegroundColor Cyan
    & cargo build --release -p velopwl-desktop -p velopwl-server -p velopwl-mcp
    if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed" }
}

# 3. Stage clean installation tree
$OutDir = if ($OutputDirectory) { [IO.Path]::GetFullPath($OutputDirectory, $Root) } else { Join-Path $Root "dist-release" }
# Never clear the release directory. A fresh stage also prevents stale assets.
$StageRoot = Join-Path $OutDir ("stage-" + [guid]::NewGuid().ToString("N") + "\VeloPWL")
New-Item -ItemType Directory -Force -Path $StageRoot | Out-Null

Copy-Item (Join-Path $Root "target\release\VeloPWL.exe") $StageRoot
Copy-Item (Join-Path $Root "target\release\velopwl-server.exe") $StageRoot
Copy-Item (Join-Path $Root "target\release\velopwl-mcp.exe") $StageRoot
Copy-Item (Join-Path $Root "packaging\windows\VeloPWL.vbs") $StageRoot
Copy-Item (Join-Path $Root "packaging\windows\VeloPWL.cmd") $StageRoot
Copy-Item (Join-Path $Root "LICENSE") $StageRoot
Copy-Item (Join-Path $Root "README.md") $StageRoot
Copy-Item -Recurse (Join-Path $Root "web\dist") (Join-Path $StageRoot "web")
Copy-Item -Recurse (Join-Path $Root "examples") (Join-Path $StageRoot "examples")
if (Test-Path (Join-Path $Root "plugins")) {
    Copy-Item -Recurse (Join-Path $Root "plugins") (Join-Path $StageRoot "plugins")
}

New-Item -ItemType Directory -Force -Path (Join-Path $StageRoot "docs") | Out-Null
foreach ($doc in @("agent-drafts.md", "schematic-regions.md")) {
    Copy-Item (Join-Path $Root "docs/$doc") (Join-Path $StageRoot "docs")
}

# 4. Create Portable / Auto-Update Payload ZIP
$ZipName = "VeloPWL-$Tag-windows-x86_64.zip"
$ZipPath = Join-Path $OutDir $ZipName
Write-Host "==> Creating portable / OTA update archive: $ZipName" -ForegroundColor Cyan
Compress-Archive -Path (Join-Path $StageRoot "*") -DestinationPath $ZipPath -CompressionLevel Optimal -Force

# 5. Locate Inno Setup 6 compiler (ISCC.exe) and build Setup EXE
$IsccCandidates = @(
    (Get-Command iscc -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source),
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) }

$Iscc = $IsccCandidates | Select-Object -First 1
if (-not $Iscc) {
    throw "Inno Setup 6 (ISCC.exe) not found. Install via: winget install JRSoftware.InnoSetup"
}

$SetupName = "VeloPWL-Setup-$Tag-windows-x86_64.exe"
$SetupPath = Join-Path $OutDir $SetupName
Write-Host "==> Compiling Windows Setup installer with $Iscc..." -ForegroundColor Cyan
& $Iscc `
    "/DMyAppVersion=$Version" `
    "/DStageDir=$StageRoot" `
    "/DOutputDirPath=$OutDir" `
    (Join-Path $Root "packaging\windows\velopwl.iss")
if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }
if (-not (Test-Path $SetupPath)) { throw "Expected installer not found at $SetupPath" }

# 6. Compute SHA-256 digests and generate SHA256SUMS.txt + manifest.json
$ZipHash = (Get-FileHash -Algorithm SHA256 $ZipPath).Hash.ToLowerInvariant()
$ZipSize = (Get-Item $ZipPath).Length
$SetupHash = (Get-FileHash -Algorithm SHA256 $SetupPath).Hash.ToLowerInvariant()
$SetupSize = (Get-Item $SetupPath).Length

$SumsPath = Join-Path $OutDir "SHA256SUMS.txt"
@(
    "$SetupHash  $SetupName"
    "$ZipHash  $ZipName"
) | Set-Content -Encoding utf8NoBOM $SumsPath

$PublishedAt = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
$BaseDl = "https://github.com/$Repo/releases/download/$Tag"
$Manifest = [ordered]@{
    version = $Version
    tag = $Tag
    published_at = $PublishedAt
    release_url = "https://github.com/$Repo/releases/tag/$Tag"
    notes = "VeloPWL $Tag — 新增 Agent 对话历史与可选用量栏，切换图纸保留对话，支持草稿审核、稳态调参、器件固定与原理图分区。"
    windows_x86_64 = [ordered]@{
        name = $ZipName
        url = "$BaseDl/$ZipName"
        sha256 = $ZipHash
        size = $ZipSize
    }
    installer_x86_64 = [ordered]@{
        name = $SetupName
        url = "$BaseDl/$SetupName"
        sha256 = $SetupHash
        size = $SetupSize
    }
}
# Supply a PKCS#8 Ed25519 PEM via a protected file outside the release tree.
if ($env:VELOPWL_SIGNING_KEY_FILE) {
    if (-not $env:VELOPWL_UPDATE_PUBLIC_KEY) { throw "Missing pinned update public key" }
    $messagePath = [IO.Path]::GetTempFileName()
    $sigPath = [IO.Path]::GetTempFileName()
    try {
        [IO.File]::WriteAllText($messagePath, "VeloPWL/windows-x86_64`n$Version`n$ZipHash")
        & openssl pkeyutl -sign -rawin -inkey $env:VELOPWL_SIGNING_KEY_FILE -in $messagePath -out $sigPath
        if ($LASTEXITCODE -ne 0) { throw "Release signature failed" }
        $sig = [IO.File]::ReadAllBytes($sigPath)
        if ($sig.Length -ne 64) { throw "Expected an Ed25519 signature" }
        $Manifest.windows_x86_64["signature"] = [Convert]::ToBase64String($sig)
    } finally {
        Remove-Item -LiteralPath $messagePath,$sigPath -Force
    }
}
$ManifestPath = Join-Path $OutDir "manifest.json"
$Manifest | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8NoBOM $ManifestPath

Write-Host ""
Write-Host "==> Release artifacts ready in $OutDir :" -ForegroundColor Green
Get-ChildItem $OutDir -File | Format-Table Name, Length -AutoSize
