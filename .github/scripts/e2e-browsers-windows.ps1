#Requires -Version 7
<#
Essai de bout en bout du cache d'un vrai navigateur, avec le vrai `zaki`, sur un runner GitHub
jetable (plan v0.4, tâche 15). Refuse de tourner ailleurs. Ce script lance et ferme le
navigateur ; Zaki n'en lance, n'en ouvre et n'en ferme aucun.

Deux profils, créés par l'essai, ont chacun un cookie, un favori et une page dans l'historique.
Un petit serveur local note chaque demande : une ressource non demandée vient du cache.

Chaque partie part d'un cache rempli et ne dépend pas des autres : un seul envoi à la CI les
juge toutes, même si l'une échoue.
#>
param(
    [Parameter(Mandatory)]
    [string] $Zaki,
    [Parameter(Mandatory)]
    [ValidateSet('chrome', 'edge', 'brave', 'opera', 'vivaldi')]
    [string] $Browser
)

. (Join-Path $PSScriptRoot 'e2e-common.ps1')
$ProgressPreference = 'SilentlyContinue'

# --- Navigateurs -----------------------------------------------------------------------------

# Vendor : dossier de données, sous Local et sous Roaming. Url, Sha256 et Publisher : installeur
# de l'éditeur, version fixée ; Chrome et Edge sont déjà sur l'image du runner.
$local = $env:LOCALAPPDATA
$All = @{
    chrome  = @{ Vendor = 'Google\Chrome'; Exe = @("$env:ProgramFiles\Google\Chrome\Application\chrome.exe") }
    edge    = @{ Vendor = 'Microsoft\Edge'; Exe = @("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe") }
    brave   = @{
        Vendor = 'BraveSoftware\Brave-Browser'
        Exe = @("$local\BraveSoftware\Brave-Browser\Application\brave.exe", "$env:ProgramFiles\BraveSoftware\Brave-Browser\Application\brave.exe")
        Url = 'https://github.com/brave/brave-browser/releases/download/v1.101.68/BraveBrowserStandaloneSilentSetup.exe'
        Sha256 = 'E330426773EB7FDD42A789C2F963BBF1AA8E785168DF15DD2FDADEF586CA6840'
        Publisher = 'Brave Software, Inc.'
        Arguments = @()
    }
    opera   = @{
        Vendor = 'Opera Software'
        Exe = @("$local\Programs\Opera\opera.exe", "$env:ProgramFiles\Opera\opera.exe")
        Url = 'https://get.geo.opera.com/pub/opera/desktop/142.0.6098.63/win/Opera_142.0.6098.63_Setup_x64.exe'
        Sha256 = 'C23C35D10B1B41713309A02B00FC8DE4C4ACEF3A58891579CBDB81EF7B5BEF2A'
        Publisher = 'Opera Norway AS'
        Arguments = @('/silent', '/allusers=0', '/launchopera=0', '/setdefaultbrowser=0')
    }
    vivaldi = @{
        Vendor = 'Vivaldi'
        Exe = @("$local\Vivaldi\Application\vivaldi.exe", "$env:ProgramFiles\Vivaldi\Application\vivaldi.exe")
        Url = 'https://downloads.vivaldi.com/stable/Vivaldi.8.3.4191.64.x64.exe'
        Sha256 = '952E1563DE5F34B1769D0516A85C4708C73B5EEC4E64B5A793370031F7D4BA1F'
        Publisher = 'Vivaldi Technologies AS'
        Arguments = @('--vivaldi-silent', '--do-not-launch-chrome')
    }
}
# Données du navigateur, là où Zaki les cherche, et le dossier de cache de chaque profil qui s'y
# trouve. Écrits en entier : aucune recherche. La liste des profils est dans le dernier.
$Places = @{
    chrome  = @(@{ Dir = "$local\Google\Chrome\User Data"; Caches = @('Cache', 'Code Cache') })
    edge    = @(@{ Dir = "$local\Microsoft\Edge\User Data"; Caches = @('Cache', 'Code Cache') })
    brave   = @(@{ Dir = "$local\BraveSoftware\Brave-Browser\User Data"; Caches = @('Cache', 'Code Cache') })
    opera   = @(
        @{ Dir = "$local\Opera Software\Opera Stable"; Caches = @('Cache') }
        @{ Dir = "$env:APPDATA\Opera Software\Opera Stable"; Caches = @('Code Cache') })
    vivaldi = @(@{ Dir = "$local\Vivaldi\User Data"; Caches = @('Cache', 'Code Cache') })
}[$Browser]
$StateDir = $Places[-1].Dir
$Profiles = 'Default', 'Profile 1'
$Rule = "$Browser.cache"
$Config = $All[$Browser]
$Roots = @((Join-Path $env:LOCALAPPDATA $Config.Vendor), (Join-Path $env:APPDATA $Config.Vendor))
$Work = Join-Path $env:RUNNER_TEMP ('zaki-navigateur-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $Work | Out-Null
$Started = Get-Date

function Get-CacheFolder([string[]] $Names = $Profiles) {
    foreach ($name in $Names) {
        foreach ($place in $Places) {
            foreach ($cache in $place.Caches) { Join-Path $place.Dir $name $cache }
        }
    }
}

# --- Constats --------------------------------------------------------------------------------

$Report = [System.Collections.Generic.List[string]]::new()
$Failures = [System.Collections.Generic.List[string]]::new()

function Add-Note([string] $Text) {
    Write-Host $Text
    $Report.Add($Text)
}

# Un constat ; un échec est noté et la partie continue.
$script:passed = 0
function Add-Result([bool] $Passed, [string] $Text) {
    Add-Note "- $($Passed ? 'réussi' : 'ÉCHEC') : $Text"
    if ($Passed) { $script:passed += 1 } else { $Failures.Add("$script:part : $Text") }
}

# Une partie. Ce qui empêche de la finir est un échec, et la suivante commence quand même.
$script:part = 'préparation'
function Invoke-Part([string] $Name, [scriptblock] $Body) {
    $script:part = $Name
    Add-Note "`n## $Name`n"
    try {
        Reset-Cache
        & $Body
    }
    catch {
        Add-Result $false "arrêt : $_"
        Write-Host $_.ScriptStackTrace
    }
    finally {
        Stop-StandIn
        try { Close-Browser } catch { Add-Result $false "fermeture : $_" }
    }
}

# --- Installeur ------------------------------------------------------------------------------

# Empreinte attendue ET signature valide au nom exact de l'éditeur ; sinon rien n'est lancé.
function Install-Browser {
    $setup = Join-Path $Work 'installeur.exe'
    Invoke-WebRequest -Uri $Config.Url -OutFile $setup
    $hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
    if ($hash -ne $Config.Sha256) { throw "Installeur refusé : empreinte $hash." }
    $signature = Get-AuthenticodeSignature -LiteralPath $setup
    if ($signature.Status -ne 'Valid') { throw "Installeur refusé : signature $($signature.Status)." }
    # 2.5.4.10 : l'organisation, lue dans le nom du certificat et non cherchée dans un texte.
    $names = @($signature.SignerCertificate.SubjectName.EnumerateRelativeDistinguishedNames() |
        Where-Object { $_.GetSingleElementType().Value -eq '2.5.4.10' } |
        ForEach-Object { $_.GetSingleElementValue() })
    if ($names.Count -ne 1 -or $names[0] -cne $Config.Publisher) {
        throw "Installeur refusé : signé par « $($names -join ' ; ') »."
    }
    Add-Note "- installeur accepté : $($Config.Url), SHA-256 $hash, signé par $($names[0])"

    $run = @{ FilePath = $setup; PassThru = $true }
    if ($Config.Arguments.Count) { $run.ArgumentList = $Config.Arguments }
    $process = Start-Process @run
    if (-not $process.WaitForExit(600000)) { throw 'L''installeur tourne encore après 10 minutes.' }
    Add-Note "- installeur fini, code $($process.ExitCode)"
}

# --- Navigateur ouvert, fermé ----------------------------------------------------------------

function Get-BrowserProcess {
    @(Get-Process -Name ([System.IO.Path]::GetFileNameWithoutExtension($Exe)) -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $Exe })
}

