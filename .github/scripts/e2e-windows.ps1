#Requires -Version 7
<#
Essai de bout en bout : le vrai binaire `zaki`, sur le vrai dossier temporaire
d'un runner GitHub jetable. Seule exception à la règle « aucun test sur le vrai
système » (CLAUDE.md) : il refuse de tourner ailleurs. Ce n'est pas un test
`cargo` ; rien ne le lance en local.

Étapes : témoins antidatés dans %TEMP%, relevés, `zaki scan`, `oui | zaki clean temp.user`,
`zaki quarantine`, `zaki restore`, comparaison aux relevés, puis `non | zaki clean temp.user`
sur un nouveau témoin. Ensuite la purge : nouveaux témoins mis en quarantaine, abandon,
un élément, puis le reste ; et `files` remplacé par une jonction vers un dossier témoin
hors de %TEMP%, qui ne doit jamais changer.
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
$clean = Invoke-Zaki @('clean', 'temp.user') 'oui'
Test-Expectation ($clean.Code -eq 0) 'oui | zaki clean sort en code 0'
foreach ($relative in $names) {
    Test-Expectation (-not (Test-Path -LiteralPath (Join-Path $tree.Dir $relative))) "$relative a quitté sa place"
}
Test-Expectation ($clean.Text -match "Espace libéré : 0 octet ") 'le rapport dit que rien n''est libéré'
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
$abandon = Invoke-Zaki @('clean', 'temp.user') 'non'
Test-Expectation ($abandon.Code -eq 4) 'non | zaki clean sort en code 4'
$after = Get-Witness $path
foreach ($field in 'Hash', 'Length', 'Created', 'Modified') {
    Test-Expectation ($after.$field -eq $witness.$field) "c.tmp : $field identique après l'abandon"
}
$again = Invoke-Zaki @('quarantine')
$count = @([regex]::Matches($again.Text, '(?m)^Exécution (\d+) :')).Count
Test-Expectation ($count -eq $executions.Count) 'aucune exécution créée par l''abandon'

