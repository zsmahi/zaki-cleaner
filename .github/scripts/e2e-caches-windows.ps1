#Requires -Version 7
<#
Essai de bout en bout des quatre règles de cache, avec de faux fichiers, sur un runner
GitHub jetable (plan v0.2.2, tâche 9). Lancé par `e2e-windows.ps1` seulement. Refuse de tourner ailleurs.

Chaque cache reçoit des fichiers antidatés, et chaque dossier voisin un témoin qui doit
être identique du début à la fin. `clean` par règle, `liste`, restauration d'une plage,
purge d'une règle puis du reste, cache déplacé par sa variable, cache devenu une jonction.
#>
param(
    [Parameter(Mandatory)]
    [string] $Zaki
)

. (Join-Path $PSScriptRoot 'e2e-common.ps1')

$old = (Get-Date).AddDays(-30)
function New-OldFile([string] $Path, [string] $Content) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [System.IO.File]::WriteAllText($Path, $Content, $utf8)
    [System.IO.File]::SetCreationTime($Path, $old)
    [System.IO.File]::SetLastWriteTime($Path, $old)
}

Move-ExistingCaches
$env:npm_config_cache = $null
$env:PIP_CACHE_DIR = $null
$env:NUGET_HTTP_CACHE_PATH = $null

# 1. Voisins : anciens eux aussi, jamais pris.
$siblings = @(
    (Join-Path $env:LOCALAPPDATA 'npm-cache\_npx\zaki-e2e')
    (Join-Path $env:LOCALAPPDATA 'npm-cache\_logs\zaki-e2e')
    (Join-Path $env:LOCALAPPDATA 'NuGet\plugins-cache\zaki-e2e')
    (Join-Path $env:LOCALAPPDATA 'pip\Cache\wheels\zaki-e2e')
    (Join-Path $env:APPDATA 'Code\User\zaki-e2e')
)
foreach ($folder in $siblings) { New-OldFile (Join-Path $folder 'voisin.dat') "voisin de $folder" }
function Get-Siblings { (@($siblings | ForEach-Object { Get-DeepTree $_ }) -join "`n") }
$siblingsBefore = Get-Siblings
Test-Expectation ($siblingsBefore.Split("`n").Count -eq 5) 'cinq témoins voisins'

# 2. Faux caches.
foreach ($n in 0..59) {
    New-OldFile (Join-Path $Caches['npm.cache'] ('content\{0:d2}\{1:d3}.bin' -f ($n % 7), $n)) "npm $n"
}
foreach ($n in 0..4) { New-OldFile (Join-Path $Caches['pip.http'] "a\b\$n.body") "pip $n" }
foreach ($n in 0..2) {
    New-OldFile (Join-Path $Caches['nuget.http'] "source\$n.dat") "nuget $n"
    New-OldFile (Join-Path $Caches['vscode.vsix'] "extension-$n") "vsix $n"
}
$recent = Join-Path $Caches['npm.cache'] 'content\recent.bin'
[System.IO.File]::WriteAllText($recent, 'récent', $utf8)
$before = @{}
foreach ($rule in $Caches.Keys) { $before[$rule] = Get-DeepTree $Caches[$rule] }

# 3. « liste », puis « oui » : npm et pip dans une seule exécution, 65 fichiers.
$clean = Invoke-Zaki @('clean', 'npm.cache', 'pip.http') @('liste', '', 'oui')
Test-Expectation ($clean.Code -eq 0) 'liste puis oui : code 0'
Test-Expectation ([regex]::Matches($clean.Text, '(?m)^  npm\.cache  60 fichiers, ').Count -eq 2) 'le résumé de npm est montré avant et après la liste'
Test-Expectation ([regex]::Matches($clean.Text, '(?m)^  \S.*  taille .*\((npm\.cache|pip\.http)\)$').Count -eq 65) 'la liste montre les 65 fichiers'
$folder = Get-ExecutionFolder $clean.Text
$run = Split-Path $folder -Leaf
$files = Join-Path $folder 'files'
Test-Expectation (@(Get-Files $files).Count -eq 65) '65 fichiers en quarantaine'
$left = @(Get-Files $Caches['npm.cache'])
Test-Expectation ($left.Count -eq 1 -and $left[0].FullName -eq $recent) 'le fichier récent est resté, seul'
Test-Expectation (@(Get-Files $Caches['pip.http']).Count -eq 0) 'le cache de pip est vide'
foreach ($rule in 'nuget.http', 'vscode.vsix') {
    Test-Expectation ((Get-DeepTree $Caches[$rule]) -ceq $before[$rule]) "$rule, non nommée, est intacte"
}

