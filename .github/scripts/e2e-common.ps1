#Requires -Version 7
# Commun aux essais de bout en bout ; chargé par eux (`. e2e-common.ps1`), avec `$Zaki`
# déjà donné. Refuse de tourner ailleurs que sur un runner GitHub jetable.

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    # `throw` et non `exit` : arrête aussi l'essai qui charge ce fichier.
    throw ('Refusé : ce script ne tourne que sur un runner GitHub jetable ' +
        '(GITHUB_ACTIONS=true et RUNNER_ENVIRONMENT=github-hosted).')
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

# Lance `zaki` (avec ses réponses sur l'entrée standard, une par ligne, si elles sont données) et
# rend son code et sa sortie, affichés dans le journal de la CI. En français, sauf demande : le
# runner est en anglais.
function Invoke-Zaki([string[]] $Arguments, [string[]] $Answer, [string] $Lang = 'fr') {
    $Arguments = @('--lang', $Lang) + $Arguments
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

# Fichiers sous un dossier, sans suivre de lien : chemin, taille, dates et empreinte.
function Get-DeepTree([string] $Dir) {
    @(Get-ChildItem -LiteralPath $Dir -Recurse -File -Force | Sort-Object FullName | ForEach-Object {
        $hash = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash
        "$($_.FullName) $($_.Length) $($_.CreationTimeUtc.Ticks) $($_.LastWriteTimeUtc.Ticks) $hash"
    }) -join "`n"
}

function Get-Files([string] $Dir) {
    if (-not (Test-Path -LiteralPath $Dir)) { return @() }
    @(Get-ChildItem -LiteralPath $Dir -Recurse -File -Force)
}

# Les quatre dossiers de cache, écrits ici comme dans le plan (section 2).
$Caches = [ordered]@{
    'npm.cache'   = Join-Path $env:LOCALAPPDATA 'npm-cache\_cacache'
    'nuget.http'  = Join-Path $env:LOCALAPPDATA 'NuGet\v3-cache'
    'pip.http'    = Join-Path $env:LOCALAPPDATA 'pip\Cache\http-v2'
    'vscode.vsix' = Join-Path $env:APPDATA 'Code\CachedExtensionVSIXs'
}

# Met de côté les caches que l'image du runner contient déjà : l'essai part de rien.
function Move-ExistingCaches {
    foreach ($folder in $Caches.Values) {
        if (Test-Path -LiteralPath $folder) {
            $aside = "$folder-avant-" + [guid]::NewGuid().ToString('N')
            Rename-Item -LiteralPath $folder -NewName (Split-Path $aside -Leaf)
            Write-Host "Mis de côté : $aside"
        }
    }
}

# Le dossier de l'exécution que `zaki clean` vient d'annoncer.
function Get-ExecutionFolder([string] $Text) {
    Test-Expectation ($Text -match "(?m)^Dossier de l'exécution : (.+)$") 'dossier de l''exécution donné'
    $Matches[1].Trim()
}
