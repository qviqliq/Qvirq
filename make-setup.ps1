# Собирает Qvirq и установщик: <профиль пользователя>\strizh-build\Qvirq-Setup.exe
$ErrorActionPreference = 'Stop'
$out = Join-Path $env:USERPROFILE 'strizh-build'
$env:CARGO_TARGET_DIR = $out
# Замена пути убирает имя пользователя из готовых файлов. Разделитель 0x1f терпит пробелы в пути.
$env:CARGO_ENCODED_RUSTFLAGS = ('-C', 'target-feature=+crt-static', '--remap-path-prefix', "$env:USERPROFILE=~") -join [char]0x1f
Set-Location $PSScriptRoot
cargo build --release
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$env:QVIRQ_EXE = "$out\release\qvirq.exe"
Set-Location "$PSScriptRoot\installer"
cargo build --release
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Copy-Item "$out\release\qvirq-setup.exe" "$out\Qvirq-Setup.exe" -Force
Write-Host "Готово: $out\Qvirq-Setup.exe"