# Fenêtres et boîtes de dialogue du navigateur, les plus profondes en premier.
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
function Get-BrowserWindow {
    $element = [System.Windows.Automation.AutomationElement]
    $isWindow = [System.Windows.Automation.PropertyCondition]::new(
        $element::ControlTypeProperty, [System.Windows.Automation.ControlType]::Window)
    $found = [System.Collections.Generic.List[object]]::new()
    foreach ($process in @(Get-BrowserProcess | Where-Object { $_.MainWindowHandle -ne 0 })) {
        $main = $element::FromHandle($process.MainWindowHandle)
        $found.Add($main)
        foreach ($inner in $main.FindAll([System.Windows.Automation.TreeScope]::Descendants, $isWindow)) { $found.Insert(0, $inner) }
    }
    $found
}

# Une seule fois par texte : la même fenêtre revient à chaque visite.
$WindowNotes = [System.Collections.Generic.HashSet[string]]::new()
function Add-WindowNote([string] $Text) {
    if ($WindowNotes.Add($Text)) { Add-Note $Text }
}

# Les seules boîtes que ce script confirme : textes exacts, bouton exact. Aucune autre.
$Confirmations = @{
    brave   = @{ Texts = @('Close all tabs?'); Button = 'Close all' }
    vivaldi = @{ Texts = @('Confirm exit', 'Do you really want to exit Vivaldi?'); Button = 'OK' }
}
function Get-ShownText($Window) {
    @($Window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
        ForEach-Object { $_.Current.Name } | Where-Object { $_ } | Select-Object -Unique)
}

# Vrai si la boîte de confirmation de fermeture était ouverte et a été validée.
function Confirm-Closing {
    if (-not $Confirmations.ContainsKey($Browser)) { return $false }
    $expected = $Confirmations[$Browser]
    try {
        foreach ($window in @(Get-BrowserWindow | Where-Object { $_.Current.ClassName -eq 'RootView' })) {
            $shown = @(Get-ShownText $window)
            if (@($expected.Texts | Where-Object { $shown -cnotcontains $_ }).Count) { continue }
            $element = [System.Windows.Automation.AutomationElement]
            $isButton = [System.Windows.Automation.AndCondition]::new(
                [System.Windows.Automation.PropertyCondition]::new($element::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button),
                [System.Windows.Automation.PropertyCondition]::new($element::NameProperty, $expected.Button))
            $buttons = @($window.FindAll([System.Windows.Automation.TreeScope]::Descendants, $isButton))
            if ($buttons.Count -ne 1) { continue }
            $buttons[0].GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
            Add-WindowNote "- boîte confirmée par « $($expected.Button) » : $($shown -join ' | ')"
            return $true
        }
    }
    catch { Write-Host "Boîte non confirmée : $_" }
    $false
}

# Quand la fenêtre reste ouverte : note ce qu'elle affiche, sans toucher à rien.
function Show-OpenWindow {
    try {
        foreach ($window in @(Get-BrowserWindow)) {
            $now = $window.Current
            Add-WindowNote ("- encore ouvert : « $($now.Name) », classe $($now.ClassName), active : $($now.IsEnabled) ; " +
                "affichait : $(@(Get-ShownText $window | Select-Object -First 40) -join ' | ')")
        }
    }
    catch { Write-Host "Fenêtre déjà partie : $_" }
}

