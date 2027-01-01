# KeyCloak for OBS Studio: installs the plugin from this folder, which is an unpacked .zip of a release, or removes it.
# Most people want the installer instead: obs-keycloak-...-windows-setup.exe.
#
#   install.cmd                                double-click: for the OBS Studio that is installed on this computer
#   install.cmd D:\obs                         into an OBS Studio that lives in a folder of its own (portable mode);
#                                              dragging that folder onto install.cmd does the same
#   uninstall.cmd                              removes it again; with a folder, from there
#   install-portable.ps1 [-ObsFolder D:\obs] [-Uninstall]    what those two run
#
# Nothing is installed but the plugin, its helper and its texts, and nothing is written to the registry.
#
# This file holds Korean text, so it begins with the mark that says it is UTF-8: Windows PowerShell needs that.
param([Parameter(Position = 0)][string]$ObsFolder, [switch]$Uninstall)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$korean = (Get-UICulture).Name -like 'ko*'

function Say([string]$english, [string]$korean_) {
    if ($korean) { Write-Host $korean_ } else { Write-Host $english }
}

function Stop-WithMessage([string]$english, [string]$korean_) {
    Say $english $korean_
    exit 1
}

# For which processor a program is made: 0x8664 for Intel and AMD, 0xAA64 for ARM. 0 if the file cannot be read.
function Get-Machine([string]$file) {
    try {
        $stream = [System.IO.File]::Open($file, 'Open', 'Read', 'ReadWrite')
        try {
            $reader = New-Object System.IO.BinaryReader $stream
            $stream.Position = 0x3c
            $stream.Position = $reader.ReadInt32() + 4
            return [int]$reader.ReadUInt16()
        } finally {
            $stream.Dispose()
        }
    } catch {
        return 0
    }
}

# Where the OBS Studio that was installed on this computer is, if its installer wrote that down.
function Find-Obs {
    foreach ($key in 'HKLM:\SOFTWARE\OBS Studio', 'HKLM:\SOFTWARE\WOW6432Node\OBS Studio') {
        $folder = (Get-ItemProperty -Path $key -ErrorAction SilentlyContinue).'(default)'
        if ($folder -and (Test-Path (Join-Path $folder 'bin\64bit\obs64.exe'))) { return $folder }
    }
    return $null
}

# Ends the helper, so that its file can be replaced. The keyboard helper of versions before 1.0 is no longer used.
function Stop-Helpers([string]$helper) {
    if (Test-Path $helper) {
        try { & $helper --stop | Out-Null } catch { }
    }
    Get-Process -Name keycloak-sentinel, keycloak-hook -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
}

if ($ObsFolder) {
    if (-not (Test-Path (Join-Path $ObsFolder 'bin\64bit\obs64.exe'))) {
        Stop-WithMessage "There is no OBS Studio in $ObsFolder (no bin\64bit\obs64.exe)." `
            "$ObsFolder 에 OBS Studio가 없습니다 (bin\64bit\obs64.exe 없음)."
    }
    $obs = (Resolve-Path $ObsFolder).Path
    # An OBS Studio in a folder of its own only looks into that folder.
    $binTo = Join-Path $obs 'obs-plugins\64bit'
    $dataTo = Join-Path $obs 'data\obs-plugins\obs-keycloak'
    $remove = @((Join-Path $binTo 'obs-keycloak.dll'), (Join-Path $binTo 'keycloak-sentinel.exe'), $dataTo)
} else {
    $obs = Find-Obs
    $root = Join-Path $env:ProgramData 'obs-studio\plugins\obs-keycloak'
    $binTo = Join-Path $root 'bin\64bit'
    $dataTo = Join-Path $root 'data'
    $remove = @($root)
}
$helper = Join-Path $binTo 'keycloak-sentinel.exe'
# Left by the installer, which also wrote down for Windows what it installed: what it has put there is its to change.
$uninstaller = if ($ObsFolder) { $null } else { Join-Path $root 'unins000.exe' }

if ($Uninstall) {
    if ($uninstaller -and (Test-Path $uninstaller)) {
        Say 'KeyCloak was installed by its installer, which removes it now.' 'KeyCloak은 설치 프로그램으로 설치되었습니다. 설치 프로그램이 지금 제거합니다.'
        Start-Process -Wait $uninstaller
        exit 0
    }
    Stop-Helpers $helper
    try {
        foreach ($path in $remove) {
            if (Test-Path $path) { Remove-Item -Recurse -Force $path }
        }
    } catch {
        Stop-WithMessage "Could not remove $path. Close OBS Studio, and if that is not it, run this as administrator." `
            "$path 을(를) 지우지 못했습니다. OBS Studio를 닫고, 그래도 안 되면 관리자 권한으로 실행하세요."
    }
    Say 'KeyCloak is removed. Restart OBS Studio if it is open.' 'KeyCloak을 제거했습니다. OBS Studio가 열려 있으면 다시 시작하세요.'
    exit 0
}

