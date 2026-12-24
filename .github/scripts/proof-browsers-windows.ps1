#Requires -Version 7
<#
Preuves P1 à P4 du plan v0.4, pour un navigateur, sur un runner GitHub jetable. Refuse de
tourner ailleurs. Zaki n'y sert pas : ce script déplace lui-même les fichiers de cache, dans
des profils créés par l'essai. Retiré à la tâche 17.

P1, P2 : où sont le cache, les profils et leur liste.
P3     : le navigateur redémarre-t-il sans index, avec un cache à moitié pris, vidé, puis remis ?
P4     : `profiles.ini` suffit-il pour les profils du nouveau sélecteur de Firefox ?

Le navigateur est lancé à son emplacement par défaut, sans `--user-data-dir`. Un petit serveur
local note chaque demande : une ressource non demandée vient du cache.
#>
param(
    [Parameter(Mandatory)]
    [ValidateSet('chrome', 'edge', 'firefox', 'brave', 'opera', 'vivaldi')]
    [string] $Browser
)

$Zaki = $PSCommandPath # attendu par le fichier commun, qui refuse de tourner ailleurs
. (Join-Path $PSScriptRoot 'e2e-common.ps1')
$ProgressPreference = 'SilentlyContinue'

# --- Navigateurs -----------------------------------------------------------------------------

