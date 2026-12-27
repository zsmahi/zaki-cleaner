#Requires -Version 7
<#
Vérifie les deux programmes à transmettre, sans les lancer : aucune bibliothèque Visual C++ à
installer, et des propriétés exactes. Lit seulement les fichiers de -Folder.
#>
param(
    [Parameter(Mandatory)] [string] $Folder,
    [Parameter(Mandatory)] [string] $Version
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
if (-not $dumpbin) { throw 'dumpbin est introuvable.' }

$wrong = foreach ($name in 'zaki.exe', 'zaki-desktop.exe') {
    $path = Join-Path $Folder $name
    $lines = & $dumpbin /NOLOGO /DEPENDENTS $path
    if ($LASTEXITCODE -ne 0) { throw "$name : imports illisibles." }
    $imports = @($lines | ForEach-Object Trim | Where-Object { $_ -match '^\S+\.dll$' })
    # Sans ce témoin, une lecture vide passerait pour « rien à installer ».
    if ($imports -notcontains 'kernel32.dll') { throw "$name : imports illisibles." }
    $imports | Where-Object { $_ -match '^(vcruntime|msvcp|msvcr|concrt|vcomp|mfc)' } |
        ForEach-Object { "$name demande $_" }
    $info = (Get-Item -LiteralPath $path).VersionInfo
    $expected = @{
        CompanyName = 'Zakaria Smahi'; ProductName = 'Zaki Cleaner'
        FileVersion = $Version; ProductVersion = $Version
    }
    foreach ($key in $expected.Keys) {
        if ($info.$key -ne $expected[$key]) { "$name, $key : « $($info.$key) » au lieu de « $($expected[$key]) »" }
    }
}
if ($wrong) { throw ($wrong -join "`n") }
Write-Host "zaki.exe et zaki-desktop.exe : aucune bibliothèque à installer, propriétés exactes ($Version)."
