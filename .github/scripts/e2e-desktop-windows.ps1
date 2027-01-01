#Requires -Version 7
<#
Essai de bout en bout de l'interface (plan v0.3, tâche 14) : la vraie application, sur les
vrais dossiers d'un runner GitHub jetable. Refuse de tourner ailleurs.

Tout se fait au clavier, par `tauri-driver` : analyser, mettre de côté, remettre en place,
chaque cas de l'ADR 0007, puis supprimer. Seuls des témoins créés ici sont comparés.
-Zaki : la ligne de commande, pour vérifier que le verrou est tenu.
#>
param(
    [Parameter(Mandatory)] [string] $App,
    [Parameter(Mandatory)] [string] $Zaki,
    [Parameter(Mandatory)] [string] $Driver,
    [Parameter(Mandatory)] [string] $EdgeDriver
)

. (Join-Path $PSScriptRoot 'e2e-common.ps1')
$App = (Resolve-Path $App).Path
$quarantine = Join-Path $env:LOCALAPPDATA 'ZakiCleaner\quarantine'

$script:session = $null
$script:attach = $false # vrai si le pilote ne peut pas lancer l'application lui-même
$script:process = $null

function Invoke-Driver([string] $Method, [string] $Path, $Body = $null) {
    $request = @{
        Method = $Method; Uri = "http://127.0.0.1:4444$Path"; TimeoutSec = 90; SkipHttpErrorCheck = $true
    }
    if ($null -ne $Body) {
        $request.Body = [System.Text.Encoding]::UTF8.GetBytes(($Body | ConvertTo-Json -Depth 9 -Compress))
        $request.ContentType = 'application/json'
    }
    $value = (Invoke-RestMethod @request).value
    if ($value -is [pscustomobject] -and $value.PSObject.Properties['error']) {
        throw "Pilote, $Method $Path : $($value.error) : $($value.message)"
    }
    $value
}

function Read-Page([string] $Expression) {
    Invoke-Driver POST "/session/$script:session/execute/sync" @{ script = "return ($Expression)"; args = @() }
}

function Wait-Page([string] $Expression, [string] $What) {
    $deadline = (Get-Date).AddSeconds(90)
    while (-not (Read-Page $Expression)) {
        if ((Get-Date) -gt $deadline) { throw "Attendu en vain : $What." }
        Start-Sleep -Milliseconds 100
    }
}

$Keys = @{ Enter = [string] [char] 0xE007; Tab = [string] [char] 0xE004; Shift = [string] [char] 0xE008; Escape = [string] [char] 0xE00C; Space = ' ' }

# Des touches enfoncées (`+Enter`) ou relâchées (`-Enter`), dans l'ordre donné.
function Send-Keys([string[]] $Steps) {
    $actions = @($Steps | ForEach-Object {
        @{ type = $_[0] -eq '+' ? 'keyDown' : 'keyUp'; value = $Keys[$_.Substring(1)] }
    })
    [void] (Invoke-Driver POST "/session/$script:session/actions" @{
        actions = @(@{ type = 'key'; id = 'clavier'; actions = $actions })
    })
}

function Send-Key([string] $Name) { Send-Keys "+$Name", "-$Name" }

# Choisit la langue, comme l'utilisateur. La page revient à l'accueil.
function Set-Language([string] $Code) {
    if ((Read-Page 'document.documentElement.lang') -eq $Code) { return }
    Move-To "#language [lang=$Code]"
    Send-Key Enter
    $deadline = (Get-Date).AddSeconds(30)
    while ($true) {
        # Entre deux pages, une lecture peut échouer : elle est refaite.
        try { if (Read-Page "document.documentElement.lang === '$Code' && document.activeElement?.id === 'analyse'") { return } } catch { Write-Host "Lecture à refaire : $_" }
        if ((Get-Date) -gt $deadline) { throw "La page n'est pas passée en « $Code »." }
        Start-Sleep -Milliseconds 100
    }
}

# Va jusqu'à un élément avec Tab, comme l'utilisateur. Vérifie donc qu'il s'atteint.
function Move-To([string] $Selector) {
    $target = $Selector | ConvertTo-Json
    foreach ($i in 1..80) {
        if (Read-Page "document.activeElement.matches($target)") { return }
        Send-Key Tab
    }
    throw "Hors d'atteinte avec Tab : $Selector."
}

function Get-App { Get-Process -Name ([System.IO.Path]::GetFileNameWithoutExtension($App)) -ErrorAction Ignore | Where-Object Path -EQ $App }

