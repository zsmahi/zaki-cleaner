#Requires -Version 7
<#
Les vrais npm, NuGet, pip, Hugging Face et Whisper après un vrai nettoyage de leur cache, sur un runner GitHub
jetable (plans v0.2.2, tâche 9, et v0.5.1, tâche A4). Lancé par `e2e-windows.ps1` seulement. Refuse de tourner ailleurs. C'est cet essai qui lance les
outils ; Zaki n'en lance aucun.

Pour chacun : 1. installer, le cache se remplit ; 2. témoin sans nettoyage, la
réinstallation hors réseau réussit ; 3. nettoyer ; 4. la même réinstallation hors réseau
échoue ; 5. avec le réseau elle réussit et remplit le cache ; 6. restaurer sans écraser.
#>
param(
    [Parameter(Mandatory)]
    [string] $Zaki
)

. (Join-Path $PSScriptRoot 'e2e-common.ps1')

# Un mandataire où personne n'écoute : hors réseau pour l'outil lancé, lui seul.
$Unreachable = 'http://127.0.0.1:9'

$work = Join-Path $env:RUNNER_TEMP ('zaki-outils-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
# Les modèles : un seul petit modèle de Hugging Face, et le dossier de Whisper.
$hub = Join-Path $env:USERPROFILE '.cache\huggingface\hub'
$Caches['huggingface.models'] = Join-Path $hub 'models--hf-internal-testing--tiny-random-bert\blobs'
$Caches['whisper.models'] = Join-Path $env:USERPROFILE '.cache\whisper'
foreach ($name in 'HF_HUB_CACHE', 'HUGGINGFACE_HUB_CACHE', 'HF_HOME', 'XDG_CACHE_HOME') { Remove-Item "env:$name" -ErrorAction SilentlyContinue }
$env:HF_HUB_DISABLE_TELEMETRY = '1'
Move-ExistingCaches
$env:PIP_CACHE_DIR = $null
$env:NUGET_HTTP_CACHE_PATH = $null
# L'image du runner règle le cache de npm ailleurs, par un fichier que Zaki ne lit pas. La
# variable le ramène au dossier par défaut ; Zaki la lit et l'accepte, même dossier.
$env:npm_config_cache = Split-Path $Caches['npm.cache']
$env:NPM_CONFIG_UPDATE_NOTIFIER = 'false'
$env:DOTNET_NOLOGO = '1'
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:MSBUILDDISABLENODEREUSE = '1'

# Lance un outil, affiche sa sortie, rend son code.
function Invoke-Tool([string] $Program, [string[]] $Arguments, [bool] $Online) {
    $names = 'HTTP_PROXY', 'HTTPS_PROXY'
    if (-not $Online) { foreach ($name in $names) { Set-Item "env:$name" $Unreachable } }
    try {
        $lines = & $Program @Arguments 2>&1
        $code = $LASTEXITCODE
    } finally {
        foreach ($name in $names) { Remove-Item "env:$name" -ErrorAction SilentlyContinue }
    }
    $where = if ($Online) { 'avec réseau' } else { 'hors réseau' }
    Write-Host "> $(Split-Path $Program -Leaf) $($Arguments -join ' ') ($where) : code $code"
    Write-Host (($lines | Select-Object -Last 25 | ForEach-Object { "    $_" }) -join "`n")
    $code
}

# --- npm : deux paquets à versions fixées. `node_modules` est supprimé à chaque fois.
$npmProject = Join-Path $work 'npm'
New-Item -ItemType Directory -Path $npmProject | Out-Null
'{ "name": "essai", "version": "1.0.0", "private": true, "dependencies": { "is-odd": "3.0.1" }, "overrides": { "is-number": "6.0.0" } }' |
    Set-Content (Join-Path $npmProject 'package.json')
function Install-Npm([bool] $Online) {
    $modules = Join-Path $npmProject 'node_modules'
    if (Test-Path -LiteralPath $modules) { Remove-Item -LiteralPath $modules -Recurse -Force }
    $arguments = @('install', '--no-audit', '--no-fund')
    if (-not $Online) { $arguments += '--offline' }
    # Depuis le dossier du projet : avec `--prefix`, npm a cherché dans le dossier courant.
    Push-Location -LiteralPath $npmProject
    try { $code = Invoke-Tool 'npm.cmd' $arguments $Online } finally { Pop-Location }
    $code -eq 0 -and (Test-Path -LiteralPath (Join-Path $modules 'is-odd\package.json'))
}

# --- NuGet : une seule source, aucun dossier de secours, `NUGET_PACKAGES` neuf à chaque fois.
$nugetProject = Join-Path $work 'nuget'
New-Item -ItemType Directory -Path $nugetProject | Out-Null
$framework = "net$((& dotnet --version).Split('.')[0]).0"
@"
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>$framework</TargetFramework>
    <NuGetAudit>false</NuGetAudit>
  </PropertyGroup>
  <ItemGroup><PackageReference Include="Newtonsoft.Json" Version="[13.0.3]" /></ItemGroup>
</Project>
"@ | Set-Content (Join-Path $nugetProject 'essai.csproj')
@'
<configuration>
  <packageSources><clear /><add key="nuget.org" value="https://api.nuget.org/v3/index.json" /></packageSources>
  <fallbackPackageFolders><clear /></fallbackPackageFolders>
</configuration>
'@ | Set-Content (Join-Path $nugetProject 'nuget.config')
function Install-Nuget([bool] $Online) {
    $obj = Join-Path $nugetProject 'obj'
    if (Test-Path -LiteralPath $obj) { Remove-Item -LiteralPath $obj -Recurse -Force }
    $env:NUGET_PACKAGES = Join-Path $work ('paquets-' + [guid]::NewGuid().ToString('N'))
    $code = Invoke-Tool 'dotnet' @('restore', (Join-Path $nugetProject 'essai.csproj')) $Online
    $code -eq 0 -and (Test-Path -LiteralPath (Join-Path $env:NUGET_PACKAGES 'newtonsoft.json\13.0.3\newtonsoft.json.nuspec'))
}

# --- pip : un paquet désigné par l'adresse de son fichier. Par son nom, pip redemande
# toujours l'index au réseau, et le témoin hors réseau ne pourrait pas réussir.
$wheel = (Invoke-RestMethod 'https://pypi.org/pypi/idna/3.7/json').urls |
    Where-Object { $_.packagetype -eq 'bdist_wheel' } | Select-Object -First 1
$wheelUrl = "$($wheel.url)#sha256=$($wheel.digests.sha256)"
function Install-Pip([bool] $Online) {
    $venv = Join-Path $work ('venv-' + [guid]::NewGuid().ToString('N'))
    & python -m venv $venv | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'environnement virtuel impossible à créer' }
    $arguments = @('-m', 'pip', 'install', '--disable-pip-version-check', '--no-deps', '--retries', '0', $wheelUrl)
    $code = Invoke-Tool (Join-Path $venv 'Scripts\python.exe') $arguments $Online
    $code -eq 0 -and (Test-Path -LiteralPath (Join-Path $venv 'Lib\site-packages\idna\__init__.py'))
}

