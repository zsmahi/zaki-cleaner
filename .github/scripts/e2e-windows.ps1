#Requires -Version 7
<#
Essai de bout en bout : le vrai binaire `zaki`, sur le vrai dossier temporaire
d'un runner GitHub jetable. Seule exception à la règle « aucun test sur le vrai
système » (CLAUDE.md) : il refuse de tourner ailleurs. Ce n'est pas un test
`cargo` ; rien ne le lance en local.

Étapes : témoins antidatés dans %TEMP%, relevés, `zaki scan`, `oui | zaki clean`,
`zaki quarantine`, `zaki restore`, comparaison aux relevés, puis `non | zaki clean`
sur un nouveau témoin.
#>
param(
    [Parameter(Mandatory)]
    [string] $Zaki
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    [Console]::Error.WriteLine(
        'Refusé : ce script ne tourne que sur un runner GitHub jetable ' +
        '(GITHUB_ACTIONS=true et RUNNER_ENVIRONMENT=github-hosted).')
    exit 1
}

# `zaki` écrit en UTF-8 ; la réponse lui est envoyée en UTF-8.
$utf8 = [System.Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = $utf8
$OutputEncoding = $utf8
$Zaki = (Resolve-Path $Zaki).Path

function Test-Expectation([bool] $Condition, [string] $Message) {
    if (-not $Condition) { throw "ÉCHEC : $Message" }
    Write-Host "ok : $Message"
}

# Lance `zaki` (avec une réponse sur l'entrée standard si elle est donnée) et
# rend son code et sa sortie, affichés dans le journal de la CI.
function Invoke-Zaki([string[]] $Arguments, [string] $Answer) {
    if ($PSBoundParameters.ContainsKey('Answer')) {
        $lines = $Answer | & $Zaki @Arguments
    } else {
        $lines = & $Zaki @Arguments
    }
    $code = $LASTEXITCODE
    $text = ($lines | ForEach-Object { "$_" }) -join "`n"
    Write-Host "> zaki $($Arguments -join ' ') : code $code"
    Write-Host $text
    [pscustomobject]@{ Code = $code; Text = $text }
}

# Empreinte, taille et dates d'un fichier.
function Get-Witness([string] $Path) {
    $item = Get-Item -LiteralPath $Path
    [pscustomobject]@{
        Hash     = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
        Length   = $item.Length
        Created  = $item.CreationTimeUtc
        Modified = $item.LastWriteTimeUtc
    }
}

# Crée les fichiers témoins sous un nouveau dossier de %TEMP%, antidatés de
# 30 jours (création et modification) : la règle demande 7 jours.
function New-WitnessTree([string[]] $Names) {
    $name = 'zaki-e2e-' + [guid]::NewGuid().ToString('N')
    $dir = Join-Path $env:TEMP $name
    $old = (Get-Date).AddDays(-30)
    $index = 0
    foreach ($relative in $Names) {
        $path = Join-Path $dir $relative
        New-Item -ItemType Directory -Force -Path (Split-Path $path) | Out-Null
        $index += 1
        [System.IO.File]::WriteAllText($path, ("témoin $index " * (10 * $index)), $utf8)
        $item = Get-Item -LiteralPath $path
        $item.CreationTime = $old
        $item.LastWriteTime = $old
    }
    [pscustomobject]@{ Name = $name; Dir = $dir }
}

$accented = "$([char]0x00E9)t$([char]0x00E9).tmp"
$names = @('a.tmp', $accented, 'sous-dossier\b.tmp')

# 1. Témoins.
$tree = New-WitnessTree $names
Write-Host "Témoins : $($tree.Dir)"

# 2. Relevés.
$before = @{}
foreach ($relative in $names) {
    $before[$relative] = Get-Witness (Join-Path $tree.Dir $relative)
}

# 3. Le scan liste les témoins. %TEMP% peut être un nom court : on compare la fin
# des chemins, à partir du dossier témoin.
$scan = Invoke-Zaki @('scan', '--json')
Test-Expectation ($scan.Code -eq 0) 'zaki scan sort en code 0'
$found = @(($scan.Text | ConvertFrom-Json).findings | ForEach-Object { $_.path })
foreach ($relative in $names) {
    $suffix = "\$($tree.Name)\$relative"
    $listed = @($found | Where-Object { $_.EndsWith($suffix, [StringComparison]::Ordinal) })
    Test-Expectation ($listed.Count -eq 1) "le scan liste $relative"
}

# 4. Nettoyage approuvé : les témoins quittent leur place pour la quarantaine.
$clean = Invoke-Zaki @('clean') 'oui'
Test-Expectation ($clean.Code -eq 0) 'oui | zaki clean sort en code 0'
foreach ($relative in $names) {
    Test-Expectation (-not (Test-Path -LiteralPath (Join-Path $tree.Dir $relative))) "$relative a quitté sa place"
}
Test-Expectation ($clean.Text -match "Espace libéré : 0 octet\.") 'le rapport dit que rien n''est libéré'
Test-Expectation ($clean.Text -match "(?m)^Dossier de l'exécution : (.+)$") 'le rapport donne le dossier de l''exécution'
$folder = $Matches[1].Trim()
$inQuarantine = @(Get-ChildItem -LiteralPath (Join-Path $folder 'files') -File |
    ForEach-Object { (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash })
foreach ($relative in $names) {
    Test-Expectation ($inQuarantine -contains $before[$relative].Hash) "$relative est en quarantaine"
}

# 5. La quarantaine liste l'exécution.
$listing = Invoke-Zaki @('quarantine')
Test-Expectation ($listing.Code -eq 0) 'zaki quarantine sort en code 0'
$executions = @([regex]::Matches($listing.Text, '(?m)^Exécution (\d+) :') | ForEach-Object { $_.Groups[1].Value })
$execution = Split-Path $folder -Leaf
Test-Expectation ($executions -contains $execution) "zaki quarantine liste l'exécution $execution"

# 6. Restauration, sans confirmation.
$restore = Invoke-Zaki @('restore', $execution)
Test-Expectation ($restore.Code -eq 0) "zaki restore $execution sort en code 0"

# 7. Chaque témoin est revenu, identique : empreinte, taille et dates.
foreach ($relative in $names) {
    $after = Get-Witness (Join-Path $tree.Dir $relative)
    foreach ($field in 'Hash', 'Length', 'Created', 'Modified') {
        Test-Expectation ($after.$field -eq $before[$relative].$field) "$relative : $field identique"
    }
}

# 8. Réponse « non » : abandon, code 4, rien n'est touché.
$refused = New-WitnessTree @('c.tmp')
$path = Join-Path $refused.Dir 'c.tmp'
$witness = Get-Witness $path
$abandon = Invoke-Zaki @('clean') 'non'
Test-Expectation ($abandon.Code -eq 4) 'non | zaki clean sort en code 4'
$after = Get-Witness $path
foreach ($field in 'Hash', 'Length', 'Created', 'Modified') {
    Test-Expectation ($after.$field -eq $witness.$field) "c.tmp : $field identique après l'abandon"
}
$again = Invoke-Zaki @('quarantine')
$count = @([regex]::Matches($again.Text, '(?m)^Exécution (\d+) :')).Count
Test-Expectation ($count -eq $executions.Count) 'aucune exécution créée par l''abandon'

Write-Host 'Essai de bout en bout réussi.'