if ($uninstaller -and (Test-Path $uninstaller)) {
    Stop-WithMessage 'KeyCloak was installed here by its installer. Update it with the new installer (obs-keycloak-...-windows-setup.exe), or remove it first with uninstall.cmd.' `
        'KeyCloak이 설치 프로그램으로 설치되어 있습니다. 새 설치 프로그램(obs-keycloak-...-windows-setup.exe)으로 업데이트하거나, 먼저 uninstall.cmd로 제거하세요.'
}
$from = Join-Path $here 'obs-keycloak'
$plugin = Join-Path $from 'bin\64bit\obs-keycloak.dll'
if (-not (Test-Path $plugin)) {
    Stop-WithMessage "The plugin is not beside this script: unpack the whole .zip first." `
        "이 스크립트 옆에 플러그인이 없습니다. 먼저 .zip 전체를 압축 해제하세요."
}
# The plugin has to be made for the same kind of processor as OBS itself.
$names = @{ 0x8664 = 'x64 (Intel/AMD)'; 0xAA64 = 'ARM64' }
$mine = Get-Machine $plugin
if ($obs) {
    $theirs = Get-Machine (Join-Path $obs 'bin\64bit\obs64.exe')
    if ($theirs -ne 0 -and $mine -ne $theirs) {
        Stop-WithMessage ("This package is for {0}, and your OBS Studio is made for {1}. Download the other .zip." -f $names[$mine], $names[$theirs]) `
            ("이 패키지는 {0}용인데, 설치된 OBS Studio는 {1}용입니다. 다른 .zip을 내려받으세요." -f $names[$mine], $names[$theirs])
    }
}

Stop-Helpers $helper
try {
    New-Item -ItemType Directory -Force $binTo, $dataTo | Out-Null
    Copy-Item -Force (Join-Path $from 'bin\64bit\obs-keycloak.dll'), (Join-Path $from 'bin\64bit\keycloak-sentinel.exe') $binTo
    if (Test-Path (Join-Path $dataTo 'locale')) { Remove-Item -Recurse -Force (Join-Path $dataTo 'locale') }
    Copy-Item -Recurse -Force (Join-Path $from 'data\*') $dataTo
    # Windows marks files that came from the internet. These are wanted.
    Get-ChildItem -Recurse -File $binTo, $dataTo | Where-Object { $_.FullName -like '*keycloak*' } |
        Unblock-File -ErrorAction SilentlyContinue
} catch {
    Stop-WithMessage "Could not write to $binTo. Close OBS Studio, and if that is not it, right-click install.cmd and choose 'Run as administrator'." `
        "$binTo 에 쓸 수 없습니다. OBS Studio를 닫고, 그래도 안 되면 install.cmd를 마우스 오른쪽 버튼으로 눌러 '관리자 권한으로 실행'을 고르세요."
}
$said = $null
try { $said = & $helper --version } catch { }
if (-not $said) {
    Stop-WithMessage 'The helper does not run on this computer.' '이 컴퓨터에서 도우미가 실행되지 않습니다.'
}

Say "Installed in $binTo ($said)" "설치 위치: $binTo ($said)"
Say @'

Done. Now:
  1. Restart OBS Studio if it is open.
  2. In the Audio Mixer, click the three dots of your microphone and choose Filters.
  3. Click + and choose "KeyCloak (hide keystrokes)".
That is all: the preset "Balanced" protects you from then on.
'@ @'

설치가 끝났습니다. 이제:
  1. OBS Studio가 열려 있으면 다시 시작하세요.
  2. 오디오 믹서에서 마이크의 점 세 개(⋮)를 누르고 '필터'를 고르세요.
  3. + 를 누르고 'KeyCloak (키보드 소리 숨기기)'를 고르세요.
이게 전부입니다. 기본 프리셋 '균형'이 그때부터 보호합니다.
'@
