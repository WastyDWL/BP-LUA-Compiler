$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
$env:RUSTFLAGS='-C target-feature=+crt-static'
cargo build --locked --offline --release --target i686-pc-windows-msvc --target-dir target-portable --bins
if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
Write-Output 'Binaries: target-portable/i686-pc-windows-msvc/release/'
