#Requires -Version 7
<#
Essaie l'écran Examen de la démonstration, qui n'utilise que ses propres fichiers :
petite fenêtre, affichage à 150 %, clair et sombre, « Arrêter » puis « Recommencer ».
La page est pilotée par le port de débogage de WebView2, ouvert de l'extérieur pour cet
essai seulement : l'application ne le contient pas.
Peut tourner sur un poste de travail. -Images : dossier où ranger les captures.
#>
param(
    [Parameter(Mandatory)]
    [string] $Demo,
    [string] $Images
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ((Split-Path -Leaf $Demo) -ne 'demo.exe') {
    throw 'Seulement la démonstration : la vraie application analyserait les vrais dossiers.'
}

$listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
$listener.Start()
$port = $listener.LocalEndpoint.Port
$listener.Stop()

$script:socket = $null
$script:id = 0

function Invoke-Page([string] $Method, [hashtable] $Params = @{}) {
    $script:id++
    $json = @{ id = $script:id; method = $Method; params = $Params } | ConvertTo-Json -Depth 9 -Compress
    $limit = [System.Threading.CancellationTokenSource]::new(20000)
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($json)
    [void] $script:socket.SendAsync([ArraySegment[byte]] $bytes, [System.Net.WebSockets.WebSocketMessageType]::Text, $true, $limit.Token).GetAwaiter().GetResult()
    $buffer = [byte[]]::new(65536)
    while ($true) {
        $answer = [System.IO.MemoryStream]::new()
        do {
            $part = $script:socket.ReceiveAsync([ArraySegment[byte]] $buffer, $limit.Token).GetAwaiter().GetResult()
            $answer.Write($buffer, 0, $part.Count)
        } until ($part.EndOfMessage)
        $message = [System.Text.Encoding]::UTF8.GetString($answer.ToArray()) | ConvertFrom-Json -AsHashtable
        if ($message['id'] -ne $script:id) { continue }
        if ($message.ContainsKey('error')) { throw "$Method : $($message.error.message)" }
        return $message.result
    }
}

function Read-Page([string] $Expression) {
    $result = Invoke-Page 'Runtime.evaluate' @{ expression = $Expression; returnByValue = $true; awaitPromise = $true }
    if ($result.ContainsKey('exceptionDetails')) { throw "Page : $($result.exceptionDetails | ConvertTo-Json -Depth 5)" }
    return $result.result['value']
}

function Wait-Page([string] $Expression, [string] $What) {
    $deadline = (Get-Date).AddSeconds(30)
    while (-not (Read-Page $Expression)) {
        if ((Get-Date) -gt $deadline) { throw "Attendu en vain : $What." }
        Start-Sleep -Milliseconds 50
    }
}

# Le pire cas : tailles minimales, réserves et problèmes affichés, autres écrans.
$worst = @'
(() => {
  for (const size of document.querySelectorAll(".size")) if (size.textContent) size.textContent = "1023\u00a0Mo au moins";
  document.getElementById("total").textContent = "1023\u00a0Mo";
  document.getElementById("what").textContent = "vont être mis de côté, au minimum";
  document.getElementById("see").textContent = "Voir les 1\u00a0234\u00a0567\u00a0fichiers";
  for (const id of ["attention", "other-disk", "issues"]) document.getElementById(id).hidden = false;
  document.getElementById("other-disk").textContent = "12\u00a0fichiers sur un autre disque : pas proposés.";
  const issues = document.getElementById("issues");
  issues.open = true;
  issues.querySelector("summary").textContent = "51 éléments n'ont pas pu être vérifiés : ils ne sont pas proposés.";
  issues.querySelector("ul").innerHTML = "<li>C:\\" + "dossier-sans-espace".repeat(12) + " : accès refusé</li>";
})()
'@

# Tout texte et tout bouton visibles tiennent dans leur zone, sans défilement de côté ;
# chaque bouton est entier dans la fenêtre sans rien faire défiler.
$defects = @'
(() => {
  const found = [];
  const page = document.documentElement;
  const inside = (box, zone) => box.left >= zone.left - 1 && box.right <= zone.right + 1;
  if (page.scrollWidth > innerWidth || page.scrollHeight > innerHeight) found.push("la page défile");
  let texts = 0, buttons = 0;
  for (const zone of document.querySelectorAll(".zone, #notice")) {
    if (!zone.checkVisibility()) continue;
    zone.scrollTop = 0;
    if (zone.scrollWidth > zone.clientWidth) found.push("une zone défile de côté");
    const limits = zone.getBoundingClientRect();
    const walker = document.createTreeWalker(zone, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const node = walker.currentNode;
      if (!node.data.trim() || !node.parentElement.checkVisibility()) continue;
      texts++;
      const range = document.createRange();
      range.selectNodeContents(node);
      const box = range.getBoundingClientRect(), parent = node.parentElement.getBoundingClientRect();
      if (!inside(box, limits) || !inside(box, parent)) found.push("texte coupé : " + node.data.trim());
    }
    for (const button of zone.querySelectorAll("button, input")) {
      if (!button.checkVisibility()) continue;
      buttons += button.type === "button";
      const box = button.getBoundingClientRect();
      if (!inside(box, limits) || (button.type === "button" && (box.top < 0 || box.bottom > innerHeight))) found.push("bouton hors de vue : " + (button.textContent || button.value));
      if (box.height < 24) found.push("cible trop petite : " + (button.textContent || button.value));
    }
  }
  return { found, texts, buttons };
})()
'@

# En administrateur, WebView2 ignore la variable d'environnement et ne lit que le registre
# de la machine. Il n'est écrit que sur le runner GitHub, jetable, et pour demo.exe seul.
# https://learn.microsoft.com/microsoft-edge/webview2/concepts/security
$identity = [System.Security.Principal.WindowsPrincipal]::new([System.Security.Principal.WindowsIdentity]::GetCurrent())
$elevated = $identity.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
if ($elevated) {
    if ($env:GITHUB_ACTIONS -ne 'true') { throw 'À lancer sans droits d''administrateur.' }
    $policy = 'HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
    [void] (New-Item -Path $policy -Force)
    [void] (New-ItemProperty -Path $policy -Name 'demo.exe' -Value "--remote-debugging-port=$port" -PropertyType String -Force)
}
Write-Host "Administrateur : $elevated."

$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$port"
try { $process = Start-Process -FilePath $Demo -PassThru }
finally { Remove-Item Env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS }

try {
    $deadline = (Get-Date).AddSeconds(60)
    $target = $null
    while (-not $target) {
        if ($process.HasExited) { throw "La démonstration s'est arrêtée, code $($process.ExitCode)." }
        if ((Get-Date) -gt $deadline) { throw 'La page ne répond pas en 60 secondes.' }
        try { $target = (Invoke-RestMethod "http://127.0.0.1:$port/json") | Where-Object type -EQ 'page' }
        catch { Start-Sleep -Milliseconds 250 }
    }
    $script:socket = [System.Net.WebSockets.ClientWebSocket]::new()
    [void] $script:socket.ConnectAsync($target.webSocketDebuggerUrl, [System.Threading.CancellationToken]::None).GetAwaiter().GetResult()

    # La fenêtre peut encore montrer sa page vide : le bandeau n'y est pas.
    # Aucun bouton n'est pressé avant d'avoir vu le bandeau de la démonstration.
    Wait-Page "document.readyState === 'complete' && document.getElementById('notice')?.textContent.startsWith('Démonstration')" 'le bandeau de la démonstration'

    Wait-Page "/[1-9]/.test(document.getElementById('seen').textContent)" "l'avancement"
    Write-Host "Pendant l'analyse : $(Read-Page "document.getElementById('rule').textContent + ', ' + document.getElementById('seen').textContent")."
    [void] (Read-Page "document.getElementById('stop').click()")
    Wait-Page "document.getElementById('stopped').checkVisibility()" "l'arrêt"
    if (Read-Page "document.getElementById('exam').checkVisibility()") { throw 'Un examen est resté affiché après l''arrêt.' }
    Write-Host 'Arrêtée : aucun examen affiché.'
    [void] (Read-Page "document.querySelector('#stopped .again').click()")
    Wait-Page "document.getElementById('exam').checkVisibility()" "l'écran Examen"

    $before = Read-Page "document.getElementById('total').textContent"
    [void] (Read-Page "document.querySelector('#rows input').click()")
    Wait-Page "document.getElementById('total').textContent !== '$before'" 'un total sans la première ligne'
    Write-Host "Total : $before, puis $(Read-Page "document.getElementById('total').textContent") sans la première ligne."
    [void] (Read-Page "document.querySelector('#rows input').click()")
    Wait-Page "document.getElementById('total').textContent === '$before'" 'le premier total'

    # Une fenêtre de 1044 x 657 laisse 1028 x 618 à la page. À 150 %, ces mesures sont
    # celles d'avant l'agrandissement, ou les points de l'écran : 1012 x 600 / 1,5.
    $sizes = @(
        @{ name = '1044x657'; width = 1028; height = 618; scale = 1 }
        @{ name = '1044x657-a-150'; width = 1028; height = 618; scale = 1.5 }
        @{ name = '1044x657-points-a-150'; width = 685; height = 406; scale = 1.5 }
    )
    # Bouton par écran : cinq dans l'examen, un pour les autres.
    foreach ($screen in 'exam', 'worst', 'working', 'stopped', 'refused') {
        if ($screen -eq 'worst') { [void] (Read-Page $worst) }
        elseif ($screen -ne 'exam') { [void] (Read-Page "show('$screen')") }
        foreach ($size in $sizes) {
            foreach ($theme in 'light', 'dark') {
                [void] (Invoke-Page 'Emulation.setDeviceMetricsOverride' @{ width = $size.width; height = $size.height; deviceScaleFactor = $size.scale; mobile = $false })
                [void] (Invoke-Page 'Emulation.setEmulatedMedia' @{ features = @(@{ name = 'prefers-color-scheme'; value = $theme }) })
                $seen = Read-Page $defects
                if ($Images) {
                    [void] (New-Item -ItemType Directory -Force $Images)
                    $image = (Invoke-Page 'Page.captureScreenshot' @{ format = 'png' }).data
                    [System.IO.File]::WriteAllBytes((Join-Path (Resolve-Path $Images) "$screen-$($size.name)-$theme.png"), [Convert]::FromBase64String($image))
                }
                $where = "$screen, $($size.name), $theme"
                if ($seen.found.Count) { throw "$where : $($seen.found -join ' ; ')" }
                $buttons = $screen -in 'exam', 'worst' ? 5 : 1
                if ($seen.texts -lt 3 -or $seen.buttons -ne $buttons) { throw "$where : $($seen.texts) textes et $($seen.buttons) boutons seulement." }
                Write-Host "$where : $($seen.texts) textes entiers, $($seen.buttons) boutons visibles."
            }
        }
    }

    if (-not $process.CloseMainWindow()) { throw 'La fenêtre refuse de se fermer.' }
    if (-not $process.WaitForExit(20000)) { throw 'La démonstration tourne encore après la fermeture.' }
    if ($process.ExitCode -ne 0) { throw "Code de sortie : $($process.ExitCode)." }
    Write-Host 'Fermée proprement.'
}
finally {
    if ($elevated) { Remove-ItemProperty -Path $policy -Name 'demo.exe' }
    if ($script:socket) { $script:socket.Dispose() }
    # Fermée d'abord : c'est elle qui retire ses fichiers d'exemple.
    if (-not $process.HasExited -and -not ($process.CloseMainWindow() -and $process.WaitForExit(20000))) { $process.Kill($true) }
}
