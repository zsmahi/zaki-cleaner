#Requires -Version 7
<#
Ouvre la vraie fenêtre de l'interface sur un runner GitHub jetable, vérifie son titre
et l'écran Examen, puis la ferme. Refuse de tourner ailleurs.
#>
param(
    [Parameter(Mandatory)]
    [string] $App
)

$Zaki = $App # attendu par le fichier commun, qui refuse de tourner ailleurs
. (Join-Path $PSScriptRoot 'e2e-common.ps1')

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
# Titre de l'écran Examen, avec son espace insécable : l'analyse est allée au bout.
$shown = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::NameProperty, "Que voulez-vous nettoyer$([char]0xA0)?")

$process = Start-Process -FilePath $Zaki -PassThru
try {
    $deadline = (Get-Date).AddSeconds(60)
    $page = $null
    while (-not $page -and -not $process.HasExited -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 500
        $process.Refresh()
        if ($process.MainWindowHandle -ne 0) {
            # Pendant le chargement, une lecture peut échouer : elle est refaite.
            try {
                $window = [System.Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
                $page = $window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $shown)
            }
            catch { Write-Host "Lecture à refaire : $_" }
        }
    }
    if ($process.HasExited) { throw "L'application s'est arrêtée, code $($process.ExitCode)." }
    if (-not $page) { throw 'L''écran Examen ne s''est pas affiché en 60 secondes.' }
    if ($process.MainWindowTitle -ne 'Zaki Cleaner') { throw "Titre : « $($process.MainWindowTitle) »." }
    $size = $window.Current.BoundingRectangle
    Write-Host "Fenêtre « $($process.MainWindowTitle) », $($size.Width) x $($size.Height), écran Examen affiché."
    if (-not $process.CloseMainWindow()) { throw 'La fenêtre refuse de se fermer.' }
    if (-not $process.WaitForExit(20000)) { throw 'L''application tourne encore après la fermeture.' }
    if ($process.ExitCode -ne 0) { throw "Code de sortie : $($process.ExitCode)." }
    Write-Host 'Fermée proprement.'
}
finally {
    if (-not $process.HasExited) { $process.Kill($true) }
}