# Ferme les fenêtres comme le ferait l'utilisateur. Un arrêt de force fait échouer la partie :
# l'état du cache ensuite ne prouverait rien.
function Close-Browser {
    $deadline = (Get-Date).AddSeconds(30)
    $tries = 0
    while (@(Get-BrowserProcess).Count -and (Get-Date) -lt $deadline) {
        $tries += 1
        if (-not (Confirm-Closing)) {
            Get-BrowserProcess | Where-Object { $_.MainWindowHandle -ne 0 } | ForEach-Object {
                $sent = $_.CloseMainWindow()
                if (-not $sent) { Write-Host 'Demande de fermeture refusée par Windows.' }
            }
        }
        if ($tries -eq 5) { Show-OpenWindow } # une dizaine de secondes
        Start-Sleep -Seconds 2
    }
    $left = @(Get-BrowserProcess)
    $left | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 3
    if ($left.Count) { throw "Navigateur arrêté de force : $($left.Count) processus 30 s après la fermeture." }
    # Zaki compare les noms seuls : un programme du même nom, ailleurs, compterait aussi.
    $deadline = (Get-Date).AddSeconds(15)
    do {
        $same = @(Get-Process -Name ([System.IO.Path]::GetFileNameWithoutExtension($Exe)) -ErrorAction SilentlyContinue)
        if ($same.Count) { Start-Sleep -Seconds 1 }
    } while ($same.Count -and (Get-Date) -lt $deadline)
    if ($same.Count) { throw "Encore un processus de ce nom : $(@($same | ForEach-Object Path) -join ' ; ')" }
}

# Un programme inoffensif, sans fenêtre, au nom du navigateur : ce que Zaki voit d'un navigateur
# dont la fenêtre est fermée et dont un processus reste.
$script:standIn = $null
function Start-StandIn {
    $copy = Join-Path $Work (Split-Path $Exe -Leaf)
    if (-not (Test-Path -LiteralPath $copy)) { Copy-Item -LiteralPath (Get-Command node.exe -CommandType Application)[0].Source -Destination $copy }
    $script:standIn = Start-Process -FilePath $copy -ArgumentList '-e', '"setTimeout(()=>{},900000)"' -WindowStyle Hidden -PassThru
}
function Stop-StandIn {
    if ($script:standIn) {
        if (-not $script:standIn.HasExited) { $script:standIn.Kill(); $script:standIn.WaitForExit() }
        $script:standIn = $null
    }
}

# --- Serveur local ---------------------------------------------------------------------------

$Port = 18765
$Site = "http://127.0.0.1:$Port"
$Cookie = 'zaki=' + [guid]::NewGuid().ToString('N') # suivi du numéro du profil
$Resources = 30 # chacune de 30 Ko ou plus : un fichier à elle dans le cache
$Cacheable = $Resources + 2 # avec le script et l'image
$Requests = [System.Collections.Concurrent.ConcurrentQueue[object]]::new()

# La page vérifie le contenu exact de chaque ressource : un cache abîmé se verrait.
$Page = @'
<!doctype html><html lang="fr"><meta charset="utf-8"><title>Essai Zaki</title>
<h1>Essai Zaki</h1><img src="/image.svg" alt=""><script src="/app.js"></script>
<script>
(async () => {
  const visit = new URLSearchParams(location.search).get('v');
  let good = 0;
  for (let n = 1; n <= RESOURCES; n++) {
    try {
      const text = await (await fetch('/res/' + n)).text();
      if (text === ('ressource ' + n + '|').repeat(3000)) good++;
    } catch { }
  }
  await fetch('/done?v=' + visit + '&good=' + good + '&js=' + window.zaki, { cache: 'no-store' });
})();
</script></html>
'@.Replace('RESOURCES', "$Resources")

# Assez gros et exécuté en entier : le navigateur a une raison d'en garder la version compilée.
$App = ((0..399 | ForEach-Object {
            "function f$_(x) { var s = 0; for (var i = 0; i < 200; i++) { s += (x * i + $_) % 7; } return s; }"
        }) -join "`n") + "`nvar total = 0;`n" + ((0..399 | ForEach-Object { "total += f$_($_);" }) -join "`n") +
    "`nwindow.zaki = total > 0 ? 'ok' : 'ko';"

$Listener = [System.Net.HttpListener]::new()
$Listener.Prefixes.Add("$Site/")
$Listener.Start()
$Server = Start-ThreadJob -ArgumentList $Listener, $Requests, $Page, $App, $Cookie -ScriptBlock {
    param($Listener, $Requests, $Page, $App, $Cookie)
    $given = @{}
    while ($Listener.IsListening) {
        try { $context = $Listener.GetContext() } catch { break }
        try {
            $url = $context.Request.Url
            $answer = $context.Response
            $Requests.Enqueue([pscustomobject]@{
                    Path = $url.AbsolutePath; Query = $url.Query; Cookie = [string] $context.Request.Headers['Cookie']
                })
            $body = ''
            $cache = 'public, max-age=31536000, immutable'
            switch -Regex ($url.AbsolutePath) {
                '^/page$' {
                    $body = $Page; $answer.ContentType = 'text/html; charset=utf-8'; $cache = 'no-store'
                    # Donné une seule fois à chaque profil : s'il est perdu, il ne revient pas.
                    $owner = [regex]::Match($url.Query, 'p=(\d+)').Groups[1].Value
                    if (-not $given[$owner]) {
                        $answer.AddHeader('Set-Cookie', "$Cookie-$owner; Max-Age=31536000; Path=/; SameSite=Lax")
                        $given[$owner] = $true
                    }
                }
                '^/app\.js$' { $body = $App; $answer.ContentType = 'text/javascript; charset=utf-8' }
                '^/image\.svg$' {
                    $body = '<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><rect width="9" height="9"/></svg>'
                    $answer.ContentType = 'image/svg+xml'
                }
                '^/res/(\d+)$' { $body = "ressource $($Matches[1])|" * 3000; $answer.ContentType = 'text/plain; charset=utf-8' }
                '^/done$' { $body = 'ok'; $cache = 'no-store' }
                default { $answer.StatusCode = 404; $cache = 'no-store' }
            }
            $answer.AddHeader('Cache-Control', $cache)
            $bytes = [System.Text.Encoding]::UTF8.GetBytes($body)
            $answer.ContentLength64 = $bytes.Length
            $answer.OutputStream.Write($bytes, 0, $bytes.Length)
            $answer.Close()
        }
        catch { } # connexion coupée par le navigateur : la suivante est servie
    }
}

