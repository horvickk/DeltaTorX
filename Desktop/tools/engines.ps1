$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot/.."
$cache = "$PWD/cache"
New-Item -ItemType Directory -Force $cache | Out-Null
function Get-CheckedFile([string]$Url, [string]$Digest, [string]$FileName) {
    $file = "$cache/$FileName"
    if (!(Test-Path $file) -or (Get-FileHash $file -Algorithm SHA256).Hash -ne $Digest) {
        curl.exe --fail --location --retry 3 --silent --show-error --output $file $Url
        if ($LASTEXITCODE -ne 0) { throw "Failed to fetch $FileName" }
    }
    if ((Get-FileHash $file -Algorithm SHA256).Hash -ne $Digest) { throw "Wrong SHA-256 for $FileName" }
    Write-Host "Verified $FileName"
}
$tor = 'tor-expert-bundle-windows-x86_64-16.0.4.tar.gz'
try {
    Get-CheckedFile "https://dist.torproject.org/torbrowser/16.0.4/$tor" 'a604c095282582fb7a466a47c945715f0ea148cbe8bbfe71a070970c702dbbd9' $tor
} catch {
    Get-CheckedFile "https://archive.torproject.org/tor-package-archive/torbrowser/16.0.4/$tor" 'a604c095282582fb7a466a47c945715f0ea148cbe8bbfe71a070970c702dbbd9' $tor
}
$router = 'sing-box-1.14.11-windows-amd64.zip'
Get-CheckedFile "https://github.com/SagerNet/sing-box/releases/download/v1.14.11/$router" '8cccfc8e6c8f1fe5c52095f62140b86c0b507a94b94010db4281b7dec7c27405' $router
New-Item -ItemType Directory -Force vendor | Out-Null
tar.exe -xf "$cache/$tor" -C vendor
if ($LASTEXITCODE) { throw "Tor extraction failed" }
tar.exe -xf "$cache/$router" -C vendor --strip-components 1
if ($LASTEXITCODE) { throw "sing-box extraction failed" }
Get-ChildItem vendor -Recurse -File | ForEach-Object { Write-Host "Installed $($_.FullName.Substring($PWD.Path.Length))" }