function Open-App {
    if (-not $script:attach) {
        try {
            $script:session = (Invoke-Driver POST '/session' @{
                capabilities = @{ alwaysMatch = @{ 'tauri:options' = @{ application = $App } } }
            }).sessionId
        }
        catch {
            Write-Host "tauri-driver ne lance pas l'application : $_"
            Get-App | ForEach-Object { $_.Kill($true) }
            # Un reste de WebView2 refuserait les options du second lancement.
            $deadline = (Get-Date).AddSeconds(20)
            while ($left = @(Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe'" | Where-Object CommandLine -Match 'io\.github\.zsmahi\.zaki-cleaner')) {
                if ((Get-Date) -gt $deadline) { $left | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction Ignore }; break }
                Start-Sleep -Milliseconds 500
            }
            $script:attach = $true
        }
    }
    if ($script:attach) {
        # En administrateur, WebView2 ne lit que le registre de la machine (voir layout-windows.ps1).
        $policy = 'HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
        [void] (New-Item -Path $policy -Force)
        [void] (New-ItemProperty -Path $policy -Name (Split-Path -Leaf $App) -Value '--remote-debugging-port=9222' -PropertyType String -Force)
        $started = Start-Process -FilePath $App -PassThru
        $deadline = (Get-Date).AddSeconds(60)
        $page = $null
        while (-not $page) {
            if ($started.HasExited) { throw "L'application s'est arrêtée, code $($started.ExitCode)." }
            if ((Get-Date) -gt $deadline) { throw "La page ne répond pas en 60 secondes. Fenêtre : « $((Get-App).MainWindowTitle) »." }
            try { $page = (Invoke-RestMethod 'http://127.0.0.1:9222/json') | Where-Object type -EQ 'page' }
            catch { Start-Sleep -Milliseconds 250 }
        }
        $script:session = (Invoke-Driver POST '/session' @{
            capabilities = @{ alwaysMatch = @{
                browserName = 'webview2'; 'ms:edgeChromium' = $true
                'ms:edgeOptions' = @{ debuggerAddress = '127.0.0.1:9222' }
            } }
        }).sessionId
    }
    $script:process = @(Get-App)
    if ($script:process.Count -ne 1) { throw "$($script:process.Count) applications ouvertes au lieu d'une." }
    $script:process = $script:process[0]
    Wait-Page "document.activeElement?.id === 'analyse'" 'l''accueil, « Analyser » sélectionné'
    # Le runner est en anglais ; les essais lisent le français.
    Set-Language 'fr'
    Write-Host "Application ouverte ($($script:attach ? 'rattachée par le registre' : 'lancée par tauri-driver'))."
}

# Ferme la vraie fenêtre, comme la croix.
function Close-App {
    [void] $script:process.CloseMainWindow()
    if (-not $script:process.WaitForExit(20000)) { throw 'L''application tourne encore après la fermeture.' }
    try { [void] (Invoke-Driver DELETE "/session/$script:session") } catch { Write-Host "Session déjà finie : $_" }
    $script:session = $null
}

# Analyse, ne garde que les fichiers temporaires, puis met de côté.
function Invoke-SetAside([string] $Expected = 'fichiers? mis de côté') {
    Move-To '#analyse, #exam .again'
    Send-Key Enter
    # L'examen précédent peut encore être affiché au moment d'appuyer.
    Start-Sleep -Milliseconds 300
    Wait-Page "document.getElementById('exam').checkVisibility()" 'l''examen'
    while ($rule = Read-Page "[...document.querySelectorAll('#rows input:checked')].map((box) => box.value).find((rule) => rule !== 'temp.user') ?? null") {
        Move-To "#rows input[value='$rule']"
        Send-Key Space
        Wait-Page "!document.querySelector('#rows input[value=\'$rule\']').checked" "$rule décoché"
    }
    Move-To '#go'
    Send-Key Enter
    Wait-Page "document.getElementById('confirm').checkVisibility()" 'la confirmation'
    Move-To '#move'
    Send-Key Enter
    Read-Report $Expected
    Send-Key Enter # « Terminer »
}

function Read-Report([string] $Expected) {
    Wait-Page "document.getElementById('report').checkVisibility()" 'le rapport'
    $title = Read-Page "document.getElementById('report-title').textContent"
    Write-Host (Read-Page "document.getElementById('report').innerText")
    Test-Expectation ($title -match "^[1-9][\d\s,]*$Expected$") "rapport : $title"
    Move-To '#finish'
}

function Open-Aside {
    Move-To '#to-aside'
    Send-Key Enter
    Wait-Page "document.querySelector('.held .open-deletion')?.checkVisibility()" 'les fichiers mis de côté'
}

function Test-Box([bool] $Open, [string] $What) {
    Start-Sleep -Milliseconds 300
    Test-Expectation ((Read-Page "document.getElementById('deletion').open") -eq $Open) $What
}

function Open-Box([string[]] $Press = @('+Enter', '-Enter')) {
    Move-To '.held .open-deletion'
    Send-Keys $Press
    Wait-Page "document.getElementById('deletion').open" 'la boîte'
    Test-Expectation (Read-Page "document.activeElement.id === 'keep'") '« Annuler » est sélectionné'
}

