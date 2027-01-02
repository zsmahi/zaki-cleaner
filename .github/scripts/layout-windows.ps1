#Requires -Version 7
<#
Essaie les écrans de la démonstration, qui n'utilise que ses propres fichiers :
en français et en anglais, petite fenêtre, affichage à 150 %, texte à 200 %, clair, sombre et contrastes élevés, tout au clavier, « Analyser », « Arrêter », et la boîte de
suppression, toujours abandonnée. « Supprimer définitivement » n'est activé que sur le
runner GitHub, jamais sur un poste de travail.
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

# Une vraie touche Entrée ; -Held : la répétition d'une touche maintenue.
function Send-Enter([switch] $Held) {
    $key = @{ key = 'Enter'; code = 'Enter'; windowsVirtualKeyCode = 13 }
    [void] (Invoke-Page 'Input.dispatchKeyEvent' ($key + @{ type = 'keyDown'; text = "`r"; autoRepeat = [bool] $Held }))
    if (-not $Held) { [void] (Invoke-Page 'Input.dispatchKeyEvent' ($key + @{ type = 'keyUp' })) }
}

# Une vraie touche, avec ou sans Maj ; -Held : la répétition d'une touche maintenue.
function Send-Key([string] $Name, [switch] $Shift, [switch] $Held) {
    $key = @{
        Tab = @{ key = 'Tab'; code = 'Tab'; windowsVirtualKeyCode = 9 }
        Escape = @{ key = 'Escape'; code = 'Escape'; windowsVirtualKeyCode = 27 }
        Space = @{ key = ' '; code = 'Space'; windowsVirtualKeyCode = 32 }
    }[$Name]
    $down = $key + @{ type = 'rawKeyDown'; modifiers = $Shift ? 8 : 0; autoRepeat = [bool] $Held }
    if ($Name -eq 'Space') { $down.type = 'keyDown'; $down.text = ' ' }
    [void] (Invoke-Page 'Input.dispatchKeyEvent' $down)
    if (-not $Held) { [void] (Invoke-Page 'Input.dispatchKeyEvent' ($key + @{ type = 'keyUp' })) }
}

# Ouvre la boîte de la dernière ligne, au clavier. « Annuler » y est sélectionné.
function Open-Box {
    [void] (Read-Page "[...document.querySelectorAll('.open-deletion')].at(-1).focus()")
    Send-Enter
    Wait-Page "document.getElementById('deletion').open" 'la boîte de suppression'
    if (-not (Read-Page "document.activeElement.id === 'keep'")) { throw '« Annuler » n''est pas sélectionné.' }
    $script:plan = Read-Page 'deleting'
    if ((Get-Listed) -eq 0) { throw 'La boîte ne tient aucun plan.' }
}

# Combien de fichiers Rust connaît sous l'identifiant du dernier plan montré.
function Get-Listed { Read-Page "invoke('files', { plan: $script:plan, from: 0 }).then(({ total }) => total)" }

# Rust a oublié le plan, et avec lui le verrou : la page ne fait pas que fermer la boîte.
function Assert-Abandoned([string] $What) {
    if ((Get-Listed) -ne 0) { throw "$What : le plan n'est pas abandonné." }
}

function Assert-Box([bool] $Open, [string] $What) {
    Start-Sleep -Milliseconds 200
    if ((Read-Page "document.getElementById('deletion').open") -ne $Open) { throw "Boîte de suppression : $What." }
}

function Wait-Page([string] $Expression, [string] $What) {
    $deadline = (Get-Date).AddSeconds(30)
    while (-not (Read-Page $Expression)) {
        if ((Get-Date) -gt $deadline) { throw "Attendu en vain : $What." }
        Start-Sleep -Milliseconds 50
    }
}

# Choisit la langue, comme à la main : la page repart de l'accueil.
function Set-Language([string] $Code) {
    if ((Read-Page 'document.documentElement.lang') -eq $Code) { return }
    Restart-Page "document.querySelector('#language [lang=$Code]').click()"
    if ((Read-Page 'document.documentElement.lang') -ne $Code) { throw "La page n'est pas passée en « $Code »." }
}

function Restart-Page([string] $How) {
    [void] (Read-Page "window.before = 1; $How; 0")
    $deadline = (Get-Date).AddSeconds(30)
    while ($true) {
        # Entre deux pages, une lecture peut échouer : elle est refaite.
        try { if (Read-Page "!window.before && document.readyState === 'complete' && !document.body.inert && document.activeElement.id === 'analyse'") { break } } catch { }
        if ((Get-Date) -gt $deadline) { throw 'La page ne revient pas à l''accueil.' }
        Start-Sleep -Milliseconds 50
    }
    # Les textes que l'essai pose lui-même, dans la langue de la page.
    [void] (Read-Page "window.L = (fr, en) => (document.documentElement.lang === 'fr' ? fr : en); 0")
}