$script:visit = 0

# Ouvre la page dans un profil. `Complete-Visit` finit la visite et ferme le navigateur.
function Start-Visit([string] $Name) {
    if (@(Get-BrowserProcess).Count) { throw 'Le navigateur est déjà ouvert avant la visite.' }
    $script:visit += 1
    $owner = $Profiles.IndexOf($Name)
    $query = "?v=$script:visit&p=$owner"
    $visit = [pscustomobject]@{
        Number = $script:visit; Query = $query; Cookie = "$Cookie-$owner"; Before = $Requests.Count; Crashes = Get-CrashCount
    }
    Start-Process -FilePath $Exe -ArgumentList '--no-first-run', '--no-default-browser-check', "`"--profile-directory=$Name`"", "$Site/page$query"
    $visit
}

function Wait-Page($Visit) {
    $deadline = (Get-Date).AddSeconds(90)
    do {
        Start-Sleep -Milliseconds 500
        $done = $Requests.ToArray() | Where-Object { $_.Path -eq '/done' -and $_.Query.StartsWith("?v=$($Visit.Number)&") } |
            Select-Object -First 1
    } while (-not $done -and (Get-Date) -lt $deadline)
    $done
}

function Complete-Visit($Visit) {
    $done = Wait-Page $Visit
    # Le temps d'écrire le cache, et de voir s'il tombe juste après l'affichage.
    Start-Sleep -Seconds 8
    $alive = @(Get-BrowserProcess | Where-Object { $_.MainWindowHandle -ne 0 }).Count -gt 0
    $seen = @($Requests.ToArray() | Select-Object -Skip $Visit.Before)
    Close-Browser
    # Un ancien onglet rouvert charge la même page, peut-être le premier : fausse chez lui, elle
    # compte aussi.
    $wrong = @($seen | Where-Object { $_.Path -eq '/done' -and -not $_.Query.EndsWith("&good=$Resources&js=ok") }).Count
    $pages = @($seen | Where-Object { $_.Path -eq '/page' -and $_.Query -eq $Visit.Query })
    $asked = @($seen | Where-Object { $_.Path -match '^/(res/\d+|app\.js|image\.svg)$' } | Select-Object -ExpandProperty Path -Unique).Count
    $result = [pscustomobject]@{
        Number    = $Visit.Number
        Good      = $null -ne $done -and $wrong -eq 0 -and $done.Query -eq "?v=$($Visit.Number)&good=$Resources&js=ok"
        Wrong     = $wrong
        Alive     = $alive
        Cookie    = $pages.Count -gt 0 -and $pages[0].Cookie.Contains($Visit.Cookie)
        Asked     = $asked
        FromCache = $null -ne $done -and $asked -le [math]::Floor($Cacheable / 10)
        Crashes   = (Get-CrashCount) - $Visit.Crashes
    }
    Write-Host "Visite $($Visit.Number) : $($result | ConvertTo-Json -Compress)"
    $result
}

function Invoke-Visit([string] $Name) { Complete-Visit (Start-Visit $Name) }

# Le navigateur marche : page juste, resté ouvert, aucun plantage, et rien de perdu.
function Test-Visit($Visit, [string] $Name, [string] $Label) {
    Add-Result ($Visit.Good -and $Visit.Alive -and $Visit.Crashes -eq 0) (
        "$Label, $Name : page juste $($Visit.Good), resté ouvert $($Visit.Alive), plantages $($Visit.Crashes), $($Visit.Asked) sur $Cacheable redemandées")
    Add-Result ($Visit.Cookie -and (Test-Bookmark $Name) -and (Test-History $Name)) (
        "$Label, $Name : cookie $($Visit.Cookie), favori $(Test-Bookmark $Name), historique $(Test-History $Name)")
}

# Rapports de plantage : fichiers du navigateur et journal de Windows.
function Get-CrashCount {
    $dumps = @($Roots | Where-Object { Test-Path -LiteralPath $_ } | ForEach-Object {
            Get-ChildItem -LiteralPath $_ -Recurse -File -Force -Filter '*.dmp' -ErrorAction SilentlyContinue
        })
    $leaf = Split-Path $Exe -Leaf
    $events = @(Get-WinEvent -FilterHashtable @{ LogName = 'Application'; ProviderName = 'Application Error'; Id = 1000; StartTime = $Started } -ErrorAction SilentlyContinue |
        Where-Object { $_.Message -like "*$leaf*" })
    $dumps.Count + $events.Count
}

# --- Favori et historique --------------------------------------------------------------------

# Écrit dans le fichier du navigateur fermé : aucun moyen simple de cliquer sur l'étoile. L'essai
# vérifie que le fichier l'a encore, pas que le navigateur l'affiche.
$Bookmark = "$Site/favori"
function Add-Bookmark([string] $Name) {
    $path = Join-Path $StateDir $Name 'Bookmarks'
    $folder = { param($id, $title) [ordered]@{ children = @(); id = $id; name = $title; type = 'folder' } }
    $book = if (Test-Path -LiteralPath $path) {
        Get-Content -LiteralPath $path -Raw | ConvertFrom-Json -AsHashtable
    } else {
        [ordered]@{ roots = [ordered]@{
                bookmark_bar = & $folder '1' 'Bookmarks bar'; other = & $folder '2' 'Other bookmarks'; synced = & $folder '3' 'Mobile bookmarks'
            }; version = 1
        }
    }
    $bar = $book['roots']['bookmark_bar']
    $bar['children'] = @($bar['children']) + @([ordered]@{ id = '900001'; name = 'Favori Zaki'; type = 'url'; url = $Bookmark })
    # Sans somme de contrôle, le navigateur renumérote et garde tout.
    $book.Remove('checksum')
    [System.IO.File]::WriteAllText($path, (ConvertTo-Json $book -Depth 100), $utf8)
}
function Test-Bookmark([string] $Name) {
    $path = Join-Path $StateDir $Name 'Bookmarks'
    (Test-Path -LiteralPath $path) -and (Get-Content -LiteralPath $path -Raw).Contains($Bookmark)
}

# Lu dans une copie, navigateur fermé, par le SQLite de Python déjà sur le runner.
$HistoryReader = Join-Path $Work 'historique.py'
[System.IO.File]::WriteAllText($HistoryReader, @'
import sqlite3
import sys

base = sqlite3.connect(sys.argv[1])
print(base.execute("SELECT COUNT(*) FROM urls WHERE url = ?", (sys.argv[2],)).fetchone()[0])
'@, $utf8)
$FirstPage = @{}
function Test-History([string] $Name) {
    $copy = Join-Path $Work ([guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $copy | Out-Null
    foreach ($file in 'History', 'History-journal', 'History-wal') {
        $path = Join-Path $StateDir $Name $file
        if (Test-Path -LiteralPath $path) { Copy-Item -LiteralPath $path -Destination $copy }
    }
    if (-not (Test-Path -LiteralPath (Join-Path $copy 'History'))) { return $false }
    $count = & python -I -X utf8 $HistoryReader (Join-Path $copy 'History') $FirstPage[$Name]
    $LASTEXITCODE -eq 0 -and [int] $count -gt 0
}

# --- Fichiers des profils --------------------------------------------------------------------

# Chaque fichier (taille, dates, empreinte) et chaque dossier. `Outside` : sans les fichiers des
# dossiers de cache. Le programme lui-même n'est pas dans ces dossiers.
function Get-ProfileTree([switch] $Outside) {
    $tree = [ordered]@{}
    $caches = @(Get-CacheFolder | ForEach-Object { "$_\" })
    foreach ($place in $Places) {
        foreach ($item in Get-ChildItem -LiteralPath $place.Dir -Recurse -Force | Sort-Object FullName) {
            $path = $item.FullName
            if ($item.PSIsContainer) { $tree[$path] = 'dossier'; continue }
            if ($Outside -and @($caches | Where-Object { $path.StartsWith($_, [StringComparison]::OrdinalIgnoreCase) }).Count) { continue }
            $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
            $tree[$path] = "$($item.Length) $($item.CreationTimeUtc.Ticks) $($item.LastWriteTimeUtc.Ticks) $hash"
        }
    }
    if (-not $tree.Contains((Join-Path $StateDir 'Local State'))) { throw 'Liste des profils introuvable.' }
    $tree
}

# Constat : rien de `Before` n'a changé ni disparu, et rien n'est apparu, sauf sous `Code Cache`
# avec `NewCode`. `NoFillers` : sans les faux fichiers de `Invoke-InterruptedClean`, réécrits à
# chaque fois.
function Test-SameTree($Before, $After, [string] $Text, [switch] $NewCode, [switch] $NoFillers) {
    $filler = { $NoFillers -and $_ -match '\\Cache_Data\\e_\d{5}$' }
    $changed = @($Before.Keys | Where-Object { $After[$_] -cne $Before[$_] -and -not (& $filler) })
    $new = @($After.Keys | Where-Object { -not $Before.Contains($_) -and -not ($NewCode -and $_.Contains('\Code Cache\')) -and -not (& $filler) })
    foreach ($path in @($changed + $new) | Select-Object -First 20) { Add-Note "  - différent : ``$path``" }
    Add-Result ($Before.Count -gt 0 -and -not $changed.Count -and -not $new.Count) "$Text ($($Before.Count) fichiers et dossiers comparés)"
}

# Les index absents d'une partie remplie : Zaki écarterait ce dossier.
function Get-MissingIndex([string[]] $Folders) {
    foreach ($folder in $Folders) {
        if (-not (Test-Path -LiteralPath $folder)) { continue }
        # `No_Vary_Search` n'en a jamais.
        foreach ($part in Get-ChildItem -LiteralPath $folder -Directory -Force | Where-Object Name -NE 'No_Vary_Search') {
            if (@(Get-Files $part.FullName).Count -and -not (Test-Path -LiteralPath (Join-Path $part.FullName 'index'))) { $part.FullName }
        }
    }
}

# Les deux profils ont un cache complet, avec index, et le navigateur est fermé.
function Reset-Cache {
    foreach ($name in $Profiles) {
        $folders = @(Get-CacheFolder $name)
        foreach ($turn in 1..4) {
            $visit = Invoke-Visit $name
            $empty = @($folders | Where-Object { -not @(Get-Files $_).Count })
            $missing = @(Get-MissingIndex $folders)
            $ready = $visit.Good -and $visit.FromCache -and -not $empty.Count -and -not $missing.Count
            if ($ready) { break }
        }
        if (-not $ready) { throw "Cache de $name incomplet après 4 visites ; vides : $($empty -join ', ') ; sans index : $($missing -join ', ')" }
    }
}

# --- Zaki ------------------------------------------------------------------------------------

$Open = 'navigateur ouvert, peut-être sans fenêtre visible'

# Met de côté le cache des deux profils et rend le dossier de l'exécution.
function Invoke-WholeClean {
    $before = Get-ProfileTree -Outside
    $clean = Invoke-Zaki @('clean', $Rule) 'oui'
    $after = Get-ProfileTree -Outside
    Add-Result ($clean.Code -eq 0) "mise de côté : code $($clean.Code)"
    $left = @(Get-CacheFolder | ForEach-Object { Get-Files $_ }).Count
    Add-Result ($left -eq 0) "aucun fichier ne reste dans les dossiers de cache ($left)"
    Test-SameTree $before $after 'mise de côté : hors des dossiers de cache, tout est identique'
    Get-ExecutionFolder $clean.Text
}

# Navigateur ouvert, ou qui le paraît : rien n'est proposé ni déplacé, même avec « oui ».
function Test-LeftAlone([string] $Label) {
    $scan = Invoke-Zaki @('scan', '--json')
    $json = $scan.Text | ConvertFrom-Json
    $reasons = @($json.skipped | Where-Object rule_id -EQ $Rule | ForEach-Object reason)
    $found = @($json.findings | Where-Object rule_id -EQ $Rule).Count
    Add-Result ($scan.Code -eq 0 -and $reasons -ccontains 'browser_open' -and $found -eq 0) "$Label, analyse : [$($reasons -join ', ')], $found fichier proposé"
    $clean = Invoke-Zaki @('clean', $Rule) 'oui'
    Add-Result ($clean.Code -eq 0 -and $clean.Text.Contains($Open) -and $clean.Text.Contains('Rien à mettre en quarantaine.') -and $clean.Text -notmatch '(?m)^Exécution ') "$Label, mise de côté : rien à déplacer"
    $kept = @(Get-CacheFolder | Where-Object { @(Get-Files $_).Count }).Count
    Add-Result ($kept -eq @(Get-CacheFolder).Count -and -not @(Get-MissingIndex (Get-CacheFolder)).Count) "$Label : $kept dossiers de cache encore remplis, avec leurs index"
}

# Lance `zaki clean`, puis `Interrupt` dès que le premier index est parti. De faux fichiers, rangés
# entre les blocs (`data_*`) et les fichiers séparés (`f_*`), laissent le temps d'arriver au milieu :
# index et blocs partis, fichiers séparés restés. C'est l'arrêt le plus gênant : l'index remis sera
# sain, et citerait des fichiers absents.
$Fillers = 2000
function Invoke-InterruptedClean([string[]] $Rules, [scriptblock] $Interrupt) {
    $folder = Join-Path (Get-CacheFolder $Profiles[0])[0] 'Cache_Data'
    foreach ($n in 1..$Fillers) { [System.IO.File]::WriteAllText((Join-Path $folder ('e_{0:d5}' -f $n)), "essai $n", $utf8) }
    $start = [System.Diagnostics.ProcessStartInfo]::new($Zaki)
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    $start.StandardInputEncoding = $start.StandardOutputEncoding = $start.StandardErrorEncoding = $utf8
    foreach ($argument in @('--lang', 'fr', 'clean') + $Rules) { $start.ArgumentList.Add($argument) }
    $process = [System.Diagnostics.Process]::Start($start)
    try {
        $output = $process.StandardOutput.ReadToEndAsync()
        $errors = $process.StandardError.ReadToEndAsync()
        $process.StandardInput.WriteLine('oui')
        $process.StandardInput.Close()
        $index = Join-Path $folder 'index'
        $deadline = (Get-Date).AddMinutes(2)
        while ((Test-Path -LiteralPath $index) -and -not $process.HasExited -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 20 }
        $extra = & $Interrupt
        if (-not $process.WaitForExit(300000)) { throw 'zaki clean tourne encore après 5 minutes.' }
    }
    finally { if (-not $process.HasExited) { $process.Kill() } }
    Write-Host "> zaki clean $($Rules -join ' '), interrompu : code $($process.ExitCode)`n$($output.Result)$($errors.Result)"
    $run = [pscustomobject]@{ Code = $process.ExitCode; Text = $output.Result; Extra = $extra; Folder = Get-ExecutionFolder $output.Result }
    $moved = @(Get-Files (Join-Path $run.Folder 'files')).Count
    $left = [regex]::Match($run.Text, "$([regex]::Escape($Rule)) : (.+?), LAISSÉ à sa place, $Open").Groups[1].Value
    Add-Result ($run.Code -eq 3 -and $moved -gt 0 -and $left) "arrêt au milieu : code $($run.Code), $moved fichiers déjà partis ; laissés : $left"
    $run
}

