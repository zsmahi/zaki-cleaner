#Requires -Version 7
<#
Assemble le ZIP de la préversion à partir des programmes déjà construits, l'extrait dans
-Output\essai et y contrôle les programmes. N'écrit que dans -Output, un dossier nouveau.
#>
param(
    [Parameter(Mandatory)] [string] $Output,
    [string] $Built = (Join-Path $PSScriptRoot '../../target/release')
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Resolve-Path (Join-Path $PSScriptRoot '../..')
$version = [regex]::Match((Get-Content (Join-Path $root 'Cargo.toml') -Raw), '(?m)^version = "(.+)"').Groups[1].Value
$guide = Get-Content (Join-Path $root 'docs/testeur.txt') -Raw -Encoding utf8
if (-not $guide.StartsWith("ZAKI CLEANER $version,")) { throw "Le guide ne parle pas de la version $version." }

$Output = (New-Item -ItemType Directory -Path $Output).FullName # échoue s'il existe
$content = (New-Item -ItemType Directory -Path (Join-Path $Output 'contenu')).FullName
Copy-Item (Join-Path $Built 'zaki.exe'), (Join-Path $Built 'zaki-desktop.exe') $content
[System.IO.File]::WriteAllText("$content\LISEZ-MOI.txt", $guide.ReplaceLineEndings("`r`n"))
Copy-Item (Join-Path $root 'LICENSE') "$content\LICENSE.txt"
& "$PSScriptRoot/licenses.ps1" -Output "$content\LICENCES-TIERS.txt"
Copy-Item (Join-Path (rustc --print sysroot) 'share/doc/rust/COPYRIGHT-library.html') "$content\LICENCES-RUST.html"

$zip = Join-Path $Output "zaki-cleaner-$version-preversion.zip"
Compress-Archive -Path "$content\*" -DestinationPath $zip
$tried = Join-Path $Output 'essai'
Expand-Archive -LiteralPath $zip -DestinationPath $tried
$expected = 'LICENCES-RUST.html', 'LICENCES-TIERS.txt', 'LICENSE.txt', 'LISEZ-MOI.txt', 'zaki-desktop.exe', 'zaki.exe'
$found = @(Get-ChildItem $tried -Recurse | Sort-Object Name | ForEach-Object Name)
if (Compare-Object $expected $found) { throw "Contenu du ZIP inattendu : $($found -join ', ')." }
& "$PSScriptRoot/check-programs.ps1" -Folder $tried -Version $version

$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
Write-Host "$(Split-Path $zip -Leaf) : SHA-256 $hash"
if ($env:GITHUB_OUTPUT) { "zip=$zip", "tried=$tried", "hash=$hash" | Add-Content $env:GITHUB_OUTPUT }
