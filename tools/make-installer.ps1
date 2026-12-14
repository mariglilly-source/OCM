# OCM 설치 관리자를 만든다: 배포용으로 빌드한 뒤 ocm-setup.exe 뒤에 OCM.exe와 ocm-cli.exe를 붙인다.
# 쓰는 법: powershell -File tools\make-installer.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
# 실행 파일에 이 PC의 사용자 폴더 경로가 남지 않게 한다.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$cargoHome=cargo" + [char]0x1f + "--remap-path-prefix=$root=ocm"
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw '빌드 실패' }
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
New-Item -ItemType Directory -Force dist | Out-Null
$out = Join-Path $root "dist\OCM-Setup-$version.exe"
$pack = Start-Process -FilePath "$root\target\release\ocm-setup.exe" -Wait -PassThru -ArgumentList @(
    '--pack', "`"$out`"",
    "OCM.exe=`"$root\target\release\ocm.exe`"",
    "ocm-cli.exe=`"$root\target\release\ocm-cli.exe`"",
    "LICENSE.txt=`"$root\LICENSE`"",
    "Pretendard-OFL.txt=`"$root\assets\fonts\OFL.txt`"",
    "README.md=`"$root\README.md`"",
    "README.ko.md=`"$root\README.ko.md`""
)
if ($pack.ExitCode -ne 0) { throw '설치 파일 묶기 실패' }
"{0}  ({1:N1} MB)" -f $out, ((Get-Item $out).Length / 1MB)