# --- Modèles : les vraies bibliothèques, à versions fixées. `models.py` demande le modèle.
$models = Join-Path $work 'modeles'
& python -m venv $models | Out-Host
$modelsPython = Join-Path $models 'Scripts\python.exe'
# Sans le cache de pip, que l'essai de pip attend vide ; la variable vaut aussi pour ses sous-processus.
$env:PIP_NO_CACHE_DIR = '1'
foreach ($packages in @('huggingface_hub==2.9.0', 'tqdm'), @('--no-deps', 'openai-whisper==20250625')) {
    $code = Invoke-Tool $modelsPython (@('-m', 'pip', 'install', '--disable-pip-version-check') + $packages) $true
    if ($code -ne 0) { throw "bibliothèque de modèles impossible à installer : $packages" }
}
Remove-Item env:PIP_NO_CACHE_DIR
function Get-Model([string] $Kind, [bool] $Online) {
    $env:HF_HUB_OFFLINE = if ($Online) { '0' } else { '1' }
    (Invoke-Tool $modelsPython @((Join-Path $PSScriptRoot 'models.py'), $Kind) $Online) -eq 0
}
function Get-HuggingFace([bool] $Online) { Get-Model 'huggingface' $Online }
function Get-Whisper([bool] $Online) { Get-Model 'whisper' $Online }