# 9. Purge. Un dossier témoin hors de %TEMP%, aux mêmes numéros que les éléments : il
# doit être identique du début à la fin.
$outside = Join-Path $env:USERPROFILE ('zaki-temoin-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $outside | Out-Null
foreach ($n in 0..9) {
    [System.IO.File]::WriteAllText((Join-Path $outside "$n"), "dehors $n", $utf8)
}
function Get-Tree([string] $Dir) {
    (@(Get-ChildItem -LiteralPath $Dir -Force | Sort-Object Name | ForEach-Object {
        $hash = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash
        "$($_.Name) $($_.Length) $($_.LastWriteTimeUtc.Ticks) $hash"
    }) -join "`n")
}
$outsideBefore = Get-Tree $outside
Test-Expectation ($outsideBefore.Split("`n").Count -eq 10) 'le dossier témoin a 10 fichiers'

# Met de nouveaux témoins en quarantaine ; rend le numéro et le dossier de l'exécution.
function New-Quarantined([string[]] $Names) {
    $tree = New-WitnessTree $Names
    $hashes = @{}
    foreach ($name in $Names) { $hashes[$name] = Get-Witness (Join-Path $tree.Dir $name) }
    $clean = Invoke-Zaki @('clean', 'temp.user') 'oui'
    Test-Expectation ($clean.Code -eq 0) 'oui | zaki clean sort en code 0'
    Test-Expectation ($clean.Text -match "(?m)^Dossier de l'exécution : (.+)$") 'dossier de l''exécution donné'
    $folder = $Matches[1].Trim()
    $number = Split-Path $folder -Leaf
    $listing = Invoke-Zaki @('quarantine')
    Test-Expectation ($listing.Text -match "(?m)^Exécution $number : moins d'un jour en quarantaine, place sur le disque \d") "l'exécution $number a une durée et une taille occupée"
    Test-Expectation ($listing.Text -match '(?m)^Total : place sur le disque \d') 'la quarantaine donne un total'
    # Numéro de chaque témoin, lu dans la liste complète de son exécution.
    $listing = Invoke-Zaki @('quarantine', $number)
    Test-Expectation ($listing.Code -eq 0) "zaki quarantine $number sort en code 0"
    $items = @{}
    foreach ($name in $Names) {
        $origin = [regex]::Escape("\$($tree.Name)\$name")
        Test-Expectation ($listing.Text -match "(?m)^  (\d+)  \S.*$origin  taille ") "$name est listé"
        $items[$name] = $Matches[1]
    }
    [pscustomobject]@{
        Number = $number; Folder = $folder; Files = Join-Path $folder 'files'
        Dir = $tree.Dir; Items = $items; Hashes = $hashes
    }
}

$names = @('un.tmp', 'deux.tmp', 'trois.tmp')
$run = New-Quarantined $names
$filesBefore = Get-Tree $run.Files

# 9a. Toute autre réponse que « purger » : code 4, rien ne manque.
foreach ($answer in 'oui', 'non') {
    $purge = Invoke-Zaki @('purge', $run.Number) $answer
    Test-Expectation ($purge.Code -eq 4) "$answer | zaki purge sort en code 4"
    Test-Expectation ((Get-Tree $run.Files) -ceq $filesBefore) "rien n'a changé dans files après « $answer »"
}

# 9b. Un élément nommé : lui seul disparaît.
$purge = Invoke-Zaki @('purge', $run.Number, $run.Items['un.tmp']) 'purger'
Test-Expectation ($purge.Code -eq 0) 'purger | zaki purge d''un élément sort en code 0'
Test-Expectation ($purge.Text -match 'Espace libéré : environ .+ de place sur le disque') 'l''espace libéré est annoncé'
$expected = @($filesBefore.Split("`n") | Where-Object { -not $_.StartsWith("$($run.Items['un.tmp']) ") }) -join "`n"
Test-Expectation ($expected.Split("`n").Count -ge 2) 'il reste au moins deux éléments à comparer'
Test-Expectation ((Get-Tree $run.Files) -ceq $expected) 'lui seul a disparu, les autres sont identiques'

# 9c. Le purgé ne se restaure plus ; un autre revient, identique.
$restore = Invoke-Zaki @('restore', $run.Number, $run.Items['un.tmp'])
Test-Expectation ($restore.Code -eq 3) 'restaurer le purgé sort en code 3'
Test-Expectation (-not (Test-Path -LiteralPath (Join-Path $run.Dir 'un.tmp'))) 'le purgé n''est pas revenu'
$restore = Invoke-Zaki @('restore', $run.Number, $run.Items['deux.tmp'])
Test-Expectation ($restore.Code -eq 0) 'restaurer un non purgé sort en code 0'
$after = Get-Witness (Join-Path $run.Dir 'deux.tmp')
foreach ($field in 'Hash', 'Length', 'Created', 'Modified') {
    Test-Expectation ($after.$field -eq $run.Hashes['deux.tmp'].$field) "deux.tmp : $field identique"
}

# 9d. Le reste de l'exécution.
$purge = Invoke-Zaki @('purge', $run.Number) 'purger'
Test-Expectation ($purge.Code -eq 0) 'purger | zaki purge du reste sort en code 0'
Test-Expectation (@(Get-ChildItem -LiteralPath $run.Files -Force).Count -eq 0) 'files est vide'
Test-Expectation (Test-Path -LiteralPath (Join-Path $run.Folder 'journal')) 'le journal est toujours là'
Test-Expectation (Test-Path -LiteralPath (Join-Path $run.Dir 'deux.tmp')) 'le restauré est toujours là'

# 9e. `files` remplacé par une jonction vers le dossier témoin.
$run = New-Quarantined @('quatre.tmp')
$kept = Join-Path $run.Folder 'files-de-cote'
Rename-Item -LiteralPath $run.Files -NewName 'files-de-cote'
New-Item -ItemType Junction -Path $run.Files -Target $outside | Out-Null
$keptBefore = Get-Tree $kept
$purge = Invoke-Zaki @('purge', $run.Number) 'purger'
Test-Expectation ($purge.Code -ne 0) "purge derrière une jonction refusée (code $($purge.Code))"
Test-Expectation ((Get-Tree $kept) -ceq $keptBefore) 'les vrais fichiers sont intacts'

# 9f. Le dossier témoin n'a jamais changé.
Test-Expectation ((Get-Tree $outside) -ceq $outsideBefore) 'le dossier témoin est identique du début à la fin'

Write-Host 'Essai de bout en bout réussi.'
# Le dernier `zaki` sort en code 1, attendu : ce n'est pas le code de l'essai.
exit 0