function Test-Limit([string] $Name, [string] $Label) {
    $first = Invoke-Visit $Name
    Test-Visit $first $Name $Label
    # Noté, pas jugé : le navigateur peut tout redemander au réseau.
    $second = Invoke-Visit $Name
    Add-Result ($second.Good -and $second.Alive) "$Label, visite suivante : page juste $($second.Good), $($second.Asked) sur $Cacheable redemandées"
}

# --- Déroulement -----------------------------------------------------------------------------

$Exe = $null
try {
    Add-Note "# Essai de bout en bout : $Browser`n"
    # Ce que l'image du runner contient déjà est mis de côté : l'essai part de rien.
    $Exe = $Config.Exe[0]
    Close-Browser
    foreach ($root in $Roots | Where-Object { Test-Path -LiteralPath $_ }) {
        Rename-Item -LiteralPath $root -NewName ((Split-Path $root -Leaf) + '-avant-' + [guid]::NewGuid().ToString('N'))
        Add-Note "- déjà présent sur le runner, mis de côté : ``$root``"
    }

    if ($Config.ContainsKey('Url')) { Install-Browser }
    $deadline = (Get-Date).AddMinutes(3)
    do {
        $Exe = $Config.Exe | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
        if (-not $Exe) { Start-Sleep -Seconds 3 }
    } while (-not $Exe -and (Get-Date) -lt $deadline)
    if (-not $Exe) { throw "Programme introuvable : $($Config.Exe -join ' ; ')" }
    $version = (Get-Item -LiteralPath $Exe).VersionInfo.ProductVersion
    Add-Note "- programme : ``$Exe``, version $version"
    Start-Sleep -Seconds 5
    Close-Browser # s'il s'est ouvert tout seul après l'installation

    # Témoins, puis une réouverture : ils doivent tenir avant même que Zaki serve.
    foreach ($name in $Profiles) {
        $first = Invoke-Visit $name
        if (-not $first.Good) { throw "Première page de $name non affichée en entier." }
        $FirstPage[$name] = "$Site/page?v=$($first.Number)&p=$($Profiles.IndexOf($name))"
        Add-Bookmark $name
    }
    foreach ($name in $Profiles) {
        Test-Visit (Invoke-Visit $name) $name 'témoin, avant Zaki'
        $path = Join-Path $StateDir $name 'Bookmarks'
        $read = (Test-Path -LiteralPath $path) -and (Get-Content -LiteralPath $path -Raw).Contains('"checksum"')
        Add-Note "  - favoris de $name relus et réécrits par le navigateur : $read"
    }

    Invoke-Part 'Navigateur ouvert' {
        $visit = Start-Visit $Profiles[0]
        if (-not (Wait-Page $visit)) { throw 'Page non affichée.' }
        Test-LeftAlone 'ouvert'
        Test-Visit (Complete-Visit $visit) $Profiles[0] 'après l''analyse'
    }

    Invoke-Part 'Fenêtre fermée, un processus du même nom reste' {
        $before = Get-ProfileTree
        Start-StandIn
        Test-LeftAlone 'processus resté'
        if ($script:standIn.HasExited) { throw 'Le programme témoin s''est arrêté : rien n''est prouvé.' }
        Test-SameTree $before (Get-ProfileTree) 'profils et caches identiques'
    }

    Invoke-Part 'Mis de côté, puis remis en place avant réouverture' {
        $before = Get-ProfileTree
        $folder = Invoke-WholeClean
        $restore = Invoke-Zaki @('restore', (Split-Path $folder -Leaf))
        Add-Result ($restore.Code -eq 0) "remise en place : code $($restore.Code)"
        Test-SameTree $before (Get-ProfileTree) 'tout est revenu, identique'
        foreach ($name in $Profiles) {
            $visit = Invoke-Visit $name
            Test-Visit $visit $name 'réouvert après la remise'
            Add-Result $visit.FromCache "$name se sert de l'ancien cache"
        }
    }

    Invoke-Part 'Mis de côté, réouvert, remise refusée, puis suppression' {
        $folder = Invoke-WholeClean
        foreach ($name in $Profiles) {
            $visit = Invoke-Visit $name
            Test-Visit $visit $name 'réouvert sans cache'
            $index = Join-Path (Get-CacheFolder $name)[0] 'Cache_Data\index'
            Add-Result ($visit.Asked -gt $Cacheable / 2 -and (Test-Path -LiteralPath $index)) "$name a refait son cache"
        }
        $before = Get-ProfileTree
        $restore = Invoke-Zaki @('restore', (Split-Path $folder -Leaf))
        Add-Result ($restore.Code -eq 3 -and $restore.Text.Contains('LAISSÉ en quarantaine, le navigateur a déjà refait ce cache')) "remise en place refusée : code $($restore.Code)"
        # `Code Cache` peut revenir si le navigateur ne l'a pas refait ; jamais rien n'est écrasé.
        Test-SameTree $before (Get-ProfileTree) 'remise refusée : rien n''est écrasé, rien ne se mêle au nouveau dossier Cache' -NewCode
        Add-Result (@(Get-Files (Join-Path $folder 'files')).Count -gt 0) 'l''ancien cache est encore de côté'
        $before = Get-ProfileTree
        $purge = Invoke-Zaki @('purge', (Split-Path $folder -Leaf)) 'purger'
        $left = @(Get-Files (Join-Path $folder 'files')).Count
        Add-Result ($purge.Code -eq 0 -and $left -eq 0) "suppression : code $($purge.Code), $left fichier reste"
        Test-SameTree $before (Get-ProfileTree) 'suppression : profils identiques'
        foreach ($name in $Profiles) { Test-Visit (Invoke-Visit $name) $name 'après la suppression' }
    }

    # `vscode.vsix` vient après les cinq navigateurs dans le plan : elle doit continuer après l'arrêt.
    Invoke-Part 'Navigateur lancé pendant le déplacement' {
        $witness = Join-Path $Caches['vscode.vsix'] 'zaki-essai-1.0.0'
        New-Item -ItemType Directory -Force -Path (Split-Path $witness) | Out-Null
        [System.IO.File]::WriteAllText($witness, 'témoin', $utf8)
        $item = Get-Item -LiteralPath $witness
        $item.CreationTime = $item.LastWriteTime = (Get-Date).AddDays(-30)
        $run = Invoke-InterruptedClean @($Rule, 'vscode.vsix') { Start-Visit $Profiles[0] }
        Add-Result (-not (Test-Path -LiteralPath $witness)) 'l''autre règle a continué'
        Test-Visit (Complete-Visit $run.Extra) $Profiles[0] 'lancé pendant le déplacement'
        Test-Visit (Invoke-Visit $Profiles[1]) $Profiles[1] 'ensuite'
    }

    # Mise de côté interrompue par un processus au nom du navigateur ; lui n'est pas ouvert. Rien n'est
    # effacé : tout revient. Des restes sont effacés hors de Zaki : la remise est refusée, sinon
    # l'index reviendrait citer des fichiers absents (essai n° 1 : page fausse sur les cinq).
    Invoke-Part 'Mise de côté interrompue, rien d''effacé : remise complète' {
        $before = Get-ProfileTree
        $run = Invoke-InterruptedClean @($Rule) { Start-StandIn }
        Stop-StandIn
        $restore = Invoke-Zaki @('restore', (Split-Path $run.Folder -Leaf))
        Add-Result ($restore.Code -eq 0) "remise acceptée : code $($restore.Code)"
        Test-SameTree $before (Get-ProfileTree) 'tout est revenu, identique' -NoFillers
        $left = @(Get-Files (Join-Path $run.Folder 'files')).Count
        Add-Result ($left -eq 0) "plus rien de côté : $left fichier reste"
        $visit = Invoke-Visit $Profiles[0]
        Test-Visit $visit $Profiles[0] 'remis après une interruption'
        Add-Result $visit.FromCache "$($Profiles[0]) se sert de l'ancien cache"
    }
    foreach ($case in @{ Text = 'un fichier séparé sur deux'; Step = 2 }, @{ Text = 'tous les fichiers séparés'; Step = 1 }) {
        Invoke-Part "Mise de côté interrompue, $($case.Text) effacé : remise refusée" {
            $run = Invoke-InterruptedClean @($Rule) { Start-StandIn }
            Stop-StandIn
            $cache = (Get-CacheFolder $Profiles[0])[0]
            $blocks = { @(Get-Files (Join-Path $cache 'Cache_Data') | Where-Object Name -Like 'data_*').Count }
            $gone = & $blocks
            $own = @(Get-Files (Join-Path $cache 'Cache_Data') | Where-Object Name -Like 'f_*' | Sort-Object FullName)
            $erased = 0
            for ($i = 0; $i -lt $own.Count; $i += $case.Step) { $own[$i].Delete(); $erased += 1 }
            Add-Result ($gone -eq 0 -and $erased -gt 0) "blocs restés : $gone ; $erased fichiers séparés effacés sur $($own.Count)"
            $before = Get-ProfileTree
            $aside = @(Get-Files (Join-Path $run.Folder 'files')).Count
            $restore = Invoke-Zaki @('restore', (Split-Path $run.Folder -Leaf))
            $index = Test-Path -LiteralPath (Join-Path $cache 'Cache_Data\index')
            Add-Result ($restore.Code -eq 3 -and -not $index -and $restore.Text.Contains('LAISSÉ en quarantaine, ce cache n''est plus entier')) "remise refusée, index revenu $index : code $($restore.Code)"
            Test-SameTree $before (Get-ProfileTree) 'remise refusée : profils identiques'
            Add-Result (@(Get-Files (Join-Path $run.Folder 'files')).Count -eq $aside) "les $aside fichiers sont encore de côté"
            Test-Limit $Profiles[0] 'après le refus'
            $before = Get-ProfileTree
            $purge = Invoke-Zaki @('purge', (Split-Path $run.Folder -Leaf)) 'purger'
            $left = @(Get-Files (Join-Path $run.Folder 'files')).Count
            Add-Result ($purge.Code -eq 0 -and $left -eq 0) "suppression : code $($purge.Code), $left fichier reste"
            Test-SameTree $before (Get-ProfileTree) 'suppression : profils identiques'
        }
    }

    # Pour comparer, sans Zaki, dans tous les dossiers de cache, blocs et `Code Cache` compris.
    Invoke-Part 'Sans Zaki : index en place, un fichier sur deux effacé partout' {
        foreach ($folder in Get-CacheFolder) {
            $files = @(Get-Files $folder | Where-Object Name -NotIn 'index', 'the-real-index' | Sort-Object FullName)
            for ($i = 0; $i -lt $files.Count; $i += 2) { $files[$i].Delete() }
            Add-Result ($files.Count -gt 0) "``$folder`` : $([math]::Ceiling($files.Count / 2)) effacés sur $($files.Count)"
        }
        foreach ($name in $Profiles) { Test-Limit $name 'index en place' }
    }

    $script:part = 'fin'
    $final = (Get-Item -LiteralPath $Exe).VersionInfo.ProductVersion
    Add-Note "- version à la fin : $final$($final -ne $version ? ' (**mis à jour pendant l''essai**)' : '')"
}
catch {
    Add-Result $false "arrêt : $_"
    Write-Host $_.ScriptStackTrace
}
finally {
    Add-Note "`n**Bilan : $script:passed réussis, $($Failures.Count) échecs**"
    foreach ($failure in $Failures) { Add-Note "- $failure" }
    $Listener.Stop()
    $Server | Wait-Job -Timeout 10 | Out-Null
    if ($env:GITHUB_STEP_SUMMARY) { $Report -join "`n" | Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY -Encoding utf8NoBOM }
}

exit ($Failures.Count -gt 0 ? 1 : 0)