# Antidate de 30 jours tous les fichiers d'un cache ; rend leurs vraies dates.
function Set-Old([string] $Dir) {
    $dates = @{}
    $old = (Get-Date).AddDays(-30)
    foreach ($file in Get-Files $Dir) {
        $dates[$file.FullName] = $file.CreationTimeUtc, $file.LastWriteTimeUtc
        $file.CreationTime = $old
        $file.LastWriteTime = $old
    }
    $dates
}
function Reset-Dates([hashtable] $Dates) {
    foreach ($path in $Dates.Keys) {
        if (Test-Path -LiteralPath $path) {
            [System.IO.File]::SetCreationTimeUtc($path, $Dates[$path][0])
            [System.IO.File]::SetLastWriteTimeUtc($path, $Dates[$path][1])
        }
    }
}

function Test-Tool([string] $Rule, [scriptblock] $Install) {
    Write-Host "`n===== $Rule ====="
    $cache = $Caches[$Rule]
    Test-Expectation (@(Get-Files $cache).Count -eq 0) "$Rule 0 : le cache est vide au départ"

    Test-Expectation (& $Install $true) "$Rule 1 : installation avec réseau"
    $count = @(Get-Files $cache).Count
    Test-Expectation ($count -gt 0) "$Rule 1 : le cache s'est rempli ($count fichiers)"

    Reset-Dates (Set-Old $cache)
    Test-Expectation (& $Install $false) "$Rule 2 : sans nettoyage, la réinstallation hors réseau réussit"

    $dates = Set-Old $cache
    $hashes = @{}
    foreach ($path in $dates.Keys) { $hashes[$path] = (Get-FileHash -LiteralPath $path).Hash }
    $clean = Invoke-Zaki @('clean', $Rule) 'oui'
    Test-Expectation ($clean.Code -eq 0) "$Rule 3 : zaki clean sort en code 0"
    $folder = Get-ExecutionFolder $clean.Text
    $moved = @(Get-Files (Join-Path $folder 'files')).Count
    $noted = @(Get-Content -LiteralPath (Join-Path $folder 'journal') | Where-Object { $_ -match "^[0-9a-f]{8} D`t\d+$" }).Count
    Test-Expectation ($moved -gt 0 -and $moved -eq $noted -and $moved -eq $dates.Count) "$Rule 3 : $moved fichiers déplacés, autant au journal ($noted) et dans le cache ($($dates.Count))"

    Reset-Dates $dates
    Test-Expectation (-not (& $Install $false)) "$Rule 4 : après nettoyage, la même réinstallation hors réseau échoue"

    Test-Expectation (& $Install $true) "$Rule 5 : la réinstallation avec réseau réussit"
    $refilled = @(Get-Files $cache).Count
    Test-Expectation ($refilled -gt 0) "$Rule 5 : le cache s'est rempli de nouveau ($refilled fichiers)"

    $now = Get-DeepTree $cache
    $taken = @($dates.Keys | Where-Object { Test-Path -LiteralPath $_ })
    $free = @($dates.Keys | Where-Object { -not (Test-Path -LiteralPath $_) })
    Test-Expectation ($taken.Count -gt 0) "$Rule 6 : $($taken.Count) places reprises, $($free.Count) libres"
    $restore = Invoke-Zaki @('restore', (Split-Path $folder -Leaf))
    Test-Expectation ($restore.Code -eq 3) "$Rule 6 : des places reprises, code 3"
    $refused = [regex]::Matches($restore.Text, '(?m) : ÉCHEC, emplacement occupé').Count
    Test-Expectation ($refused -eq $taken.Count) "$Rule 6 : $refused refus, un par place reprise"
    foreach ($path in $free) {
        Test-Expectation ((Get-FileHash -LiteralPath $path).Hash -eq $hashes[$path]) "$Rule 6 : revenu identique, $(Split-Path $path -Leaf)"
    }
    $after = @((Get-DeepTree $cache).Split("`n"))
    $kept = @($now.Split("`n") | Where-Object { $after -ccontains $_ }).Count
    Test-Expectation ($kept -eq $refilled -and $after.Count -eq $refilled + $free.Count) "$Rule 6 : rien d'écrasé, les $refilled fichiers de l'outil sont intacts"
    Test-Expectation (@(Get-Files (Join-Path $folder 'files')).Count -eq $taken.Count) "$Rule 6 : les refusés sont toujours en quarantaine"
}

