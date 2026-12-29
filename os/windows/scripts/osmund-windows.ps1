<#
.SYNOPSIS
    OSmund for Windows primary PowerShell entrypoint (forwards all parameters to
    `obuntu-windows.ps1` with `osmund-win.exe` primary binary resolution).
#>
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

& (Join-Path $PSScriptRoot "obuntu-windows.ps1") @args
exit $LASTEXITCODE
