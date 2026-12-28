# Builds the plugin and the keyboard helper for 64-bit Windows and packs them, for the processor of this computer:
#
#   scripts\package-windows.ps1              into dist\
#   scripts\package-windows.ps1 -Arch arm64  for Windows on ARM (x64: for processors of Intel and AMD)
#   scripts\package-windows.ps1 -Install     and puts the plugin where OBS finds it
param([ValidateSet('x64', 'arm64')][string]$Arch, [switch]$Install)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
if (-not $Arch) {
    # What this Windows is made for. A PowerShell for Intel says so on an ARM computer too, so it is not asked itself.
    $machine = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
    $Arch = if ("$machine" -eq 'Arm64') { 'arm64' } else { 'x64' }
}
$target = @{ x64 = 'x86_64-pc-windows-msvc'; arm64 = 'aarch64-pc-windows-msvc' }[$Arch]
# The runtime of Visual C++ goes into the files: nobody has to install it.
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --release --locked --package keycloak-obs --package keycloak-hook --target $target
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$name = "windows-$Arch"
$out = "dist\$name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
$plugin = "$out\obs-keycloak"
# "64bit" is what OBS calls this folder on both kinds of processors.
New-Item -ItemType Directory -Force "$plugin\bin\64bit", "$plugin\data\locale" | Out-Null
Copy-Item "target\$target\release\obs_keycloak.dll" "$plugin\bin\64bit\obs-keycloak.dll"
Copy-Item "target\$target\release\keycloak-hook.exe" $out
Copy-Item crates\keycloak-obs\data\locale\*.ini "$plugin\data\locale"
Copy-Item LICENSE, THIRD-PARTY-NOTICES.txt "$plugin\data"
Copy-Item LICENSE, THIRD-PARTY-NOTICES.txt, README.md $out

# Both files are really for this processor: the header of a program says so.
$want = @{ x64 = 0x8664; arm64 = 0xAA64 }[$Arch]
foreach ($file in "$plugin\bin\64bit\obs-keycloak.dll", "$out\keycloak-hook.exe") {
    $bytes = [System.IO.File]::ReadAllBytes((Resolve-Path $file))
    $is = [System.BitConverter]::ToUInt16($bytes, [System.BitConverter]::ToInt32($bytes, 0x3c) + 4)
    if ($is -ne $want) { throw ('{0} is for another processor: {1:x}' -f $file, $is) }
}

$zip = "dist\obs-keycloak-$version-$name.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path "$out\*" -DestinationPath $zip
Write-Output $zip

if ($Install) {
    $place = Join-Path $env:ProgramData 'obs-studio\plugins'
    New-Item -ItemType Directory -Force $place | Out-Null
    Copy-Item -Recurse -Force $plugin $place
    Write-Output "installed in $place. Restart OBS, and start $out\keycloak-hook.exe."
}