Test-Tool 'npm.cache' ${function:Install-Npm}
Test-Tool 'nuget.http' ${function:Install-Nuget}
Test-Tool 'pip.http' ${function:Install-Pip}
Test-Tool 'huggingface.models' ${function:Get-HuggingFace}
Test-Tool 'whisper.models' ${function:Get-Whisper}

# Un modèle n'est jamais pris sans être nommé, et un modèle remis ressert hors réseau.
foreach ($rule in 'huggingface.models', 'whisper.models') {
    $install = if ($rule -eq 'whisper.models') { ${function:Get-Whisper} } else { ${function:Get-HuggingFace} }
    $null = Set-Old $Caches[$rule]
    $before = Get-DeepTree $Caches[$rule]
    $clean = Invoke-Zaki @('clean') 'non'
    Test-Expectation ($clean.Text -match "(?m)^Laissées, à nommer pour les prendre : .*$([regex]::Escape($rule))") "$rule 7 : sans nom, la règle est dite laissée"
    Test-Expectation ($clean.Text -notmatch "(?m)^  $([regex]::Escape($rule))  \d|\($([regex]::Escape($rule))\)") "$rule 7 : sans nom, aucun de ses fichiers n'est proposé"
    $clean = Invoke-Zaki @('clean', $rule) 'oui'
    Test-Expectation ($clean.Code -eq 0) "$rule 7 : zaki clean sort en code 0"
    Test-Expectation (@(Get-Files $Caches[$rule]).Count -eq 0) "$rule 7 : plus aucun fichier"
    $restore = Invoke-Zaki @('restore', (Split-Path (Get-ExecutionFolder $clean.Text) -Leaf))
    Test-Expectation ($restore.Code -eq 0) "$rule 7 : zaki restore sort en code 0"
    Test-Expectation ((Get-DeepTree $Caches[$rule]) -ceq $before) "$rule 7 : revenu identique"
    Test-Expectation (& $install $false) "$rule 7 : le modèle remis ressert hors réseau"
}

# Sans liens symboliques, les fichiers de Hugging Face sont dans `snapshots` : rien n'est pris.
Rename-Item -LiteralPath $hub -NewName 'hub-avec-liens'
Test-Expectation (Get-Model 'copies' $true) 'huggingface.models 8 : téléchargement sans liens symboliques'
$null = Set-Old $hub
$before = Get-DeepTree $hub
$clean = Invoke-Zaki @('clean', 'huggingface.models') 'oui'
Test-Expectation ($clean.Code -eq 0 -and $clean.Text.Contains('Rien à mettre en quarantaine.')) 'huggingface.models 8 : rien à prendre'
Test-Expectation ((Get-DeepTree $hub) -ceq $before) 'huggingface.models 8 : tout est resté'

Write-Host "`nLes cinq outils se passent de leur cache nettoyé."
exit 0