function Select-Delete {
    Send-Keys '+Shift', '+Tab', '-Tab', '-Shift'
    Test-Expectation (Read-Page "document.activeElement.id === 'delete'") 'Maj+Tab atteint « Supprimer définitivement »'
}

# Le dossier de quarantaine le plus récent, et ses fichiers.
function Get-LastFiles {
    $last = Get-ChildItem -LiteralPath $quarantine -Directory | Where-Object Name -Match '^\d+$' | Sort-Object { [long] $_.Name } | Select-Object -Last 1
    Join-Path $last.FullName 'files'
}

function Test-Kept([string] $What) {
    Test-Expectation ((Get-DeepTree $files) -ceq $kept) "$What : rien n'a changé de côté"
}

# Le pilote suit Edge, pas WebView2, qui peut avoir une version de retard. Le bon vient alors
# de Microsoft, et n'est lancé que si sa signature est valable.
$webview = (Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application" -Directory |
    Where-Object Name -Match '^\d+(\.\d+){3}$' | Sort-Object { [version] $_.Name } | Select-Object -Last 1).Name
$found = "$(& $EdgeDriver --version)"
Write-Host "WebView2 : $webview. Pilote : $found"
if ($found -notmatch " $($webview.Split('.')[0])\.") {
    $folder = Join-Path $env:RUNNER_TEMP "edgedriver-$webview"
    Invoke-WebRequest "https://msedgedriver.microsoft.com/$webview/edgedriver_win64.zip" -OutFile "$folder.zip"
    Expand-Archive -LiteralPath "$folder.zip" -DestinationPath $folder
    $EdgeDriver = Join-Path $folder 'msedgedriver.exe'
    $signature = Get-AuthenticodeSignature -LiteralPath $EdgeDriver
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation,') {
        throw "Pilote refusé, signature : $($signature.Status), $($signature.SignerCertificate?.Subject)."
    }
    Write-Host "Pilote de la bonne version : $(& $EdgeDriver --version)"
}

