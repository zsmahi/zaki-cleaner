#Requires -Version 7
<#
Écrit les licences de tout ce qui est lié dans les deux programmes Windows, d'après
`cargo metadata`. Échoue si un paquet n'a ni licence ni texte connus.
#>
param([Parameter(Mandatory)] [string] $Output)
$ErrorActionPreference = 'Stop'
$Output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
Set-StrictMode -Version Latest
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$root = Resolve-Path (Join-Path $PSScriptRoot '../..')
$kept = Join-Path $root 'docs/licences'

# Paquets publiés sans leur texte : le nôtre, pris dans leur dépôt.
$ours = @{
    'selectors'            = @('MPL-2.0.txt')
    'webview2-com'         = @('webview2-rs.txt')
    'webview2-com-macros'  = @('webview2-rs.txt')
    'webview2-com-sys'     = @('webview2-rs.txt', 'microsoft-webview2.txt') # contient le chargeur de Microsoft
}

$json = cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc --manifest-path (Join-Path $root 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata a échoué.' }
$metadata = $json | ConvertFrom-Json -AsHashtable
$packages = @{}; foreach ($package in $metadata.packages) { $packages[$package.id] = $package }
$nodes = @{}; foreach ($node in $metadata.resolve.nodes) { $nodes[$node.id] = $node }

# Dépendances normales seulement. Celles qui ne servent qu'à compiler peuvent y être : en
# citer trop ne nuit pas.
$linked = [System.Collections.Generic.HashSet[string]]::new()
$todo = [System.Collections.Generic.Stack[string]]::new()
foreach ($package in $metadata.packages) {
    if (-not $package.source -and $package.name -in 'zaki-cli', 'zaki-desktop') { $todo.Push($package.id) }
}
while ($todo.Count) {
    $id = $todo.Pop()
    if (-not $linked.Add($id)) { continue }
    foreach ($dependency in $nodes[$id].deps) {
        if ($dependency.dep_kinds | Where-Object { $null -eq $_.kind }) { $todo.Push($dependency.pkg) }
    }
}
$third = $linked | ForEach-Object { $packages[$_] } | Where-Object source | Sort-Object { $_.name }, { $_.version }

$texts = [ordered]@{} # texte -> paquets
$list = foreach ($package in $third) {
    $name = "$($package.name) $($package.version)"
    if (-not $package.license) { throw "$name : licence inconnue." }
    $folder = Split-Path $package.manifest_path
    # Sous-dossiers compris : regex-syntax y garde la licence de ses tables Unicode.
    $files = @(Get-ChildItem -LiteralPath $folder -File -Recurse |
            Where-Object { $_.Name -match '^(licen[sc]e|copying|copyright|unlicense|notice)' -and $_.Extension -ne '.rs' } |
            Sort-Object FullName)
    if ($ours.ContainsKey($package.name)) {
        $files += $ours[$package.name] | ForEach-Object { Get-Item -LiteralPath (Join-Path $kept $_) }
    }
    if (-not $files) { throw "$name : aucun texte de licence. Le prendre dans son dépôt, puis l'ajouter à docs/licences." }
    foreach ($file in $files) {
        $text = (Get-Content -LiteralPath $file.FullName -Raw -Encoding utf8).ReplaceLineEndings("`n").Trim()
        if (-not $texts.Contains($text)) { $texts[$text] = [System.Collections.Generic.List[string]]::new() }
        if (-not $texts[$text].Contains($name)) { $texts[$text].Add($name) }
    }
    "$name`n  Licence : $($package.license)`n  Code source : https://crates.io/crates/$($package.name)/$($package.version)"
}
$mpl = $third | Where-Object license -Match 'MPL' | ForEach-Object { "$($_.name) $($_.version)" }

$line = '=' * 78
$parts = @(
    "ZAKI CLEANER : LICENCES DES LOGICIELS TIERS`n"
    "Zaki Cleaner est sous licence Apache 2.0 (LICENSE.txt). Il contient les $(@($third).Count) paquets`nci-dessous. La bibliothèque standard de Rust a son propre fichier, LICENCES-RUST.html.`n"
    "Paquets sous Mozilla Public License 2.0 : $($mpl -join ', ').`nIls ne sont pas modifiés. Leur code source est disponible sous cette licence, aux`nadresses « Code source » ci-dessous.`n"
    ($list -join "`n")
    foreach ($text in $texts.Keys) { "$line`n$($texts[$text] -join ', ')`n$line`n`n$text" }
)
[System.IO.File]::WriteAllText($Output, (($parts -join "`n") + "`n").ReplaceLineEndings("`r`n"))
Write-Host "$(@($third).Count) paquets, $($texts.Count) textes, MPL : $($mpl -join ', ')."
