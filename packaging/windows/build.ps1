# Builds the plugin and its helper for 64-bit Windows and packs them, into dist\:
#
#   packaging\windows\build.ps1              a .zip for the processor of this computer
#   packaging\windows\build.ps1 -Arch arm64  for Windows on ARM (x64: for processors of Intel and AMD)
#   packaging\windows\build.ps1 -Installer   no build: makes the installer from dist\windows-x64 and dist\windows-arm64,
#                                            which have to be there. Needs Inno Setup 6.3 or newer.
#   packaging\windows\build.ps1 -Install     and puts the plugin where OBS finds it
param([ValidateSet('x64', 'arm64')][string]$Arch, [switch]$Installer, [switch]$Install)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..\..')

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value

if ($Installer) {
    foreach ($folder in 'dist\windows-x64', 'dist\windows-arm64') {
        if (-not (Test-Path "$folder\obs-keycloak\bin\64bit\obs-keycloak.dll")) { throw "$folder is not built yet" }
    }
    $iscc = (Get-Command iscc.exe -ErrorAction SilentlyContinue).Source
    if (-not $iscc) {
        $iscc = 'C:\Program Files (x86)\Inno Setup 6\ISCC.exe', 'C:\Program Files\Inno Setup 6\ISCC.exe' |
            Where-Object { Test-Path $_ } | Select-Object -First 1
    }
    if (-not $iscc) { throw 'Inno Setup 6 is not installed: https://jrsoftware.org/isdl.php' }
    $dist = (Resolve-Path dist).Path
    & $iscc /Qp "/DVersion=$version" "/DX64=$dist\windows-x64" "/DArm64=$dist\windows-arm64" "/O$dist" `
        packaging\windows\installer.iss
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Output "dist\obs-keycloak-$version-windows-setup.exe"
    exit 0
}

if (-not $Arch) {
    # What this Windows is made for. A PowerShell for Intel says so on an ARM computer too, so it is not asked itself.
    $machine = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
    $Arch = if ("$machine" -eq 'Arm64') { 'arm64' } else { 'x64' }
}
$target = @{ x64 = 'x86_64-pc-windows-msvc'; arm64 = 'aarch64-pc-windows-msvc' }[$Arch]
# The runtime of Visual C++ goes into the files: nobody has to install it. And the names of folders on this computer
# do not belong into what it builds.
$flags = '-C', 'target-feature=+crt-static', "--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$PWD=."
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
cargo build --release --locked --package keycloak-obs --package keycloak-sentinel --target $target
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$built = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }

$name = "windows-$Arch"
$out = "dist\$name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
$plugin = "$out\obs-keycloak"
# "64bit" is what OBS calls this folder on both kinds of processors. The helper lies beside the plugin: that is where
# the plugin looks for it. OBS itself only looks at files that end in ".dll".
New-Item -ItemType Directory -Force "$plugin\bin\64bit", "$plugin\data\locale" | Out-Null
Copy-Item "$built\$target\release\obs_keycloak.dll" "$plugin\bin\64bit\obs-keycloak.dll"
Copy-Item "$built\$target\release\keycloak-sentinel.exe" "$plugin\bin\64bit\keycloak-sentinel.exe"
Copy-Item data\locale\*.ini "$plugin\data\locale"
Copy-Item LICENSE, THIRD-PARTY-NOTICES.txt "$plugin\data"
Copy-Item LICENSE, THIRD-PARTY-NOTICES.txt, README.md, README.ko.md $out
New-Item -ItemType Directory -Force "$out\docs\img" | Out-Null
Copy-Item docs\img\en-US.png, docs\img\ko-KR.png "$out\docs\img"
Copy-Item packaging\windows\install-portable.ps1, packaging\windows\install.cmd, packaging\windows\uninstall.cmd $out

# Both files are really for this processor: the header of a program says so.
$want = @{ x64 = 0x8664; arm64 = 0xAA64 }[$Arch]
foreach ($file in "$plugin\bin\64bit\obs-keycloak.dll", "$plugin\bin\64bit\keycloak-sentinel.exe") {
    $bytes = [System.IO.File]::ReadAllBytes((Resolve-Path $file))
    $is = [System.BitConverter]::ToUInt16($bytes, [System.BitConverter]::ToInt32($bytes, 0x3c) + 4)
    if ($is -ne $want) { throw ('{0} is for another processor: {1:x}' -f $file, $is) }
    $text = [System.Text.Encoding]::ASCII.GetString($bytes)
    if ($text.Contains("$env:USERPROFILE\")) { throw "$file names a folder of this computer" }
}
# The helper runs where it can: not on a computer with the other kind of processor.
$here = if ("$([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture)" -eq 'Arm64') { 'arm64' } else { 'x64' }
if ($here -eq $Arch -or $Arch -eq 'x64') {
    $said = & "$plugin\bin\64bit\keycloak-sentinel.exe" --version
    if ("$said" -ne "keycloak-sentinel $version") { throw "the helper does not run: $said" }
}

$zip = "dist\obs-keycloak-$version-$name.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path "$out\*" -DestinationPath $zip
Write-Output $zip

if ($Install) {
    & "$out\install-portable.ps1"
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