# Vendor : dossier de données, sous Local et sous Roaming. Url, Sha256 et Publisher : installeur
# de l'éditeur, version fixée ; les trois autres navigateurs sont déjà sur l'image du runner.
$local = $env:LOCALAPPDATA
$All = @{
    chrome  = @{ Vendor = 'Google\Chrome'; Exe = @("$env:ProgramFiles\Google\Chrome\Application\chrome.exe") }
    edge    = @{ Vendor = 'Microsoft\Edge'; Exe = @("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe") }
    firefox = @{ Vendor = 'Mozilla\Firefox'; Exe = @("$env:ProgramFiles\Mozilla Firefox\firefox.exe") }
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
# Les seuls dossiers que ce script déplace, écrits en entier : ceux que Zaki prendra, rien d'autre.
# `<profil>` : `Default` pour la famille Chrome ; pour Firefox, le nom lu dans `profiles.ini`.
$CachePaths = @{
    chrome  = @("$local\Google\Chrome\User Data\<profil>\Cache", "$local\Google\Chrome\User Data\<profil>\Code Cache")
    edge    = @("$local\Microsoft\Edge\User Data\<profil>\Cache", "$local\Microsoft\Edge\User Data\<profil>\Code Cache")
    brave   = @("$local\BraveSoftware\Brave-Browser\User Data\<profil>\Cache", "$local\BraveSoftware\Brave-Browser\User Data\<profil>\Code Cache")
    opera   = @("$local\Opera Software\Opera Stable\<profil>\Cache", "$env:APPDATA\Opera Software\Opera Stable\<profil>\Code Cache")
    vivaldi = @("$local\Vivaldi\User Data\<profil>\Cache", "$local\Vivaldi\User Data\<profil>\Code Cache")
    firefox = @("$local\Mozilla\Firefox\Profiles\<profil>\cache2")
}
$Config = $All[$Browser]
$IsFirefox = $Browser -eq 'firefox'
[string[]] $Flags = @(if (-not $IsFirefox) { '--no-first-run'; '--no-default-browser-check' })
$Roots = @((Join-Path $env:LOCALAPPDATA $Config.Vendor), (Join-Path $env:APPDATA $Config.Vendor))
# Même disque que les profils : un déplacement y est un simple renommage, comme dans Zaki.
$Aside = Join-Path $env:LOCALAPPDATA ('zaki-preuves-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $Aside | Out-Null
$Started = Get-Date

# --- Constats --------------------------------------------------------------------------------

$Report = [System.Collections.Generic.List[string]]::new()
$Failures = [System.Collections.Generic.List[string]]::new()

function Add-Note([string] $Text) {
    Write-Host $Text
    $Report.Add($Text)
}

# Un échec est noté et l'essai continue : les autres constats restent utiles. Si un navigateur a
# été arrêté de force, le constat est « à part » : ni réussi, ni compté parmi les échecs.
$script:passed = 0
$SetApart = [System.Collections.Generic.List[string]]::new()
function Add-Result([bool] $Passed, [string] $Text, [bool] $Forced = $false, [string] $Otherwise = 'ÉCHEC') {
    $verdict = $Passed ? 'réussi' : $Otherwise
    if ($Forced) {
        Add-Note "- À PART (navigateur arrêté de force ; sinon : $verdict) : $Text"
        $SetApart.Add($Text)
        return
    }
    Add-Note "- $verdict : $Text"
    if ($Passed) { $script:passed += 1 } else { $Failures.Add("$verdict : $Text") }
}

# --- Installeur ------------------------------------------------------------------------------

# Empreinte attendue ET signature valide au nom exact de l'éditeur ; sinon rien n'est lancé.
function Install-Browser {
    $setup = Join-Path $Aside 'installeur.exe'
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

# Vrai si la dernière fermeture a demandé un arrêt de force.
$script:lastForced = $false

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
$script:confirmed = 0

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
            $script:confirmed += 1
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

# Ferme les fenêtres comme le ferait l'utilisateur. Rend le nombre de processus encore là
# 30 secondes après ; eux seuls sont alors arrêtés de force.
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
    if ($left.Count) {
        $titles = @($left | Where-Object MainWindowTitle | ForEach-Object MainWindowTitle) -join ' ; '
        Add-WindowNote "- arrêt de force : $($left.Count) processus après 30 s ; fenêtres : « $titles »"
        $left | Stop-Process -Force -ErrorAction SilentlyContinue
    }
    $script:lastForced = $left.Count -gt 0
    Start-Sleep -Seconds 3
    if (@(Get-BrowserProcess).Count) { throw 'Le navigateur ne se ferme pas, même de force.' }
    $left.Count
}

# --- Serveur local ---------------------------------------------------------------------------

$Port = 18765
$Site = "http://127.0.0.1:$Port"
$Cookie = 'zaki=' + [guid]::NewGuid().ToString('N')
$Resources = 30 # chacune de 30 Ko ou plus : un fichier à elle dans le cache
$Cacheable = $Resources + 2 # avec le script et l'image
$Requests = [System.Collections.Concurrent.ConcurrentQueue[object]]::new()

# La page vérifie le contenu exact de chaque ressource : un cache abîmé se verrait.
$Page = @'
<!doctype html><html lang="fr"><meta charset="utf-8"><title>Preuve Zaki</title>
<h1>Preuve Zaki</h1><img src="/image.svg" alt=""><script src="/app.js"></script>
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
  if (!new URLSearchParams(location.search).has('long')) return;
  let tick = 0;
  setInterval(() => fetch('/eveil/' + visit + '-' + tick++).catch(() => {}), 10000);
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
    $given = $false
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
                    # Donné une seule fois : s'il est perdu, il ne revient pas.
                    if (-not $given) {
                        $answer.AddHeader('Set-Cookie', "$Cookie; Max-Age=31536000; Path=/; SameSite=Lax")
                        $given = $true
                    }
                }
                '^/app\.js$' { $body = $App; $answer.ContentType = 'text/javascript; charset=utf-8' }
                '^/image\.svg$' {
                    $body = '<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><rect width="9" height="9"/></svg>'
                    $answer.ContentType = 'image/svg+xml'
                }
                '^/res/(\d+)$' { $body = "ressource $($Matches[1])|" * 3000; $answer.ContentType = 'text/plain; charset=utf-8' }
                '^/eveil/' { $body = 'eveil|' * 3000; $answer.ContentType = 'text/plain; charset=utf-8' }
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

# Ouvre la page dans un navigateur neuf, attend qu'elle ait tout chargé, puis le ferme.
# `Long` : Firefox construit son index 50 secondes après l'ouverture, puis l'écrit au moins 60
# secondes plus tard, et seulement si le cache sert à ce moment (lu dans le code de Firefox 162).
# La page demande donc une petite ressource neuve toutes les 10 secondes, jusqu'à voir l'index.
function Invoke-Visit([string[]] $Extra = @(), [switch] $Long) {
    if (@(Get-BrowserProcess).Count) { throw 'Le navigateur est déjà ouvert avant la visite.' }
    $script:visit += 1
    $forcedBefore = $script:lastForced # l'état du cache à l'ouverture en dépend
    $number = $script:visit
    $before = $Requests.Count
    $waitsIndex = $Long -and $IsFirefox
    $query = "?v=$number$($waitsIndex ? '&long=1' : '')"
    $opened = Get-Date
    Start-Process -FilePath $Exe -ArgumentList (@($Flags) + @($Extra) + "$Site/page$query")
    $deadline = (Get-Date).AddSeconds(90)
    $done = $null
    while (-not $done -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 500
        $done = $Requests.ToArray() | Where-Object { $_.Path -eq '/done' -and $_.Query.StartsWith("?v=$number&") } |
            Select-Object -First 1
    }
    # Le temps d'écrire le cache, et de voir s'il tombe juste après l'affichage.
    Start-Sleep -Seconds 8
    if ($waitsIndex) {
        $deadline = $opened.AddSeconds(240)
        while (-not (Test-FirefoxIndex) -and (Get-Date) -lt $deadline) { Start-Sleep -Seconds 2 }
        $seconds = [int] ((Get-Date) - $opened).TotalSeconds
        Add-Note "  - visite $number : index de Firefox $((Test-FirefoxIndex) ? 'présent' : 'toujours absent') $seconds s après l'ouverture"
        Start-Sleep -Seconds 3
    }
    $open = @(Get-BrowserProcess)
    $alive = @($open | Where-Object { $_.MainWindowHandle -ne 0 }).Count -gt 0
    if (-not $done) {
        $titles = @($open | Where-Object MainWindowTitle | ForEach-Object MainWindowTitle) -join ' ; '
        Write-Host "Visite $number : page non finie en 90 s ; $($open.Count) processus ; fenêtres : « $titles »"
    }
    $names = @(Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith((Split-Path $Exe) + '\') } |
        ForEach-Object { Split-Path $_.Path -Leaf } | Sort-Object -Unique)
    $seen = @($Requests.ToArray() | Select-Object -Skip $before)
    $pages = @($seen | Where-Object { $_.Path -eq '/page' -and $_.Query -eq $query })
    $left = Close-Browser
    $asked = @($seen | Where-Object { $_.Path -match '^/(res/\d+|app\.js|image\.svg)$' } | Select-Object -ExpandProperty Path -Unique).Count
    $result = [pscustomobject]@{
        Good      = $null -ne $done -and $done.Query -eq "?v=$number&good=$Resources&js=ok"
        Alive     = $alive
        Cookie    = $pages.Count -gt 0 -and $pages[0].Cookie.Contains($Cookie)
        Asked     = $asked
        # Firefox peut demander au réseau une ressource que le cache tarde à donner : 10 % admis.
        FromCache = $null -ne $done -and $asked -le [math]::Floor($Cacheable / 10)
        Left      = $left
        Forced    = $forcedBefore -or $left -gt 0
        Names     = $names
    }
    Write-Host "Visite $number : $($result | ConvertTo-Json -Compress)"
    $result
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

# --- Emplacements ----------------------------------------------------------------------------

function Get-AppDataFolders {
    $parent = Split-Path $env:LOCALAPPDATA
    @(Get-ChildItem -LiteralPath $parent -Directory -Recurse -Depth 5 -Force -ErrorAction SilentlyContinue |
        Where-Object { -not $_.FullName.StartsWith((Join-Path $env:LOCALAPPDATA 'Temp')) -and -not $_.FullName.StartsWith($Aside) } |
        ForEach-Object FullName)
}

function Get-Size([string] $Folder) {
    $files = @(Get-Files $Folder)
    $bytes = 0 # un dossier vide n'a pas de somme
    foreach ($file in $files) { $bytes += $file.Length }
    "$($files.Count) fichiers, $([math]::Round($bytes / 1KB)) Ko"
}

# La liste fixe, pour ces profils. Aucune recherche : un dossier absent est absent.
function Get-CachePath([string[]] $Profiles) {
    foreach ($name in $Profiles) {
        foreach ($path in $CachePaths[$Browser]) { $path.Replace('<profil>', $name) }
    }
}

# Profils de Firefox rangés à l'emplacement fixe, d'après `profiles.ini` seulement.
function Get-FirefoxProfileName {
    $ini = Join-Path $env:APPDATA 'Mozilla\Firefox\profiles.ini'
    if (-not (Test-Path -LiteralPath $ini)) { return }
    Get-Content -LiteralPath $ini | ForEach-Object { if ($_ -match '^Path=Profiles/([^/\\]+)$') { $Matches[1] } }
}

# Vrai si un `cache2` de la liste a son fichier `index`.
function Test-FirefoxIndex {
    @(Get-CachePath @(Get-FirefoxProfileName) | Where-Object { Test-Path -LiteralPath (Join-Path $_ 'index') }).Count -gt 0
}

# Le nom des dossiers de profil seulement ; le reste de `Local State` n'est ni noté ni affiché.
function Show-ProfileList {
    $files = @($Roots | Where-Object { Test-Path -LiteralPath $_ } | ForEach-Object {
            Get-ChildItem -LiteralPath $_ -Recurse -Depth 3 -File -Force -Filter 'Local State' -ErrorAction SilentlyContinue
        })
    if (-not $files.Count) { Add-Note '- aucun fichier `Local State`' }
    $keys = @()
    foreach ($file in $files) {
        $state = Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json -AsHashtable
        $found = @(if ($state.ContainsKey('profile') -and $state['profile'].ContainsKey('info_cache')) {
                $state['profile']['info_cache'].Keys
            })
        Add-Note "- ``$($file.FullName)`` : profile.info_cache = [$($found -join ', ')]"
        $keys += $found
    }
    $script:profileKeys = $keys
}

function Show-CacheFolders([string[]] $Folders) {
    foreach ($folder in $Folders) {
        if (-not (Test-Path -LiteralPath $folder)) { Add-Note "- ``$folder`` : absent"; continue }
        Add-Note "- ``$folder`` : $(Get-Size $folder)"
        foreach ($child in Get-ChildItem -LiteralPath $folder -Directory -Force) {
            Add-Note "  - ``$($child.Name)`` : $(Get-Size $child.FullName)"
        }
        $indexes = @(Get-Files $folder | Where-Object Name -In 'index', 'the-real-index', 'index.log', 'index.tmp' |
            ForEach-Object { [System.IO.Path]::GetRelativePath($folder, $_.FullName) })
        Add-Note "  - index : $($indexes -join ', ')"
    }
}

# --- P3 : déplacer, remettre -----------------------------------------------------------------

# Déplace des fichiers de cache, l'index en premier, sans toucher aux dossiers. Rend la liste
# des déplacements, dans l'ordre. `Index` : l'état que le cache doit avoir avant ; sinon rien n'est
# déplacé, car la preuve porterait sur autre chose.
function Move-Cache(
    [string[]] $Folders,
    [ValidateSet('index', 'moitié', 'tout')] [string] $Part,
    [ValidateSet('présent', 'absent', 'indifférent')] [string] $Index = 'présent'
) {
    $found = @($Folders | ForEach-Object { Get-Files $_ } | Where-Object Name -EQ 'index').Count -gt 0
    if ($Index -eq 'présent' -and -not $found) { throw 'Aucun index trouvé : la preuve ne montrerait rien.' }
    if ($Index -eq 'absent' -and $found) { throw 'Un index est présent : ce n''est pas le cas à prouver.' }
    $moves = [System.Collections.Generic.List[object]]::new()
    $batch = Join-Path $Aside ([guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $batch | Out-Null
    foreach ($folder in $Folders) {
        $files = @(Get-Files $folder)
        $indexes = @($files | Where-Object Name -EQ 'index')
        $rest = @($files | Where-Object Name -NE 'index' | Sort-Object FullName)
        $chosen = switch ($Part) {
            'index' { $indexes }
            'moitié' { $indexes; for ($i = 0; $i -lt $rest.Count; $i += 2) { $rest[$i] } }
            'tout' { $indexes; $rest }
        }
        foreach ($file in $chosen) {
            $to = Join-Path $batch $moves.Count
            [System.IO.File]::Move($file.FullName, $to)
            $moves.Add([pscustomobject]@{ From = $file.FullName; To = $to; IsIndex = $file.Name -eq 'index' })
        }
    }
    , $moves
}

# Sans écrasement ; les index en dernier.
function Restore-Cache($Moves) {
    foreach ($move in @($Moves | Where-Object { -not $_.IsIndex }) + @($Moves | Where-Object IsIndex)) {
        [System.IO.File]::Move($move.To, $move.From)
    }
}

function Test-Restart([string[]] $Folders, [string] $Part, [int] $Pass, [string] $Index = 'présent') {
    $label = "passage $Pass, $Part$($Index -eq 'absent' ? ' d''un cache sans index' : '')"
    $crashes = Get-CrashCount
    $moves = Move-Cache $Folders $Part $Index
    if (-not $moves.Count) { throw "$label : aucun fichier à déplacer." }
    $first = Invoke-Visit
    $missing = @($moves | Where-Object { $_.IsIndex -and -not (Test-Path -LiteralPath $_.From) } | ForEach-Object From)
    # Sans index au départ, les visites restent courtes : il n'en apparaît pas pour le cas suivant.
    $second = Invoke-Visit -Long:($Index -eq 'présent')
    $new = (Get-CrashCount) - $crashes
    Add-Result ($first.Good -and $first.Alive -and $first.Cookie -and $new -eq 0) (
        "$label ($($moves.Count) fichiers) : page juste $($first.Good), resté ouvert $($first.Alive), " +
        "cookie revenu $($first.Cookie), plantages $new, $($first.Asked) sur $Cacheable redemandées") $first.Forced
    # Un index peut ne pas renaître tant que le navigateur n'a pas besoin de ce cache : noté, pas jugé.
    if ($missing.Count) { Add-Note "  - index non recréés : $($missing -join ', ')" }
    Add-Result ($second.Good -and $second.Cookie -and $second.FromCache) (
        "$label, visite suivante : $($second.Asked) sur $Cacheable redemandées") ($first.Forced -or $second.Forced)
}

function Test-PutBack([string[]] $Folders, [int] $Pass, [string] $Index = 'présent') {
    $crashes = Get-CrashCount
    $moves = Move-Cache $Folders 'tout' $Index
    if (-not $moves.Count) { throw 'Aucun fichier à déplacer.' }
    Restore-Cache $moves
    $visit = Invoke-Visit
    $new = (Get-CrashCount) - $crashes
    Add-Result ($visit.Good -and $visit.Alive -and $visit.Cookie -and $visit.FromCache -and $new -eq 0) (
        "passage $Pass, tout puis remis$($Index -eq 'absent' ? ', cache sans index' : '') ($($moves.Count) fichiers) : page juste $($visit.Good), resté ouvert $($visit.Alive), " +
        "cookie revenu $($visit.Cookie), plantages $new, $($visit.Asked) sur $Cacheable redemandées") $visit.Forced
}

# Firefox seulement : un cache sans index est normal chez lui, après une courte session.
function Test-WithoutIndex([string[]] $Folders, [int] $Pass) {
    [void] (Move-Cache $Folders 'tout' 'indifférent')
    $fill = Invoke-Visit
    if (-not $fill.Good) { throw 'Remplissage sans index : la page ne s''est pas affichée en entier.' }
    $witness = Invoke-Visit
    Add-Result ($witness.Good -and $witness.FromCache -and $witness.Cookie) (
        "passage $Pass, témoin d'un cache sans index : $($witness.Asked) sur $Cacheable redemandées, cookie revenu $($witness.Cookie)") $witness.Forced
    Test-PutBack $Folders $Pass 'absent'
    foreach ($part in 'moitié', 'tout') { Test-Restart $Folders $part $Pass 'absent' }
}

# --- P4 : profils de Firefox -----------------------------------------------------------------

$RoamingFirefox = Join-Path $env:APPDATA 'Mozilla\Firefox'

# Lit la base comme le ferait Zaki (ADR 0009) : le fichier principal seul, en mémoire, octets
# 18 et 19 mis à 1 dans la copie. Python et son SQLite sont déjà sur le runner.
$BaseReader = Join-Path $Aside 'lire_base.py'
Set-Content -LiteralPath $BaseReader -Encoding utf8NoBOM -Value @'
import sqlite3
import sys

with open(sys.argv[1], "rb") as source:
    data = bytearray(source.read())
print("octets 18 et 19 :", data[18], data[19])
data[18] = data[19] = 1
base = sqlite3.connect(":memory:")
base.deserialize(bytes(data))
print("user_version :", base.execute("PRAGMA user_version").fetchone()[0])
print("Profiles est :", base.execute("SELECT type FROM sqlite_schema WHERE name = 'Profiles'").fetchone())
for (path,) in base.execute("SELECT path FROM Profiles"):
    print("path :", path)
'@

function Show-FirefoxState([string] $Title) {
    Add-Note "`n**$Title**`n"
    $ini = Join-Path $RoamingFirefox 'profiles.ini'
    if (Test-Path -LiteralPath $ini) {
        Get-Content -LiteralPath $ini | Where-Object { $_ -match '^(\[|Path=|IsRelative=|StoreID=)' } |
            ForEach-Object { Add-Note "- profiles.ini : ``$_``" }
    } else { Add-Note '- profiles.ini absent' }
    foreach ($place in $env:APPDATA, $env:LOCALAPPDATA) {
        $folder = Join-Path $place 'Mozilla\Firefox\Profiles'
        $names = @(if (Test-Path -LiteralPath $folder) { Get-ChildItem -LiteralPath $folder -Directory -Force | ForEach-Object Name })
        Add-Note "- $(Split-Path $place -Leaf)\…\Profiles : $($names -join ', ')"
    }
    $groups = Join-Path $RoamingFirefox 'Profile Groups'
    $files = @(Get-Files $groups)
    if (-not $files.Count) { Add-Note '- Profile Groups : absent ou vide' }
    foreach ($file in $files) { Add-Note "- Profile Groups : ``$($file.Name)``, $($file.Length) octets" }
    foreach ($base in $files | Where-Object Extension -EQ '.sqlite') {
        $lines = & python -I -X utf8 $BaseReader $base.FullName 2>&1
        $code = $LASTEXITCODE
        foreach ($line in $lines) { Add-Note "- base, fichier principal seul : ``$line``" }
        if ($code -ne 0) { Add-Note "- base illisible ainsi, code $code" }
    }
}

# Crée un profil par le service que le menu de Firefox appelle, dans une session ordinaire. Aucun
# réglage n'est changé : `enabled` dit si le sélecteur est actif de lui-même.
function New-SelectorProfile {
    $code = @'
const done = arguments[arguments.length - 1];
(async () => {
  const { SelectableProfileService: service } = ChromeUtils.importESModule(
    "resource:///modules/profiles/SelectableProfileService.sys.mjs");
  await service.init();
  const before = {
    enabled: service.isEnabled,
    pref: Services.prefs.getBoolPref("browser.profiles.enabled", false),
    changed: Services.prefs.prefHasUserValue("browser.profiles.enabled"),
  };
  if (!before.enabled) return { ...before, path: null };
  const profile = await service.createNewProfile(false);
  return { ...before, path: profile.path };
})().then(done, error => done({ error: String(error) }));
'@
    $driver = $null
    $answer = $null
    try {
        # Un essai seulement, sur ce runner : Firefox exige cette variable pour exécuter le code
        # ci-dessus. Elle est retirée aussitôt ; aucune autre session de Firefox ne la reçoit.
        $env:MOZ_REMOTE_ALLOW_SYSTEM_ACCESS = '1'
        try { Start-Process -FilePath $Exe -ArgumentList '--marionette', 'about:blank' }
        finally { Remove-Item -LiteralPath Env:\MOZ_REMOTE_ALLOW_SYSTEM_ACCESS }
        $driver = Start-Process -FilePath (Join-Path $env:GECKOWEBDRIVER 'geckodriver.exe') -PassThru -ArgumentList @(
            '--connect-existing', '--marionette-port', '2828', '--port', '4444')
        $send = {
            param([string] $Path, $Body)
            (Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:4444$Path" -ContentType 'application/json' -Body (
                ConvertTo-Json $Body -Depth 5)).value
        }
        $session = $null
        $deadline = (Get-Date).AddSeconds(60)
        while (-not $session) {
            Start-Sleep -Seconds 2
            try { $session = (& $send '/session' @{ capabilities = @{ alwaysMatch = @{} } }).sessionId }
            catch { if ((Get-Date) -gt $deadline) { throw } }
        }
        [void] (& $send "/session/$session/moz/context" @{ context = 'chrome' })
        $answer = & $send "/session/$session/execute/async" @{ script = $code; args = @() }
        try { [void] (Invoke-RestMethod -Method Delete -Uri "http://127.0.0.1:4444/session/$session") }
        catch { Write-Host "Session du pilote non fermée : $_" }
    }
    finally {
        if ($driver -and -not $driver.HasExited) { $driver.Kill() }
        $left = Close-Browser
    }
    Add-Note "- réponse de Firefox : ``$($answer | ConvertTo-Json -Compress)`` ; processus restés après 30 s : $left"
    $answer
}

function Test-FirefoxProfiles {
    Add-Note "`n## P4 : profils de Firefox"
    Show-FirefoxState 'Au départ'

    # L'ancien gestionnaire et cette option passent par le même service de profils.
    $create = Start-Process -FilePath $Exe -ArgumentList '-CreateProfile', 'zaki-ancien' -PassThru
    if (-not $create.WaitForExit(60000)) { throw 'La création du profil ancien ne finit pas.' }
    [void] (Close-Browser)
    $old = Invoke-Visit @('-P', 'zaki-ancien')
    Add-Result $old.Good 'profil de l''ancien gestionnaire créé et ouvert' $old.Forced
    Show-FirefoxState 'Après un profil de l''ancien gestionnaire'

    $listed = @(Get-FirefoxProfileName)
    $answer = New-SelectorProfile
    Show-FirefoxState 'Après un profil du nouveau sélecteur, Firefox fermé'
    $path = if ($answer.PSObject.Properties['path']) { $answer.path } else { $null }
    if (-not $path) {
        Add-Result $false 'P4, aucun profil créé par le nouveau sélecteur' $script:lastForced 'NON PROUVÉ'
        return
    }
    $name = Split-Path $path -Leaf
    $ini = Join-Path $RoamingFirefox 'profiles.ini'
    # Une réponse, pas un échec : les deux cas sont prévus par le plan.
    Add-Note "- **le nouveau profil est dans profiles.ini : $((Get-Content -LiteralPath $ini -Raw).Contains($name))**$($script:lastForced ? ' (À PART : Firefox arrêté de force)' : '')"

    $new = Invoke-Visit @('--profile', "`"$path`"")
    Add-Result $new.Good 'profil du nouveau sélecteur ouvert' $new.Forced
    Show-FirefoxState 'Après avoir utilisé ce profil, Firefox fermé'
    Add-Note "- **le nouveau profil est dans profiles.ini après usage : $((Get-Content -LiteralPath $ini -Raw).Contains($name))**$($new.Forced ? ' (À PART : Firefox arrêté de force)' : '')"
    # Firefox peut remplacer un profil par l'autre dans cette liste, au lieu d'ajouter une ligne.
    $gone = @($listed | Where-Object { $_ -cnotin @(Get-FirefoxProfileName) })
    Add-Note "- **profils sortis de profiles.ini depuis : [$($gone -join ', ')]**"
    Add-Note "`n**Dossiers de cache des profils, affichés seulement**`n"
    $all = @(Get-ChildItem -LiteralPath (Join-Path $env:LOCALAPPDATA 'Mozilla\Firefox\Profiles') -Directory -Force | ForEach-Object Name)
    Show-CacheFolders @(Get-CachePath $all)
    Add-Note "- cache du nouveau profil rangé dans le profil lui-même : $(Test-Path -LiteralPath (Join-Path $path 'cache2'))"
}

# --- Déroulement -----------------------------------------------------------------------------

$Exe = $null
try {
    Add-Note "# Preuves : $Browser`n"

    # Ce que l'image du runner contient déjà est mis de côté : l'essai part de rien.
    $Exe = $Config.Exe[0]
    [void] (Close-Browser)
    foreach ($root in $Roots | Where-Object { Test-Path -LiteralPath $_ }) {
        Rename-Item -LiteralPath $root -NewName ((Split-Path $root -Leaf) + '-avant-' + [guid]::NewGuid().ToString('N'))
        Add-Note "- déjà présent sur le runner, mis de côté : ``$root``"
    }
    $script:lastForced = $false # ces données-là sont parties avec le dossier
    $before = Get-AppDataFolders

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
    [void] (Close-Browser) # s'il s'est ouvert tout seul après l'installation

    Add-Note "`n## P1 et P2 : emplacements`n"
    $left = 0
    $forced = $false
    foreach ($turn in 1..3) {
        $fill = Invoke-Visit -Long
        $left = [math]::Max($left, $fill.Left)
        $forced = $forced -or $fill.Forced
        if (-not $fill.Good) { throw "Remplissage $turn : la page ne s'est pas affichée en entier." }
        $names = @(if ($IsFirefox) { Get-FirefoxProfileName } else { 'Default' })
        foreach ($folder in Get-CachePath $names) { Write-Host "Après la visite $turn : $folder : $(Get-Size $folder)" }
    }
    Add-Note "- processus : $($fill.Names -join ', ') ; au plus $left ``$(Split-Path $Exe -Leaf)`` encore là 30 secondes après la fermeture de la fenêtre"

    $known = [System.Collections.Generic.HashSet[string]]::new([string[]] $before)
    $fresh = @(Get-AppDataFolders | Where-Object { -not $known.Contains($_) -and
            ($known.Contains((Split-Path $_)) -or (Split-Path $_) -eq (Split-Path $env:LOCALAPPDATA)) })
    foreach ($folder in $fresh) { Add-Note "- nouveau sous AppData : ``$folder``" }
    foreach ($root in $Roots | Where-Object { Test-Path -LiteralPath $_ }) {
        Write-Host "Arborescence de $root :"
        Get-ChildItem -LiteralPath $root -Directory -Recurse -Depth 3 -Force | Where-Object FullName -NotMatch '\\Application(\\|$)' |
            ForEach-Object { Write-Host "  $($_.FullName)" }
    }

    $names = @(if ($IsFirefox) { Get-FirefoxProfileName } else { 'Default' })
    $expected = @(Get-CachePath $names)
    Add-Note "`n**Dossiers déplacés par cet essai, et aucun autre**`n"
    Show-CacheFolders $expected
    $folders = @($expected | Where-Object { Test-Path -LiteralPath $_ })
    if ($IsFirefox) {
        Add-Result (@($folders | Where-Object { (Split-Path $_ -Leaf) -eq 'cache2' }).Count -eq 1) 'un seul `cache2`, pour un seul profil' $forced
    } else {
        Show-ProfileList
        foreach ($name in 'Cache', 'Code Cache') {
            Add-Result (@($folders | Where-Object { (Split-Path $_ -Leaf) -eq $name -and (Split-Path (Split-Path $_) -Leaf) -eq 'Default' }).Count -eq 1) "``Default\$name`` existe" $forced
        }
        $compiled = @($folders | Where-Object { (Split-Path $_ -Leaf) -eq 'Code Cache' } | ForEach-Object { Get-Files (Join-Path $_ 'js') } |
            Where-Object Name -NotIn 'index', 'the-real-index').Count
        Add-Result ($compiled -gt 0) "``Code Cache\js`` rempli : $compiled fichiers hors index" $forced 'NON PROUVÉ'
        Add-Result ($script:profileKeys -ccontains 'Default') 'la clé `Default` est dans `Local State`' $forced
    }

    Add-Note "`n## P3 : redémarrer`n"
    # Un arrêt ici n'empêche pas P4 : les deux preuves sont indépendantes.
    try {
        if (-not $folders.Count) { throw 'Aucun des dossiers de la liste n''existe.' }
        if (-not $IsFirefox -and $folders.Count -ne $expected.Count) { throw 'Un dossier de la liste manque : la preuve serait incomplète.' }
        foreach ($pass in 1..3) {
            $witness = Invoke-Visit -Long
            Add-Result ($witness.Good -and $witness.FromCache -and $witness.Cookie) (
                "passage $pass, témoin sans rien toucher : $($witness.Asked) sur $Cacheable redemandées, cookie revenu $($witness.Cookie)") $witness.Forced
            foreach ($part in 'index', 'moitié', 'tout') { Test-Restart $folders $part $pass }
            Test-PutBack $folders $pass
        }
    }
    catch {
        Add-Result $false "arrêt de P3 : $_"
        Write-Host $_.ScriptStackTrace
        [void] (Close-Browser)
    }

    if ($IsFirefox) {
        try {
            if (-not $folders.Count) { throw 'Aucun des dossiers de la liste n''existe.' }
            foreach ($pass in 1..3) { Test-WithoutIndex $folders $pass }
        }
        catch {
            Add-Result $false "arrêt de P3, cache sans index : $_"
            Write-Host $_.ScriptStackTrace
            [void] (Close-Browser)
        }
        try { Test-FirefoxProfiles }
        catch {
            Add-Result $false "arrêt de P4 : $_"
            Write-Host $_.ScriptStackTrace
            [void] (Close-Browser)
        }
    } else {
        Add-Note "`n## P1 : second profil`n"
        $second = Invoke-Visit @('"--profile-directory=Profile 1"')
        Add-Note "- page affichée dans le second profil : $($second.Good) ; cookie du premier absent : $(-not $second.Cookie)$($second.Forced ? ' (À PART : navigateur arrêté de force)' : '')"
        Show-ProfileList
        Show-CacheFolders @(Get-CachePath 'Default', 'Profile 1')
    }

    $final = (Get-Item -LiteralPath $Exe).VersionInfo.ProductVersion
    Add-Result ($final -eq $version) "même version à la fin : $final"
}
catch {
    Add-Result $false "arrêt : $_"
    Write-Host $_.ScriptStackTrace
}
finally {
    if ($script:confirmed) { Add-Note "- boîte de fermeture confirmée $script:confirmed fois" }
    Add-Note "`n**Bilan : $script:passed réussis, $($Failures.Count) échecs ou non prouvés, $($SetApart.Count) à part**"
    $Listener.Stop()
    $Server | Wait-Job -Timeout 10 | Out-Null
    if ($env:GITHUB_STEP_SUMMARY) { $Report -join "`n" | Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY -Encoding utf8NoBOM }
}

# Rouge aussi s'il n'y a que des constats « à part » : la preuve n'est pas faite.
exit (($Failures.Count + $SetApart.Count) -gt 0 ? 1 : 0)
