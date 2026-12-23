#Requires -Version 7
<#
Ouvre la vraie fenêtre de l'interface sur un runner GitHub jetable, vérifie son titre
et la page affichée, puis la ferme. Refuse de tourner ailleurs.
#>
param(
    [Parameter(Mandatory)]
    [string] $App
)

$Zaki = $App # attendu par le fichier commun, qui refuse de tourner ailleurs
. (Join-Path $PSScriptRoot 'e2e-common.ps1')

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$heading = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::NameProperty, 'Zaki Cleaner')
$text = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
    [System.Windows.Automation.ControlType]::Text)
$shown = [System.Windows.Automation.AndCondition]::new($heading, $text)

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
    if (-not $page) { throw 'La page ne s''est pas affichée en 60 secondes.' }
    if ($process.MainWindowTitle -ne 'Zaki Cleaner') { throw "Titre : « $($process.MainWindowTitle) »." }
    $size = $window.Current.BoundingRectangle
    Write-Host "Fenêtre « $($process.MainWindowTitle) », $($size.Width) x $($size.Height), page affichée."
    if (-not $process.CloseMainWindow()) { throw 'La fenêtre refuse de se fermer.' }
    if (-not $process.WaitForExit(20000)) { throw 'L''application tourne encore après la fermeture.' }
    if ($process.ExitCode -ne 0) { throw "Code de sortie : $($process.ExitCode)." }
    Write-Host 'Fermée proprement.'
}
finally {
    if (-not $process.HasExited) { $process.Kill($true) }
}
