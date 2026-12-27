# Builds the plugin and the keyboard helper for 64-bit Windows and packs them:
#
#   scripts\package-windows.ps1            into dist\
#   scripts\package-windows.ps1 -Install   and puts the plugin where OBS finds it
param([switch]$Install)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
$target = 'x86_64-pc-windows-msvc'
# The runtime of Visual C++ goes into the files: nobody has to install it.
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --release --locked --package keycloak-obs --package keycloak-hook --target $target
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$name = 'windows-x64'
$out = "dist\$name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
$plugin = "$out\obs-keycloak"
New-Item -ItemType Directory -Force "$plugin\bin\64bit", "$plugin\data\locale" | Out-Null
Copy-Item "target\$target\release\obs_keycloak.dll" "$plugin\bin\64bit\obs-keycloak.dll"
Copy-Item "target\$target\release\keycloak-hook.exe" $out
Copy-Item crates\keycloak-obs\data\locale\*.ini "$plugin\data\locale"
Copy-Item LICENSE, THIRD-PARTY-NOTICES.txt "$plugin\data"
Copy-Item LICENSE, THIRD-PARTY-NOTICES.txt, README.md $out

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