# 4. Une plage revient, identique.
$listing = Invoke-Zaki @('quarantine', $run)
$origins = @{}
foreach ($match in [regex]::Matches($listing.Text, '(?m)^  (\d+)  (.+?)  taille ')) {
    $origins[[int] $match.Groups[1].Value] = $match.Groups[2].Value
}
Test-Expectation ($origins.Count -eq 65) 'zaki quarantine donne les 65 numéros'
$restore = Invoke-Zaki @('restore', $run, '10-19')
Test-Expectation ($restore.Code -eq 0) 'restore 10-19 : code 0'
Test-Expectation (@(Get-Files $files).Count -eq 55) 'dix fichiers de moins en quarantaine'
$lines = @($before['npm.cache'].Split("`n"))
$back = @((Get-DeepTree $Caches['npm.cache']).Split("`n") | Where-Object { -not $_.StartsWith("$recent ") })
Test-Expectation ($back.Count -eq 10) 'dix fichiers revenus'
foreach ($line in $back) { Test-Expectation ($lines -ccontains $line) "revenu identique : $($line.Split(' ')[0])" }
foreach ($n in 10..19) { Test-Expectation (Test-Path -LiteralPath $origins[$n]) "l'élément $n est à sa place" }

# 5. Une règle est purgée, elle seule ; puis le reste.
$purge = Invoke-Zaki @('purge', $run, 'pip.http') 'purger'
Test-Expectation ($purge.Code -eq 0) 'purge pip.http : code 0'
Test-Expectation (@(Get-Files $files).Count -eq 50) 'les 50 fichiers de npm sont toujours en quarantaine'
$contents = @(Get-Files $files | ForEach-Object { [System.IO.File]::ReadAllText($_.FullName) })
Test-Expectation (@($contents | Where-Object { $_ -notlike 'npm *' }).Count -eq 0) 'plus aucun fichier de pip'
$purge = Invoke-Zaki @('purge', $run) 'purger'
Test-Expectation ($purge.Code -eq 0) 'purge du reste : code 0'
Test-Expectation (@(Get-Files $files).Count -eq 0) 'plus rien en quarantaine'
$after = @((Get-DeepTree $Caches['npm.cache']).Split("`n") | Where-Object { -not $_.StartsWith("$recent ") })
Test-Expectation (($after -join "`n") -ceq ($back -join "`n")) 'les fichiers restaurés sont intacts'

# 6. NuGet et VS Code : pris puis rendus, identiques.
foreach ($rule in 'nuget.http', 'vscode.vsix') {
    $clean = Invoke-Zaki @('clean', $rule) 'oui'
    Test-Expectation ($clean.Code -eq 0) "clean $rule : code 0"
    Test-Expectation (@(Get-Files $Caches[$rule]).Count -eq 0) "$rule : le cache est vide"
    $restore = Invoke-Zaki @('restore', (Split-Path (Get-ExecutionFolder $clean.Text) -Leaf))
    Test-Expectation ($restore.Code -eq 0) "restore de $rule : code 0"
    Test-Expectation ((Get-DeepTree $Caches[$rule]) -ceq $before[$rule]) "$rule : revenu identique"
}

# 7. Cache déplacé par sa variable : ni l'ancien dossier ni le nouveau ne sont touchés.
$elsewhere = Join-Path $env:USERPROFILE ('zaki-ailleurs-' + [guid]::NewGuid().ToString('N'))
New-OldFile (Join-Path $elsewhere 'http-v2\x.body') 'ailleurs'
New-OldFile (Join-Path $Caches['pip.http'] 'x.body') 'ancien dossier'
$both = (Get-DeepTree $elsewhere) + (Get-DeepTree $Caches['pip.http'])
$env:PIP_CACHE_DIR = $elsewhere
$clean = Invoke-Zaki @('clean', 'pip.http') 'oui'
$env:PIP_CACHE_DIR = $null
Test-Expectation ($clean.Code -eq 0) 'cache déplacé : code 0'
Test-Expectation ($clean.Text -match '(?m)^  pip\.http : déplacé par PIP_CACHE_DIR vers ') 'la règle écartée est dite, avec sa variable'
Test-Expectation ((Get-DeepTree $elsewhere) + (Get-DeepTree $Caches['pip.http']) -ceq $both) 'rien n''a bougé dans les deux dossiers'

# 8. Dossier du cache remplacé par une jonction : sa cible n'est pas touchée.
$parent = Split-Path $Caches['npm.cache']
$outside = Join-Path $env:USERPROFILE ('zaki-projets-' + [guid]::NewGuid().ToString('N'))
New-OldFile (Join-Path $outside '_cacache\source.rs') 'mon projet'
$outsideBefore = Get-DeepTree $outside
Rename-Item -LiteralPath $parent -NewName 'npm-cache-de-cote'
New-Item -ItemType Junction -Path $parent -Target $outside | Out-Null
$clean = Invoke-Zaki @('clean', 'npm.cache') 'oui'
Test-Expectation ($clean.Code -eq 0) 'cache devenu une jonction : code 0'
Test-Expectation ($clean.Text -match "(?m)^  npm\.cache : lien, jonction ou fichier à la place d'un dossier") 'la règle écartée est dite'
Test-Expectation ((Get-DeepTree $outside) -ceq $outsideBefore) 'le dossier derrière la jonction est intact'
# Retire la jonction seule, jamais sa cible.
[System.IO.Directory]::Delete($parent, $false)
Rename-Item -LiteralPath (Join-Path (Split-Path $parent) 'npm-cache-de-cote') -NewName (Split-Path $parent -Leaf)

# 9. Les voisins n'ont jamais changé.
Test-Expectation ((Get-Siblings) -ceq $siblingsBefore) 'les dossiers voisins sont identiques du début à la fin'

Write-Host 'Essai des quatre règles de cache réussi.'
exit 0
