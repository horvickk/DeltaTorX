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

# Use pinned snapshots of the mobile presets. No rule-set network requests
# are made at tunnel startup. Only rule sets referenced by the profile load.
$rules = "$PWD/vendor/rules"
New-Item -ItemType Directory -Force $rules | Out-Null
function Get-Rules([string]$Repo,[string]$Commit,[string]$LicenseCommit,[string[]]$Names) {
    $source = "$cache/$Repo"
    if (!(Test-Path "$source/.git")) { git init -q $source }
    foreach ($ref in @($Commit,$LicenseCommit)) {
        git -C $source fetch --quiet --depth=1 --no-tags "https://github.com/SagerNet/$Repo.git" $ref
        if ($LASTEXITCODE) { throw "Cannot get rules from $Repo" }
    }
    git -C $source archive -o "$cache/$Repo.tar" $Commit -- @Names
    if ($LASTEXITCODE) { throw "Cannot archive $Repo" }
    tar.exe -xf "$cache/$Repo.tar" -C $rules
    if ($LASTEXITCODE) { throw "Cannot unpack $Repo" }
    git -C $source show "${LicenseCommit}:LICENSE" | Set-Content "vendor/docs/$Repo-license.txt" -Encoding utf8
    if ($LASTEXITCODE) { throw "Missing $Repo license" }
}
Get-Rules 'sing-geoip' 'c948ee42f8a031c96bda72b172dc97a9906083d5' 'ecd02c178af5efbac38d427a8d178f940327de1f' @('geoip-*.srs')
Get-Rules 'sing-geosite' 'e3b748b84f88df0a1b0fd793722aa91a12bf13bf' 'dd64ae0ebf2ee69166c0510042b3e96c085f27df' @('geosite-*.srs')

$env:GOBIN = "$PWD/vendor"
go install -trimpath -ldflags="-s -w" www.bamsoftware.com/git/dnstt.git/dnstt-client@v1.20260501.0
if ($LASTEXITCODE) { throw 'Cannot build pinned dnstt-client' }
go version -m vendor/dnstt-client.exe | Set-Content vendor/docs/dnstt-dependencies.txt
'www.bamsoftware.com/git/dnstt.git v1.20260501.0, CC0-1.0, https://www.bamsoftware.com/software/dnstt/' | Add-Content vendor/docs/dnstt-dependencies.txt

# Unprivileged SSTP transport. No system VPN profile or second adapter.
Push-Location gate
try {
    go mod download
    if ($LASTEXITCODE) { throw 'Cannot download pinned SSTP modules' }
    python prepare.py
    if ($LASTEXITCODE) { throw 'Cannot adapt the SSTP I/O' }
    go test -mod=vendor -timeout 60s -v . github.com/xen0bit/veepin/internal/ppp
    if ($LASTEXITCODE) { throw 'SSTP loopback test failed' }
    go build -mod=vendor -trimpath -ldflags="-s -w" -o ../vendor/gate.exe .
    if ($LASTEXITCODE) { throw 'Cannot build gate.exe' }
    Copy-Item build/gate-licenses.txt ../vendor/docs/
    go version -m ../vendor/gate.exe | Set-Content ../vendor/docs/gate-dependencies.txt
} finally {
    Pop-Location
}