# « Analyser » pressé avant que la page soit prête : rien ne part, et rien n'est perdu ensuite.
# La réponse de Rust à « stop » est retenue pendant le clic.
function Test-EarlyClick {
    [void] (Invoke-Page 'Page.enable')
    $hold = (Invoke-Page 'Page.addScriptToEvaluateOnNewDocument' @{ source = @'
const real = window.fetch;
window.fetch = async (url, ...rest) => {
  if (String(url).endsWith("/stop") && !window.release) await new Promise((release) => (window.release = release));
  return real(url, ...rest);
};
'@ }).identifier
    [void] (Read-Page 'window.before = 1; setTimeout(() => location.reload()); 0')
    $deadline = (Get-Date).AddSeconds(30)
    while ($true) {
        try { if (Read-Page '!window.before && !!window.release') { break } } catch { }
        if ((Get-Date) -gt $deadline) { throw 'La page n''a pas demandé « stop ».' }
        Start-Sleep -Milliseconds 50
    }
    $at = Read-Page "(({ x, y, width, height }) => ({ x: x + width / 2, y: y + height / 2 }))(document.getElementById('analyse').getBoundingClientRect())"
    foreach ($type in 'mousePressed', 'mouseReleased') {
        [void] (Invoke-Page 'Input.dispatchMouseEvent' @{ type = $type; x = $at.x; y = $at.y; button = 'left'; clickCount = 1 })
    }
    Start-Sleep -Milliseconds 300
    $early = Read-Page "document.getElementById('working').checkVisibility()"
    [void] (Invoke-Page 'Page.removeScriptToEvaluateOnNewDocument' @{ identifier = $hold })
    [void] (Read-Page 'release(); 0')
    if ($early) { throw '« Analyser » a répondu avant que la page soit prête.' }
    Wait-Page "!document.body.inert && document.activeElement.id === 'analyse'" 'l''accueil, après un clic trop tôt'
    [void] (Read-Page "window.L = (fr, en) => (document.documentElement.lang === 'fr' ? fr : en); 0")
    Write-Host 'Clic avant la fin du chargement : sans effet.'
}

# Le pire cas : tailles minimales, réserves et problèmes affichés, autres écrans.
$worst = @'
(() => {
  // Les cartes de navigateur, que ce monde d'exemple n'a pas.
  const phrase = L("12\u00a0profils. Copies de pages et d'images gardées pour aller plus vite. Vos mots de passe, favoris, historique et sites connectés ne changent pas. Les sites seront un peu plus lents à la première visite.", "12\u00a0profiles. Copies of pages and images kept to go faster. Your passwords, bookmarks, history and signed-in sites do not change. Sites will be a little slower on the first visit.");
  document.getElementById("rows").append(
    row({ rule: "edge.cache", name: L("Cache d'Edge", "Edge cache"), phrase, size: L("1023\u00a0Mo", "1023\u00a0MB"), atLeast: true, available: true, alert: L("1 profil rangé ailleurs, laissé tel quel.", "Stored elsewhere by the EDGE_USER_DATA_DIR setting: left as it is.") }),
    row({ rule: "chrome.cache", name: L("Cache de Chrome", "Chrome cache"), available: false, alert: L("Chrome est ouvert, peut-être sans fenêtre visible. Quittez-le, en confirmant s'il vous le demande, puis cliquez sur « Analyser à nouveau ».", "Chrome is open, perhaps with no visible window. Close it completely, confirming if it asks you to, then click “Scan again”.") }),
  );
  const band = document.createElement("span");
  band.dataset.rule = "edge.cache";
  band.style.flexGrow = 0.2;
  document.getElementById("bar").append(band);
  for (const size of document.querySelectorAll(".size, #held")) if (size.textContent) size.textContent = L("1023\u00a0Mo au moins", "at least 1023\u00a0MB");
  document.getElementById("total").textContent = L("1023\u00a0Mo", "1023\u00a0MB");
  document.getElementById("least").hidden = false;
  document.getElementById("see").textContent = L("Voir les 1\u00a0234\u00a0567\u00a0fichiers", "See the 1,234,567\u00a0files");
  for (const element of document.querySelectorAll(".attention, #other-disk, #issues, .message")) element.hidden = false;
  for (const element of document.querySelectorAll(".message")) element.textContent = L("Le dossier des fichiers mis de côté ne peut pas être utilisé. Aucun fichier n'a été touché.", "The folder of the files set aside cannot be used. No file was touched.");
  document.getElementById("other-disk").textContent = L("12\u00a0fichiers sur un autre disque : pas proposés.", "12\u00a0files on another disk: not offered.");
  const issues = document.getElementById("issues");
  issues.open = true;
  issues.querySelector("summary").textContent = L("51 éléments n'ont pas pu être vérifiés : ils ne sont pas proposés.", "51 items could not be checked: they are not offered.");
  issues.querySelector("ul").innerHTML = "<li>C:\\" + "dossier-sans-espace".repeat(12) + L(" : accès refusé", ": access denied") + "</li>";
})()
'@

# Une liste de plusieurs pages : noms sans espace, balises, notes.
$longList = @'
(() => {
  document.getElementById("list-title").textContent = L("Fichiers à mettre de côté", "Files to set aside");
  document.getElementById("list-sizes").hidden = false;
  const data = { name: "<b>" + "nom-sans-espace".repeat(20), folder: "C:\\" + "dossier-sans-espace".repeat(20), size: L("1023\u00a0Mo", "1023\u00a0MB"), note: L("Un autre fichier a pris sa place. Il reste de côté.", "Another file has taken its place. It stays set aside.") };
  document.getElementById("list").replaceChildren(file(data), file({ ...data, note: null }), file({ ...data, size: null }), file({ ...data, folder: null }));
  document.getElementById("shown").textContent = L("200 sur 1 394", "200 of 1,394");
  document.getElementById("next").hidden = false;
  show("files");
  if (document.querySelector("#list b")) throw new Error("un nom de fichier a été lu comme du HTML");
})()
'@

# Le rapport le plus chargé.
$longReport = @'
tell({
  title: L("Mise de côté incomplète", "Not everything was set aside"), size: L("1023\u00a0Mo au moins", "at least 1023\u00a0MB"), done: L("1\u00a0393\u00a0fichiers mis de côté", "1,393\u00a0files set aside"), others: 1234,
  stopped: L("Tout s'est arrêté : accès refusé (os error 5).", "Everything stopped: access denied (code 5)."),
  reasons: [{ text: L("3\u00a0fichiers : un programme les utilise. Ils restent à leur place.", "3\u00a0files: a program is using them. They stay in place."), problem: true }, { text: L("1\u00a0fichier : à vérifier à la main : C:\\", "1\u00a0file: check it by hand: C:\\") + "dossier-sans-espace".repeat(12), problem: false }],
  unrecorded: L("Cette opération n'a pas pu être notée dans l'historique : accès refusé (os error 5).", "This operation could not be recorded in the history: access denied (code 5)."),
}, "cleaning", t("report.later"))
'@

# « Mis de côté », avec un problème annoncé et détaillé.
$longAside = @'
here = "aside";
show("aside");
held({
  aside: { size: L("1023\u00a0Mo au moins", "at least 1023\u00a0MB"), rows: [{ id: "1", date: 1754000000000, files: L("11\u00a0394\u00a0fichiers", "11,394\u00a0files"), size: L("1023\u00a0Mo au moins", "at least 1023\u00a0MB"), restorable: true, listed: true, deletable: true, problem: L("3\u00a0fichiers à vérifier : voir la liste.", "3\u00a0files to check: see the list.") },
    { id: "2", date: 1753000000000, files: L("9\u00a0fichiers", "9\u00a0files"), size: L("1023\u00a0Mo", "1023\u00a0MB"), restorable: false, deletable: true, listed: true, problem: L("Une partie du cache de Chrome a déjà été supprimée. Le reste ne peut plus être remis en place ; vous pouvez le supprimer.", "Part of the Chrome cache has already been deleted. The rest can no longer be put back; you can delete it.") }] },
  attention: true, alerts: [L("Fichier introuvable après un arrêt : C:\\", "File not found after an interruption: C:\\") + "dossier-sans-espace".repeat(9)],
})
'@

# L'historique, avec tout ce qu'une ligne peut dire.
$longHistory = @'
(() => {
  go("aside");
  reach("history", "aside");
  text($("past-state"), "");
  const space = L("Espace libéré noté : environ 1023\u00a0Mo. 11\u00a0394\u00a0fichiers non mesurés.", "Freed space recorded: about 1023\u00a0MB. 11,394\u00a0files not measured.");
  past({ freed: space + L(" Une mise de côté illisible n'est pas comptée.", " One unreadable set-aside is not counted."), runs: [
    { date: 1754000000000, files: L("1\u00a0234\u00a0567\u00a0fichiers mis de côté", "1,234,567\u00a0files set aside"), dated: [
      { date: 1754100000000, text: L("11\u00a0394 supprimés. ", "11,394 deleted. ") + space },
      { date: 1754200000000, text: L("151 remis en place.", "151 put back.") },
      { date: 1754300000000, text: L("suppression commencée, sans fin notée. Nombre de fichiers et espace libéré : inconnus.", "deletion started, no end recorded. Number of files and freed space: unknown.") },
      { date: null, text: L("39 supprimés. Espace libéré : inconnu.", "39 deleted. Freed space: unknown.") },
    ], now: [L("4 encore de côté.", "4 still set aside."), L("3 à vérifier, dans « Mis de côté ».", "3 to check, in “Set aside”."), L("2 restés à leur place.", "2 left in place.")] },
    { date: null, files: null, dated: [], now: [L("Liste illisible : ces fichiers ne sont pas touchés. Ils sont dans C:\\", "List unreadable: these files are not touched. They are in C:\\") + "dossier-sans-espace".repeat(9)] },
  ] });
})()
'@

# Le rapport de problème, avec une ligne de chaque longueur. « Copier » échoue : le texte est alors
# sélectionné, et rien n'est mis dans le presse-papiers.
$longProblem = @'
(async () => {
  document.querySelector('#refused .tell-problem').focus();
  await openProblem();
  $("problem-text").textContent += L("\n  problème vu, impossible de savoir si le navigateur est ouvert, renommage impossible : 11 394", "\n  problem seen, cannot tell whether the browser is open, cannot rename: 11,394").repeat(12);
  const real = navigator.clipboard.writeText;
  navigator.clipboard.writeText = () => Promise.reject(new Error("essai"));
  await copyProblem();
  navigator.clipboard.writeText = real;
  const told = $("copied").textContent === t("problem.by_hand");
  if (!told || getSelection().toString().trim() !== $("problem-text").textContent) throw new Error("copie impossible : texte pas sélectionné en entier");
  getSelection().removeAllRanges();
})()
'@

# La boîte de suppression la plus chargée, au-dessus de « Mis de côté ». Aucun plan derrière.
$longBox = @'
(() => {
  document.getElementById("deletion-title").textContent = L("Supprimer définitivement 11\u00a0394\u00a0fichiers (1023\u00a0Mo au moins sur le disque)\u00a0?", "Permanently delete 11,394\u00a0files (at least 1023\u00a0MB on disk)?");
  document.getElementById("deletion-from").textContent = L("Mis de côté le 30 septembre 2025 à 10:00\u00a0: Fichiers temporaires, Paquets gardés par npm.", "Set aside on 30 September 2025 at 10:00: Temporary files, Packages kept by npm.");
  text(document.getElementById("deletion-linked"), L("12\u00a0fichiers existent aussi ailleurs : les supprimer ne libère rien.", "12\u00a0files also exist elsewhere: deleting them frees nothing."));
  text(document.getElementById("deletion-excluded"), L("3\u00a0fichiers introuvables, illisibles ou remplacés ne seront pas supprimés.", "3\u00a0files that are missing, unreadable or replaced will not be deleted."));
  text(document.getElementById("deletion-condemned"), L("Ce qui reste d'un cache de navigateur ne pourra plus être remis en place.", "It will no longer be possible to put back what remains of a browser cache."));
  document.getElementById("deletion-condemned").parentElement.hidden = false;
  document.getElementById("modified-title").textContent = L("2\u00a0fichiers modifiés depuis l’analyse\u00a0:", "2\u00a0files changed since the scan:");
  const data = { name: "<b>" + "nom-sans-espace".repeat(20), folder: "C:\\" + "dossier-sans-espace".repeat(20), size: L("1023\u00a0Mo", "1023\u00a0MB"), note: null };
  document.getElementById("modified").replaceChildren(file(data), file(data));
  document.getElementById("deletion-files").hidden = false;
  document.getElementById("deletion-all").hidden = document.getElementById("deletion-more").hidden = true;
  document.getElementById("deletion-see").textContent = L("Voir les 11\u00a0394\u00a0fichiers", "See the 11,394\u00a0files");
  document.getElementById("deletion-see").hidden = false;
  if (!document.getElementById("deletion").open) document.getElementById("deletion").showModal();
  document.getElementById("keep").focus();
})()
'@

# Tout texte et tout bouton visibles tiennent dans leur zone, sans défilement de côté ;
# chaque bouton est entier dans la fenêtre sans rien faire défiler.
$defects = @'
(() => {
  const found = [];
  const page = document.documentElement;
  const inside = (box, zone) => box.left >= zone.left - 1 && box.right <= zone.right + 1;
  // À la plus petite taille, la page entière défile, de haut en bas seulement.
  if (page.scrollWidth > innerWidth || (innerHeight > 260 && page.scrollHeight > innerHeight)) found.push("la page défile");
  const brand = document.querySelector(".brand"), name = document.createRange();
  name.selectNodeContents(brand);
  if (brand.textContent !== "Zaki Cleaner" || name.getClientRects().length !== 1 || brand.scrollWidth > brand.clientWidth) found.push("nom de l'application coupé");
  let texts = 0, buttons = 0;
  for (const zone of document.querySelectorAll(".zone, #notice, nav, dialog")) {
    if (!zone.checkVisibility()) continue;
    zone.scrollTop = 0;
    if (zone.scrollWidth > zone.clientWidth) found.push("une zone défile de côté");
    const limits = zone.getBoundingClientRect();
    const walker = document.createTreeWalker(zone, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const node = walker.currentNode;
      if (!node.data.trim() || !node.parentElement.checkVisibility() || node.parentElement.matches(".unseen")) continue;
      texts++;
      const range = document.createRange();
      range.selectNodeContents(node);
      const box = range.getBoundingClientRect(), parent = node.parentElement.getBoundingClientRect();
      if (!inside(box, limits) || !inside(box, parent)) found.push("texte coupé : " + node.data.trim());
      // Le rapport de problème est un seul texte de plusieurs lignes : haut, mais jamais étroit.
      const column = node.parentElement.matches("pre") ? box.width < 200 : box.height > 2 * box.width && box.height > 60;
      if (column) found.push("texte en colonne : " + node.data.trim());
    }
    for (const button of zone.querySelectorAll("button, input")) {
      if (!button.checkVisibility()) continue;
      buttons += button.type === "button";
      // Dans une ligne de la liste, un bouton peut demander de défiler.
      if (button.closest(".held") || innerHeight < 360) button.scrollIntoView({ block: "nearest" });
      const box = button.getBoundingClientRect();
      if (!inside(box, limits) || (button.type === "button" && (box.top < 0 || box.bottom > innerHeight))) found.push("bouton hors de vue : " + (button.textContent || button.value));
      if (box.height < 24) found.push("cible trop petite : " + (button.textContent || button.value));
    }
  }
  return { found, texts, buttons };
})()
'@

# Contrastes : 4,5 pour 1 pour un texte ; 3 pour 1 pour une icône, une case, l'anneau, la barre.
$contrasts = @'
(() => {
  const rgb = (color) => (color.match(/[\d.]+/g) ?? [0, 0, 0, 0]).map(Number);
  const light = (color) => {
    const [r, g, b] = rgb(color).map((v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const behind = (element) => {
    for (; element; element = element.parentElement) {
      const color = getComputedStyle(element).backgroundColor;
      if (rgb(color)[3] !== 0) return color;
    }
    return "rgb(255, 255, 255)";
  };
  const found = [];
  let checked = 0;
  const check = (what, color, back, least) => {
    const [a, b] = [light(color), light(back)].sort((x, y) => y - x);
    const ratio = (a + 0.05) / (b + 0.05);
    checked++;
    if (ratio < least) found.push(`${what} : ${ratio.toFixed(2)}`);
  };
  const seen = (selector) => [...document.querySelectorAll(selector)].filter((e) => e.checkVisibility());
  for (const element of seen("body *")) {
    const words = [...element.childNodes].some((n) => n.nodeType === 3 && n.data.trim());
    if (words && !element.matches(".icon")) check("texte « " + element.textContent.trim().slice(0, 30) + " »", getComputedStyle(element).color, behind(element), 4.5);
  }
  for (const icon of seen(".icon")) check("icône", getComputedStyle(icon).color, behind(icon), 3);
  // En contrastes élevés, la case est entièrement dessinée par le système.
  if (!matchMedia("(forced-colors: active)").matches) for (const box of seen("input:enabled")) check("case", getComputedStyle(box).accentColor, behind(box), 3);
  for (const arc of seen(".arc")) check("anneau", getComputedStyle(arc).stroke, behind(arc.ownerSVGElement.parentElement), 3);
  for (const band of seen("#bar span")) check("bande", getComputedStyle(band).backgroundColor, behind(document.getElementById("exam")), 3);
  return { found, checked };
})()
'@

# Les textes d'un élément, bout à bout, tels que l'arbre d'accessibilité les donne.
function Get-Words($Node, [hashtable] $ById) {
    if ($Node['role']?.value -eq 'StaticText') { return "$($Node['name']?.value)" }
    -join @(foreach ($id in @($Node['childIds'])) { if ($id -and $ById.ContainsKey($id)) { Get-Words $ById[$id] $ById } })
}

# Boutons, cases et dépliants visibles que Tab n'atteint pas, et noms absents pour le Narrateur.
function Test-Keyboard([string] $Screen) {
    $wanted = Read-Page @'
(() => {
  const box = document.querySelector("dialog[open]");
  window.wanted = new Set([...(box ?? document).querySelectorAll("button:enabled, input:enabled, summary")].filter((e) => e.checkVisibility()));
  document.activeElement.blur();
  return wanted.size;
})()
'@
    foreach ($i in 1..($wanted + 8)) {
        Send-Key Tab
        [void] (Read-Page 'wanted.delete(document.activeElement)')
    }
    $missed = Read-Page "[...wanted].map((e) => e.textContent || e.id).join(' ; ')"
    if ($missed) { throw "$Screen : hors d'atteinte au clavier : $missed" }
    $tree = (Invoke-Page 'Accessibility.getFullAXTree').nodes
    $nodes = $tree | Where-Object { -not $_['ignored'] }
    $temporary = Read-Page "L('Fichiers temporaires', 'Temporary files')"
    $controls = $nodes | Where-Object { $_['role'] -and $_['role'].value -in 'button', 'checkbox', 'dialog', 'progressbar', 'heading' }
    if (-not $controls) { throw "$Screen : aucun nom lu." }
    if ($Screen -eq 'exam' -and -not ($controls | Where-Object { $_['role'].value -eq 'checkbox' -and $_['name']?.value -eq $temporary })) { throw "$Screen : carte « $temporary » absente." }
    foreach ($node in $controls) {
        if (-not "$($node['name']?.value)".Trim()) { throw "$Screen : un élément « $($node['role'].value) » n'a pas de nom." }
        # Une carte se lit avec sa taille.
        if ($node['role'].value -eq 'checkbox' -and $Screen -eq 'exam' -and $node['name'].value -eq $temporary -and "$($node['description']?.value)" -notmatch '\d+.[KMG]?[oB]') { throw "$Screen : taille non lue : $($node['description']?.value)" }
    }
    $byId = @{}
    foreach ($node in $tree) { $byId[$node.nodeId] = $node }
    if ($Screen -eq 'exam') {
        $words = Get-Words $tree[0] $byId
        if ($words -notmatch 'sur le disque\s+à mettre de côté|of disk space\s+to set aside') { throw "$Screen : total mal lu : $words" }
    }
    # Une ligne de fichier se lit avec une pause entre le nom, la taille, le dossier et la note :
    # collés, « a.tmp » de « 15 o » s'entendrait « a.tmp15 o ».
    if ($Screen -in 'files', 'box') {
        $lines = @(Read-Page "[...document.querySelectorAll('.listing li')].filter((e) => e.checkVisibility() && (!document.querySelector('dialog[open]') || e.closest('dialog'))).map((e) => [...e.querySelectorAll('.name, .size, small, .alert :last-child')].map((part) => part.textContent).filter(Boolean).join(', '))")
        $said = @($nodes | Where-Object { $_['role']?.value -eq 'listitem' } | ForEach-Object { (Get-Words $_ $byId) -replace '\s+', ' ' })
        if (-not $lines) { throw "$Screen : aucune ligne à lire." }
        foreach ($line in $lines) {
            if (($line -replace '\s+', ' ') -notin $said) { throw "$Screen : ligne mal lue. Attendu : $line. Lu : $($said -join ' | ')" }
        }
        Write-Host "$Screen : $($lines.Count) lignes de fichiers lues sans mots collés."
    }
    Write-Host "$Screen : $wanted éléments atteints au clavier, $(@($controls).Count) noms lus."
}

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
try { $process = Start-Process -FilePath $Demo -ArgumentList 'sans-navigateurs' -PassThru }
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
    Wait-Page "document.readyState === 'complete' && document.getElementById('notice')?.textContent.match(/^D[ée]monstration/)" 'le bandeau de la démonstration'

    Set-Language 'fr'
    Test-EarlyClick

    # L'accueil, et rien d'autre tant que rien n'est demandé.
    Wait-Page "document.getElementById('held').checkVisibility()" 'les fichiers déjà mis de côté'
    Start-Sleep -Seconds 1
    if (-not (Read-Page "document.getElementById('home').checkVisibility() && document.getElementById('seen').textContent === ''")) { throw 'Une analyse a commencé toute seule.' }
    if (-not (Read-Page "document.activeElement.id === 'analyse'")) { throw '« Analyser » n''est pas sélectionné.' }
    $ring = Read-Page "({ free: document.getElementById('free').textContent, capacity: document.getElementById('capacity').textContent, disk: document.getElementById('disk').textContent, used: parseFloat(document.getElementById('used').getAttribute('stroke-dasharray')) })"
    $drive = [System.IO.DriveInfo]::new([System.IO.Path]::GetTempPath())
    $used = 100 * (1 - $drive.AvailableFreeSpace / $drive.TotalSize)
    if ([Math]::Abs($ring.used - $used) -gt 5) { throw "L'anneau montre $($ring.used) % occupés, Windows $used %." }
    if (-not (Read-Page "document.getElementById('reminder').checkVisibility() && !document.querySelector('#reminder *')")) { throw 'Le rappel n''est pas une simple phrase visible.' }
    Write-Host "Accueil : aucune analyse, « Analyser » sélectionné. $($ring.disk) $($ring.free) $($ring.capacity)."
    Send-Enter
    Wait-Page "/[1-9]/.test(document.getElementById('seen').textContent)" "l'avancement"
    Write-Host "Pendant l'analyse : $(Read-Page "document.getElementById('rule').textContent + ', ' + document.getElementById('seen').textContent")."
    [void] (Read-Page "document.getElementById('stop').focus()")
    Send-Enter
    Wait-Page "document.getElementById('home').checkVisibility() && document.activeElement.id === 'analyse'" "le retour à l'accueil"
    Send-Enter -Held
    Start-Sleep -Milliseconds 500
    if (-not (Read-Page "document.getElementById('home').checkVisibility()")) { throw 'Entrée maintenue a relancé l''analyse.' }
    Write-Host 'Arrêtée : retour à l''accueil, aucun examen affiché.'
    # L'analyse se termine pendant que « Mis de côté » est affiché : elle ne prend pas sa place.
    # « Analyser » pressé avant la réponse de l'accueil : « Mis de côté » n'est pas dit vide. Rust
    # peut répondre aux deux dans un ordre ou dans l'autre.
    [void] (Read-Page "held({}); void home(); document.getElementById('analyse').click(); document.getElementById('to-aside').click()")
    Wait-Page "document.getElementById('kept').checkVisibility()" 'les fichiers mis de côté, pendant l''analyse'
    if (Read-Page "document.getElementById('empty').checkVisibility()") { throw '« Mis de côté » est dit vide à tort.' }
    Wait-Page "document.getElementById('total').textContent !== '' && place.cleaning === 'exam'" 'la fin de l''analyse'
    if (-not (Read-Page "document.getElementById('aside').checkVisibility() && !document.getElementById('exam').checkVisibility()")) { throw 'L''analyse a remplacé « Mis de côté ».' }
    [void] (Read-Page "document.getElementById('to-cleaning').click()")
    Wait-Page "document.getElementById('exam').checkVisibility()" "l'écran Examen"
    if (-not (Read-Page "document.querySelectorAll('#bar span').length === document.querySelectorAll('#rows input:checked').length")) { throw 'La barre ne suit pas les cartes cochées.' }
    # Un risque moyen attend un choix ; ce choix reste quand la langue change, comme une case décochée.
    $models = 'document.querySelector("#rows input[value=''whisper.models'']")'
    if (Read-Page "$models.checked || $models.disabled") { throw 'Les modèles sont cochés d''avance, ou ne se cochent pas.' }

    $before = Read-Page "document.getElementById('total').textContent"
    [void] (Read-Page "document.querySelector('#rows input').click()")
    Wait-Page "document.getElementById('total').textContent !== '$before'" 'un total sans la première ligne'
    Write-Host "Total : $before, puis $(Read-Page "document.getElementById('total').textContent") sans la première ligne."
    if (-not (Read-Page "document.querySelectorAll('#bar span').length === document.querySelectorAll('#rows input:checked').length")) { throw 'La barre garde une carte décochée.' }
    [void] (Read-Page "document.querySelector('#rows input').click()")
    Wait-Page "document.getElementById('total').textContent === '$before'" 'le premier total'

    # La liste complète : autant de fichiers qu'annoncé, puis retour au bouton qui l'a ouverte.
    $count = Read-Page "document.getElementById('see').textContent.replace(/\D/g, '')"
    [void] (Read-Page "document.getElementById('see').focus()")
    Send-Enter
    Wait-Page "document.getElementById('files').checkVisibility() && document.querySelectorAll('#list li').length === $count" 'la liste complète'
    [void] (Read-Page "document.getElementById('back').click()")
    if (-not (Read-Page "document.getElementById('exam').checkVisibility() && document.activeElement.id === 'see'")) { throw 'La liste ne ramène pas à l''examen.' }
    Write-Host "Liste complète : $count fichiers."

    # Entrée maintenue sur « Continuer » : la confirmation s'ouvre, et rien n'est approuvé.
    [void] (Read-Page "document.getElementById('go').focus()")
    Send-Enter
    Wait-Page "document.getElementById('confirm').checkVisibility()" 'la confirmation'
    foreach ($i in 1..5) { Send-Enter -Held }
    [void] (Read-Page "document.getElementById('move').focus()")
    foreach ($i in 1..5) { Send-Enter -Held }
    Start-Sleep -Milliseconds 500
    if (-not (Read-Page "document.getElementById('confirm').checkVisibility() && frozen !== null")) { throw 'Entrée maintenue a approuvé le plan.' }
    $script:plan = Read-Page 'frozen'
    if ((Get-Listed) -ne $count) { throw 'La confirmation ne tient pas le plan montré.' }
    [void] (Read-Page "document.getElementById('to-aside').click()")
    if (Read-Page "frozen !== null || place.cleaning !== 'exam'") { throw 'Quitter la confirmation n''abandonne pas le plan.' }
    Assert-Abandoned 'Quitter la confirmation'
    [void] (Read-Page "document.getElementById('to-cleaning').click()")
    Write-Host 'Confirmation : Entrée maintenue ignorée, quitter abandonne.'

    # Un vrai double-clic sur « Analyser » ne tombe pas sur « Arrêter » ; F5 ne recharge pas.
    [void] (Read-Page "go('cleaning'); show('home'); window.marker = 1")
    $at = Read-Page "(({ x, y, width, height }) => ({ x: x + width / 2, y: y + height / 2 }))(document.getElementById('analyse').getBoundingClientRect())"
    foreach ($n in 1, 2) {
        foreach ($type in 'mousePressed', 'mouseReleased') {
            [void] (Invoke-Page 'Input.dispatchMouseEvent' @{ type = $type; x = $at.x; y = $at.y; button = 'left'; clickCount = $n })
        }
    }
    foreach ($type in 'keyDown', 'keyUp') { [void] (Invoke-Page 'Input.dispatchKeyEvent' @{ type = $type; key = 'F5'; code = 'F5'; windowsVirtualKeyCode = 116 }) }
    if (-not (Read-Page "!dispatchEvent.call(document, new KeyboardEvent('keydown', { key: 'F5', cancelable: true }))")) { throw 'F5 recharge la page.' }
    Wait-Page "document.getElementById('exam').checkVisibility()" 'l''analyse, malgré le double-clic'
    if (-not (Read-Page 'window.marker === 1')) { throw 'La page a été rechargée.' }
    # Les deux gestes, sur un bouton d'essai : l'écran suivant n'a pas toujours un bouton au même
    # endroit, et le navigateur protège déjà Espace. Un vrai double-clic compte pour un clic ;
    # Espace relâché agit seulement là où il a été enfoncé.
    [void] (Read-Page "window.hits = 0; window.trial = document.createElement('button'); trial.textContent = 'essai'; trial.style.cssText = 'position: fixed; inset: 0 auto auto 0; width: 80px; height: 40px; z-index: 9'; trial.addEventListener('click', () => hits++); document.body.append(trial); 0")
    foreach ($n in 1, 2) {
        foreach ($type in 'mousePressed', 'mouseReleased') {
            [void] (Invoke-Page 'Input.dispatchMouseEvent' @{ type = $type; x = 40; y = 20; button = 'left'; clickCount = $n })
        }
    }
    $hits = Read-Page 'hits'
    if ($hits -ne 1) { throw "Un double-clic compte pour $hits clics." }
    $space = Read-Page "(() => { const send = (type, on) => on.dispatchEvent(new KeyboardEvent(type, { key: ' ', bubbles: true, cancelable: true })); send('keydown', trial); const same = send('keyup', trial); send('keydown', document.body); return { same, other: send('keyup', trial) }; })()"
    if (-not $space.same -or $space.other) { throw 'Espace agit sur un bouton où il n''a pas été enfoncé.' }
    [void] (Read-Page 'trial.remove()')
    Write-Host 'Double-clic et F5 : sans effet indésirable.'

    # Des lignes redessinées gardent la sélection ; « Actualiser » en retard ne cache pas
    # une opération commencée entre-temps.
    if (-not (Read-Page "(async () => { go('aside'); document.querySelector('#held-rows .see').focus(); const old = document.activeElement; await refresh(); return !old.isConnected && document.activeElement.matches('#held-rows .see'); })()")) { throw 'La sélection se perd quand les lignes sont redessinées.' }
    if (-not (Read-Page "(async () => { document.getElementById('reload').click(); show('moving'); await refresh(); await new Promise((done) => setTimeout(done, 300)); const stays = document.getElementById('moving').checkVisibility(); show('aside'); return stays; })()")) { throw '« Actualiser » a caché une opération en cours.' }

    # L'historique s'ouvre et se quitte au clavier ; la navigation ramène à la liste, jamais à lui.
    [void] (Read-Page "document.getElementById('to-history').focus()")
    Send-Enter
    Wait-Page "document.getElementById('history').checkVisibility() && document.querySelectorAll('#past-runs li').length > 0" 'l''historique'
    Write-Host "Historique : $(Read-Page "document.querySelector('#past-runs .past').innerText.replace(/\s+/g, ' ')")"
    [void] (Read-Page "document.getElementById('leave-history').focus()")
    Send-Enter
    if (-not (Read-Page "document.getElementById('aside').checkVisibility() && document.activeElement.id === 'to-history'")) { throw '« Retour » ne ramène pas au lien de l''historique.' }
    if (-not (Read-Page "(async () => { await openHistory(); go('cleaning'); go('aside'); return document.getElementById('aside').checkVisibility(); })()")) { throw 'La navigation ramène à l''historique.' }

    # Le rapport de problème : ouvert et quitté au clavier, copié tel qu'affiché. Le vrai
    # presse-papiers n'est écrit et lu que sur le runner jetable : ailleurs, c'est celui de
    # l'utilisateur, et un faux prend sa place.
    $runner = $env:GITHUB_ACTIONS -eq 'true' -and $env:RUNNER_ENVIRONMENT -eq 'github-hosted'
    if (-not $runner) { [void] (Read-Page "window.clip = null; navigator.clipboard.writeText = async (text) => { window.clip = text; }; 0") }
    [void] (Read-Page "document.querySelector('#aside .tell-problem').focus()")
    Send-Enter
    Wait-Page "document.getElementById('problem').checkVisibility()" 'le rapport de problème'
    $shown = Read-Page "document.getElementById('problem-text').textContent"
    if ($shown -notmatch '(?s)^Zaki Cleaner \d.*Dernière analyse : terminée\n  temp\.user : .*Mis de côté : ' -or $shown -match '[\\/]') { throw "Rapport de problème inattendu : $shown" }
    [void] (Read-Page "document.getElementById('copy').focus()")
    Send-Enter
    Wait-Page "document.getElementById('copied').textContent !== ''" 'la réponse de « Copier »'
    $said = Read-Page "document.getElementById('copied').textContent"
    if ($said -ne 'Copié.') { throw "« Copier » répond : $said" }
    $copied = $runner ? (Get-Clipboard -Raw) : (Read-Page 'window.clip')
    if (($copied -replace "`r`n", "`n").TrimEnd("`n") -cne $shown) { throw "Copié différent de l'affiché : $copied" }
    Write-Host "Rapport de problème copié tel qu'affiché, presse-papiers $($runner ? 'de Windows' : 'remplacé'), $($shown.Length) caractères :`n$shown"
    [void] (Read-Page "document.getElementById('leave-problem').focus()")
    Send-Enter
    if (-not (Read-Page "document.getElementById('aside').checkVisibility() && document.activeElement.matches('#aside .tell-problem')")) { throw '« Retour » ne ramène pas au lien du rapport de problème.' }

    # Il s'ouvre aussi depuis l'accueil et l'historique, et « Retour » y ramène.
    foreach ($from in 'home', 'history') {
        [void] (Read-Page ($from -eq 'home' ? "go('cleaning'); reach('home')" : "go('aside'); openHistory()"))
        if (-not (Read-Page "(() => { const link = document.querySelector('#$from .tell-problem'); link?.focus(); return Boolean(link) && document.activeElement === link; })()")) { throw "$from : pas de lien « Signaler un problème… »." }
        Send-Enter
        Wait-Page "document.getElementById('problem').checkVisibility()" "le rapport de problème depuis $from"
        [void] (Read-Page "document.getElementById('leave-problem').focus()")
        Send-Enter
        if (-not (Read-Page "document.getElementById('$from').checkVisibility() && document.activeElement.matches('#$from .tell-problem')")) { throw "« Retour » ne ramène pas au lien de $from." }
    }
    [void] (Read-Page "place.cleaning = 'exam'; go('aside')")

    # `close` arrive parfois une demi-seconde après la fermeture. L'abandon ne l'attend pas, et
    # celui d'une boîte précédente n'abandonne pas la suivante.
    Open-Box
    if (Read-Page "document.getElementById('deletion').dispatchEvent(new Event('close')); deleting === null") { throw 'Une fermeture en retard abandonne la boîte suivante.' }
    if (-not (Read-Page "document.getElementById('deletion').dispatchEvent(new Event('cancel')); deleting === null")) { throw 'Échap n''abandonne pas tout de suite.' }
    [void] (Read-Page "document.getElementById('deletion').close()")
    Open-Box
    if (-not (Read-Page "document.getElementById('keep').click(); deleting === null")) { throw '« Annuler » n''abandonne pas tout de suite.' }

    # La boîte dit tout avant l'accord : combien, que c'est irréversible, chaque fichier
    # modifié par son nom, et la liste complète.
    Open-Box
    $said = Read-Page "document.getElementById('deletion').innerText"
    if ($said -notmatch '^Supprimer définitivement 18.fichiers \(\d.* sur le disque\).\?' -or $said -notmatch 'Impossible à récupérer ensuite') { throw "La boîte ne dit pas ce qu'elle supprime : $said" }
    $named = Read-Page "[...document.querySelectorAll('#modified .name')].filter((name) => name.checkVisibility()).map((name) => name.textContent).join(' ')"
    if ($named -ne 'ancien-00.tmp ancien-01.tmp') { throw "Fichiers modifiés mal nommés : $named." }
    [void] (Read-Page "document.getElementById('deletion-see').click()")
    Wait-Page "document.querySelectorAll('#deletion-list li').length === 18" 'la liste complète de la boîte'
    Send-Key Escape
    Assert-Box $false 'Échap n''abandonne pas'
    Assert-Abandoned 'Échap'
    [void] (Read-Page "go('cleaning')")
    Write-Host "Boîte : $named nommés, 18 fichiers listés, plan abandonné."

    # Une fenêtre de 1044 x 657 laisse 1028 x 618 à la page. À 150 %, ces mesures sont
    # celles d'avant l'agrandissement, ou les points de l'écran : 1012 x 600 / 1,5.
    $sizes = @(
        @{ name = '1044x657'; width = 1028; height = 618; scale = 1 }
        @{ name = '1044x657-a-150'; width = 1028; height = 618; scale = 1.5 }
        @{ name = '1044x657-points-a-150'; width = 685; height = 406; scale = 1.5 }
        # Le texte à 200 % de Windows agrandit toute la page : fenêtre d'ouverture, puis petite.
        @{ name = 'ouverture-texte-200'; width = 640; height = 309; scale = 2 }
        @{ name = '1044x657-texte-200'; width = 514; height = 309; scale = 2 }
        # La plus petite fenêtre permise (680 x 400).
        @{ name = 'minimum-texte-200'; width = 340; height = 200; scale = 2 }
    )
    # Une case décochée le reste quand la langue change.
    [void] (Read-Page "document.querySelector('#rows input').click()")
    [void] (Read-Page "$models.click()")
    foreach ($language in 'en', 'fr') {
        [void] (Invoke-Page 'Emulation.clearDeviceMetricsOverride')
        Set-Language $language
        [void] (Read-Page "document.getElementById('analyse').click()")
        Wait-Page "document.getElementById('exam').checkVisibility()" 'l''examen'
        if ($language -eq 'en') {
            if (Read-Page "document.querySelector('#rows input').checked") { throw 'Changer de langue a recoché une case.' }
            if (-not (Read-Page "$models.checked")) { throw 'Changer de langue a décoché les modèles.' }
            [void] (Read-Page "$models.click()")
            [void] (Read-Page "document.querySelector('#rows input').click()")
        }
        # Boutons par écran, avec les deux de la navigation et les deux langues.
        foreach ($screen in 'exam', 'worst', 'files', 'confirm', 'moving', 'report', 'home', 'aside', 'history', 'box', 'working', 'refused', 'problem') {
            if ($screen -eq 'worst') { [void] (Read-Page $worst) }
            elseif ($screen -eq 'files') { [void] (Read-Page $longList) }
            elseif ($screen -eq 'report') { [void] (Read-Page $longReport) }
            elseif ($screen -eq 'moving') { [void] (Read-Page "document.getElementById('moving-title').textContent = t('moving.aside'); document.getElementById('closing').textContent = t('moving.closing'); document.getElementById('moving-browsers').hidden = false; show('moving')") }
            elseif ($screen -eq 'aside') { [void] (Read-Page $longAside) }
            elseif ($screen -eq 'history') { [void] (Read-Page $longHistory) }
            elseif ($screen -eq 'box') { [void] (Read-Page "document.getElementById('leave-history').click()"); [void] (Read-Page $longBox) }
            elseif ($screen -eq 'problem') { [void] (Read-Page $longProblem) }
            elseif ($screen -eq 'refused') { [void] (Read-Page "go('cleaning'); refuse(t('refused.scan'), { message: L('Une autre fenêtre ou une commande zaki utilise les fichiers mis de côté. Aucun fichier n\'a été touché.', 'Another window or a zaki command is using the files set aside. No file was touched.'), details: [L('Fermez l\'autre fenêtre ou attendez la fin de la commande, puis réessayez.', 'Close the other window or wait for the command to finish, then try again.')] })") }
            elseif ($screen -eq 'confirm') { [void] (Read-Page "document.getElementById('confirm-title').textContent = t('confirm.title', { files: L('11\u00a0394\u00a0fichiers', '11,394\u00a0files') }); document.getElementById('confirm-size').textContent = L('1023\u00a0Mo au moins', 'at least 1023\u00a0MB'); document.getElementById('confirm-see').textContent = t('see.many', { files: L('11\u00a0394\u00a0fichiers', '11,394\u00a0files') }); document.getElementById('confirm-moved').textContent = t('confirm.back'); document.getElementById('confirm-browsers').hidden = false; show('confirm')") }
            elseif ($screen -ne 'exam') { [void] (Read-Page "document.getElementById('deletion').close(); go('cleaning'); show('$screen')") }
            # Ce que mesurent les chiffres est dit une fois, près du total.
            if ($screen -in 'exam', 'files', 'confirm', 'report', 'aside', 'box') {
                $told = Read-Page "[...document.querySelectorAll('.unit, #list-sizes, #deletion-title')].filter((e) => e.checkVisibility() && (!document.querySelector('dialog[open]') || e.closest('dialog')) && /sur le disque|taille de chaque|disk space|on disk|size of each/.test(e.textContent)).length"
                if ($told -ne 1) { throw "$screen : la mesure des chiffres est dite $told fois." }
            }
            foreach ($size in $sizes) {
                foreach ($theme in 'light', 'dark', 'contrast') {
                    [void] (Invoke-Page 'Emulation.setDeviceMetricsOverride' @{ width = $size.width; height = $size.height; deviceScaleFactor = $size.scale; mobile = $false })
                    [void] (Invoke-Page 'Emulation.setEmulatedMedia' @{ features = @(@{ name = 'prefers-color-scheme'; value = $theme -eq 'light' ? 'light' : 'dark' }, @{ name = 'forced-colors'; value = $theme -eq 'contrast' ? 'active' : 'none' }) })
                    # Sans le bandeau de la démonstration, une fois sur trois : comme la vraie application.
                    [void] (Read-Page "document.getElementById('notice').hidden = $($theme -eq 'dark' ? 'true' : 'false')")
                    $seen = Read-Page $defects
                    $contrast = Read-Page $contrasts
                    if ($Images) {
                        [void] (New-Item -ItemType Directory -Force $Images)
                        $image = (Invoke-Page 'Page.captureScreenshot' @{ format = 'png' }).data
                        [System.IO.File]::WriteAllBytes((Join-Path (Resolve-Path $Images) "$language-$screen-$($size.name)-$theme.png"), [Convert]::FromBase64String($image))
                    }
                    $where = "$language, $screen, $($size.name), $theme"
                    if ($seen.found.Count) { throw "$where : $($seen.found -join ' ; ')" }
                    if ($contrast.found.Count) { throw "$where, contraste : $($contrast.found -join ' ; ')" }
                    $buttons = @{ exam = 7; worst = 7; files = 6; confirm = 7; moving = 4; report = 7; home = 6; aside = 11; history = 6; box = 14; working = 5; refused = 6; problem = 6 }[$screen]
                    if ($seen.texts -lt 3 -or $seen.buttons -ne $buttons) { throw "$where : $($seen.texts) textes et $($seen.buttons) boutons seulement." }
                    Write-Host "$where : $($seen.texts) textes entiers, $($seen.buttons) boutons visibles, $($contrast.checked) contrastes."
                }
            }
            [void] (Read-Page "document.getElementById('notice').hidden = false")
            Test-Keyboard $screen
        }
    }

    # Animations réduites : l'arc de l'analyse ne tourne plus.
    [void] (Invoke-Page 'Emulation.setEmulatedMedia' @{ features = @(@{ name = 'prefers-reduced-motion'; value = 'reduce' }) })
    if ((Read-Page "getComputedStyle(document.querySelector('.turning > svg')).animationName") -ne 'none') { throw 'L''arc tourne malgré les animations réduites.' }
    [void] (Invoke-Page 'Emulation.setEmulatedMedia' @{ features = @() })

    # Une vraie mise de côté, et la fermeture demandée au milieu : la fenêtre attend et le dit.
    [void] (Invoke-Page 'Emulation.clearDeviceMetricsOverride')
    [void] (Read-Page "go('cleaning'); show('exam'); document.getElementById('go').click()")
    Wait-Page "document.getElementById('confirm').checkVisibility()" 'la confirmation'
    [void] (Read-Page "document.getElementById('move').click()")
    Wait-Page "/^[1-9]/.test(document.getElementById('moving-count').textContent)" 'l''avancement du déplacement'
    [void] $process.CloseMainWindow()
    Wait-Page "document.getElementById('closing').textContent !== ''" 'l''annonce que la fenêtre attend'
    Wait-Page "document.getElementById('report').checkVisibility()" 'le rapport'
    if ($process.HasExited) { throw 'La fenêtre s''est fermée au milieu du déplacement.' }
    $title = Read-Page "document.getElementById('report-title').textContent"
    if ($title -notmatch "^$count.fichiers mis de côté$") { throw "Rapport inattendu : $title." }
    Write-Host "Fermeture demandée pendant le déplacement : attendue. $title."

    # Aller et retour : la mise de côté la plus récente revient en entier, et la place de
    # l'ancienne, déjà reprise par un fichier, n'est pas écrasée.
    [void] (Read-Page "document.getElementById('finish').click(); go('aside')")
    Wait-Page "document.querySelectorAll('.held .back').length === 2" 'les deux mises de côté'
    [void] (Read-Page "document.querySelector('.held .see').click()")
    Wait-Page "document.querySelectorAll('#list li').length === $count" 'les fichiers mis de côté'
    [void] (Read-Page "document.getElementById('back').click(); document.querySelector('.held .back').click()")
    Wait-Page "document.getElementById('report').checkVisibility()" 'le rapport de la remise en place'
    $title = Read-Page "document.getElementById('report-title').textContent"
    if ($title -notmatch "^$count.fichiers remis en place$") { throw "Rapport inattendu : $title." }
    [void] (Read-Page "document.getElementById('finish').click(); document.querySelector('.held .back').click()")
    Wait-Page "document.getElementById('report').checkVisibility()" 'le second rapport'
    $reasons = Read-Page "document.getElementById('report-title').textContent + ' / ' + document.getElementById('report-reasons').innerText"
    if ($reasons -notmatch '(?s)incomplète.*a pris sa place') { throw "Rapport inattendu : $reasons." }
    Write-Host "Remise en place : $title, puis une place prise, jamais écrasée."

    # La boîte de suppression (ADR 0007) : chaque façon d'abandonner, au clavier.
    [void] (Read-Page "document.getElementById('finish').click()")
    Open-Box
    foreach ($i in 1..5) { Send-Enter -Held }
    foreach ($i in 1..3) { Send-Key Space -Held }
    [void] (Invoke-Page 'Input.dispatchKeyEvent' @{ type = 'keyUp'; key = ' '; code = 'Space'; windowsVirtualKeyCode = 32 })
    Assert-Box $true 'une touche maintenue l''a fermée'
    Send-Enter
    Assert-Box $false 'Entrée n''abandonne pas'
    Assert-Abandoned 'Entrée'
    if (-not (Read-Page "document.activeElement.matches('.open-deletion')")) { throw 'La sélection ne revient pas au bouton qui a ouvert la boîte.' }
    Open-Box
    Send-Key Space
    Assert-Box $false 'Espace sur « Annuler » n''abandonne pas'
    Assert-Abandoned 'Espace'
    Open-Box
    Send-Key Tab -Shift
    if (-not (Read-Page "document.activeElement.id === 'delete'")) { throw 'Maj+Tab n''atteint pas « Supprimer définitivement ».' }
    if (Read-Page "document.getElementById('modified-title').textContent") { throw 'Un titre caché serait lu avec la boîte.' }
    Send-Key Escape
    Assert-Box $false 'Échap n''abandonne pas'
    Assert-Abandoned 'Échap, bouton rouge sélectionné'
    if (-not (Read-Page "document.querySelectorAll('.open-deletion').length === 1 && deleting === null")) { throw 'Un abandon a changé ce qui est de côté.' }
    Write-Host 'Boîte de suppression : Annuler sélectionné, touches maintenues ignorées, Entrée, Espace et Échap abandonnent.'

    # Sur le runner jetable seulement : le bouton rouge, atteint au clavier.
    if ($env:GITHUB_ACTIONS -eq 'true') {
        foreach ($key in 'Enter', 'Space') {
            Open-Box
            Send-Key Tab -Shift
            if ($key -eq 'Enter') {
                foreach ($i in 1..5) { Send-Enter -Held }
                foreach ($i in 1..3) { Send-Key Space -Held }
                [void] (Invoke-Page 'Input.dispatchKeyEvent' @{ type = 'keyUp'; key = ' '; code = 'Space'; windowsVirtualKeyCode = 32 })
                Assert-Box $true 'une touche maintenue a activé « Supprimer définitivement »'
                Send-Enter
                $expected = '^1.fichier supprimé$'
            }
            else {
                Send-Key Space
                $expected = "^$count.fichiers supprimés$"
            }
            Wait-Page "document.getElementById('report').checkVisibility()" 'le rapport de la suppression'
            $title = Read-Page "document.getElementById('report-title').textContent"
            if ($title -notmatch $expected) { throw "Rapport inattendu : $title." }
            Write-Host "Suppression par $key : $title."
            if ($key -eq 'Space') { break }
            # De quoi recommencer avec Espace : une nouvelle mise de côté.
            [void] (Read-Page "document.getElementById('finish').click(); go('cleaning'); analyse()")
            Wait-Page "document.getElementById('exam').checkVisibility()" 'l''examen'
            $count = Read-Page "document.getElementById('see').textContent.replace(/\D/g, '')"
            [void] (Read-Page "document.getElementById('go').click()")
            Wait-Page "document.getElementById('confirm').checkVisibility()" 'la confirmation'
            [void] (Read-Page "document.getElementById('move').click()")
            Wait-Page "document.getElementById('report').checkVisibility()" 'le rapport'
            [void] (Read-Page "document.getElementById('finish').click(); go('aside')")
        }
    }
    else { Open-Box } # la fermeture de la fenêtre abandonne aussi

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
