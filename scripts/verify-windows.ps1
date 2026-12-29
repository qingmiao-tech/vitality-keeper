[CmdletBinding()]
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$version=(Get-Content -LiteralPath (Join-Path $root 'package.json') -Encoding utf8 -Raw | ConvertFrom-Json).version
$exe=Get-Item -LiteralPath (Join-Path $Directory "vitality-keeper_$($version)_x64-setup.exe")
if ($exe.VersionInfo.ProductVersion -notin @($version,"$version.0") -or $exe.VersionInfo.ProductName -ne 'vitality-keeper') {
    throw 'The signed NSIS installer is for another product or version'
}
$msi=Get-Item -LiteralPath (Join-Path $Directory "vitality-keeper_$($version)_x64_en-US.msi")
$installer=New-Object -ComObject WindowsInstaller.Installer
# OpenDatabase mode 0 is read-only. No installation or repair action is invoked.
$database=$installer.OpenDatabase($msi.FullName,0)
if ($database.SummaryInformation(0).Property(7) -notlike 'x64;*') {throw 'Unexpected MSI architecture'}
$view=$database.OpenView("SELECT Value FROM Property WHERE Property = 'ProductVersion'")
try {
    $view.Execute()
    if ($view.Fetch().StringData(1) -ne "$version.0") {throw 'Unexpected MSI version'}
} finally { $view.Close() }
'Windows installer metadata verified'
