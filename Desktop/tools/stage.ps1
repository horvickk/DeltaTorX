$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
$dest = "$PWD/dist/DeltaTorX"
if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
New-Item -ItemType Directory -Force "$dest/engines/bridges" | Out-Null
Copy-Item target/release/deltatorx.exe "$dest/DeltaTorX.exe"
Copy-Item vendor/* "$dest/engines/" -Recurse -Force
Remove-Item "$dest/engines/tor/tor-gencert.exe","$dest/engines/tor/pluggable_transports/conjure-client.exe" -ErrorAction SilentlyContinue
Copy-Item "../Android/app/src/main/assets/bridges/*.txt" "$dest/engines/bridges/"
Copy-Item ../LICENSE "$dest/LICENSE.txt"