$native = Start-Process -FilePath $Driver -ArgumentList '--native-driver', "`"$EdgeDriver`"" -PassThru -NoNewWindow
try {
    $deadline = (Get-Date).AddSeconds(30)
    while ($true) {
        try { if ((Invoke-Driver GET '/status').ready) { break } } catch { Write-Host "Pilote pas encore prêt : $_" }
        if ($native.HasExited -or (Get-Date) -gt $deadline) { throw 'tauri-driver ne répond pas.' }
        Start-Sleep -Milliseconds 500
    }
    Open-App

    # 1. Mettre de côté puis remettre en place : les témoins reviennent, identiques.
    $names = @('un.tmp', "$([char]0x00E9)t$([char]0x00E9).tmp", 'sous-dossier\modifie.tmp')
    $tree = New-WitnessTree $names
    $recent = Join-Path $tree.Dir 'recent.tmp'
    [System.IO.File]::WriteAllText($recent, 'trop récent pour être proposé', $utf8)
    $before = Get-DeepTree $tree.Dir
    $recentBefore = Get-Witness $recent
    Invoke-SetAside
    Test-Expectation (@(Get-Files $tree.Dir).Count -eq 1) 'les trois témoins ont quitté leur place, pas le fichier récent'
    Open-Aside
    Move-To '.held .back'
    Send-Key Enter
    Read-Report 'fichiers? remis en place'
    Test-Expectation ((Get-DeepTree $tree.Dir) -ceq $before) 'les témoins sont revenus, identiques'
    Send-Key Enter

    # 2. La boîte de suppression (ADR 0007), un fichier ayant changé de côté.
    $changed = Get-Witness (Join-Path $tree.Dir $names[2])
    Move-To '#to-cleaning'
    Send-Key Enter
    Invoke-SetAside
    $files = Get-LastFiles
    $execution = Split-Path -Leaf (Split-Path $files)
    $copy = @(Get-Files $files | Where-Object { (Get-FileHash -LiteralPath $_.FullName).Hash -eq $changed.Hash })
    Test-Expectation ($copy.Count -eq 1) 'le témoin est de côté'
    [System.IO.File]::AppendAllText($copy[0].FullName, 'changé', $utf8)
    $kept = Get-DeepTree $files
    Open-Aside

    # Le pilote sait-il répéter une touche ? Essayé sur Maj, qui n'active rien.
    [void] (Read-Page "(window.repeated = 0, addEventListener('keydown', (event) => { repeated += event.repeat; }, true), true)")
    Send-Keys '+Shift', '+Shift', '-Shift'
    if ((Read-Page 'repeated') -gt 0) {
        Open-Box '+Enter'
        Send-Keys '+Enter', '+Enter', '+Enter'
        Test-Box $true 'Entrée maintenue depuis l''écran précédent est ignorée'
        Send-Keys '-Enter'
        Test-Box $true 'la relâcher n''active rien'
        Send-Key Escape
        Test-Box $false 'Échap abandonne'
    }
    else { Write-Host 'Touche maintenue : pas reproduite par ce pilote. Vérifiée par layout-windows.ps1.' }

    Open-Box
    $title = Read-Page "document.getElementById('deletion').innerText"
    Test-Expectation ($title -match '^Supprimer définitivement .*\?' -and $title -match 'Impossible à récupérer ensuite') 'la boîte dit ce qui sera supprimé, et que c''est irréversible'
    Test-Expectation (Read-Page "[...document.querySelectorAll('#modified .name')].some((name) => name.textContent === 'modifie.tmp')") 'le fichier modifié est nommé'
    # Le verrou est tenu : la ligne de commande ne peut rien changer pendant ce temps.
    $refusal = (& $Zaki --lang fr restore $execution 2>&1 | ForEach-Object { "$_" }) -join "`n"
    Test-Expectation ($LASTEXITCODE -ne 0) "zaki restore refusé tant que la boîte est ouverte : $refusal"
    Test-Expectation ($refusal -match 'utilisée par une autre commande') 'la raison est bien le verrou'
    Test-Kept 'zaki restore'
    Send-Key Enter
    Test-Box $false 'Entrée abandonne'
    Open-Box
    Send-Key Space
    Test-Box $false 'Espace sur « Annuler » abandonne'
    Open-Box
    Select-Delete
    Send-Key Escape
    Test-Box $false 'Échap abandonne, même sur « Supprimer définitivement »'
    Open-Box
    Select-Delete
    Close-App
    Test-Kept 'fenêtre fermée sur « Supprimer définitivement »'

    # 3. Supprimer, par Entrée puis par Espace : seulement ce qui était de côté.
    foreach ($key in 'Enter', 'Space') {
        if ($key -eq 'Enter') { Open-App }
        else {
            [void] (New-WitnessTree @('encore.tmp'))
            Move-To '#to-cleaning'
            Send-Key Enter
            Invoke-SetAside
            $files = Get-LastFiles
        }
        Test-Expectation (@(Get-Files $files).Count -gt 0) 'des fichiers sont de côté'
        $elsewhere = Get-DeepTree $tree.Dir
        Open-Aside
        Open-Box
        Select-Delete
        Send-Key $key
        Read-Report 'fichiers? supprimés?'
        Test-Expectation (@(Get-Files $files).Count -eq 0) "$key : plus aucun fichier de côté"
        Test-Expectation (Test-Path -LiteralPath (Join-Path (Split-Path $files) 'journal')) 'le journal est toujours là'
        Test-Expectation ((Get-DeepTree $tree.Dir) -ceq $elsewhere) 'rien n''a changé hors de la quarantaine'
        Send-Key Enter
    }

    # 4. En anglais : mettre de côté, lire la boîte, l'abandonner, remettre en place.
    Set-Language 'en'
    $english = New-WitnessTree @('english.tmp')
    $before = Get-DeepTree $english.Dir
    Invoke-SetAside 'files? set aside'
    $files = Get-LastFiles
    $kept = Get-DeepTree $files
    Open-Aside
    Open-Box
    $title = Read-Page "document.getElementById('deletion').innerText"
    Test-Expectation ($title -match '^Permanently delete .*\?' -and $title -match 'Cannot be recovered afterwards') 'la boîte dit en anglais ce qui sera supprimé, et que c''est irréversible'
    Test-Expectation ((Read-Page "document.getElementById('delete').textContent") -ceq 'Delete permanently') 'le bouton rouge est en anglais'
    Send-Key Escape
    Test-Box $false 'Échap abandonne'
    Test-Kept 'boîte anglaise abandonnée'
    # La première ligne, la plus récente : d'autres essais ont laissé des mises de côté, et Tab
    # repart du bouton qui a ouvert la boîte, après celui-ci.
    Move-To '#held-rows > :first-child .back'
    Send-Key Enter
    Read-Report 'files? put back'
    Test-Expectation ((Get-DeepTree $english.Dir) -ceq $before) 'le témoin anglais est revenu, identique'
    Send-Key Enter

    $after = Get-Witness $recent
    foreach ($field in 'Hash', 'Length', 'Created', 'Modified') {
        Test-Expectation ($after.$field -eq $recentBefore.$field) "fichier récent : $field identique du début à la fin"
    }
    Close-App
    Write-Host 'Essai de l''interface réussi.'
}
finally {
    Get-App | ForEach-Object { $_.Kill($true) }
    if (-not $native.HasExited) { $native.Kill($true) }
}
# Le dernier `zaki` a été refusé, comme attendu : ce n'est pas le code de l'essai.
exit 0
