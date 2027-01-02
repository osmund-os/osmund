﻿# OSmund for Windows — Bloodlang-First Desktop Wiring & Optional Dev Package Installer
# Uses Bloodlang WM/Shell (`osmund-wm-win.exe`, `osmund-shell.exe`) launched by the
# native Rust supervisor (`osmund-win-shell.exe`), with legacy fallback (`osmund-win-wm.exe`,
# `quickshell.exe`) and Flea (`flea-gui.exe` / `osmund-win-files.exe`).

Set-StrictMode -Version Latest

function Install-ObuntuWindowsPackages {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][string]$ManifestsDir,
        [ValidateSet("minimal", "workstation", "enterprise")][string]$Profile = "workstation",
        [string[]]$ExtraPackages = @(),
        [switch]$DryRun
    )

    $catalog = Get-Content (Join-Path $ManifestsDir "packages.json") -Raw | ConvertFrom-Json
    $winget = Get-Command winget.exe -ErrorAction SilentlyContinue
    if (-not $winget -and -not $DryRun) {
        Write-Warning "[desktop] winget.exe not found. Skipping optional winget packages."
        return 0
    }

    $installedCount = 0
    foreach ($prop in $catalog.packages.PSObject.Properties) {
        $key = $prop.Name
        $pkg = $prop.Value
        $inProfile = ($pkg.profiles -contains $Profile)
        $isExtra   = ($ExtraPackages -contains $key)
        if (-not $inProfile -and -not $isExtra) { continue }

        if ($DryRun) {
            Write-Host ("[dry-run] winget install --id {0} --exact --source winget" -f $pkg.winget_id) -ForegroundColor DarkGray
            $installedCount++
            continue
        }

        Write-Host ("[desktop] Installing optional tool {0} ({1})..." -f $key, $pkg.winget_id) -ForegroundColor Cyan
        & winget.exe install --id $pkg.winget_id --exact --source winget --silent --accept-package-agreements --accept-source-agreements
        if ($LASTEXITCODE -eq 0 -or $LASTEXITCODE -eq -1978335189) {
            $installedCount++
        }
    }
    return $installedCount
}

function Install-ObuntuDesktopConfigs {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory = $true)][string]$WindowsRoot,
        [ValidateSet("replace", "overlay")][string]$ShellMode = "replace",
        [switch]$DryRun
    )

    $candidateDirs = @()
    if ($env:ProgramFiles) {
        $candidateDirs += (Join-Path $env:ProgramFiles "OSmund\bin")
    }
    if ($env:LOCALAPPDATA) {
        $candidateDirs += (Join-Path $env:LOCALAPPDATA "OSmund\bin")
        $candidateDirs += (Join-Path $env:LOCALAPPDATA "Obuntu\bin")
    }
    $binDir = ($candidateDirs | Where-Object { $_ -and (Test-Path (Join-Path $_ "osmund-win-shell.exe")) } | Select-Object -First 1)
    if (-not $binDir) {
        $binDir = Join-Path $env:LOCALAPPDATA "OSmund\bin"
    }
    $shellExe = Join-Path $binDir "osmund-win-shell.exe"
    $fleaGui  = Join-Path $binDir "flea-gui.exe"
    $filesExe = if (Test-Path $fleaGui) { $fleaGui } else { Join-Path $binDir "osmund-win-files.exe" }

    if ($DryRun) {
        Write-Host "[dry-run] Would configure Bloodlang-first OSmund desktop ($ShellMode) using supervisor $shellExe & Flea $filesExe" -ForegroundColor DarkGray
        return
    }

    if (-not (Test-Path $shellExe)) {
        Write-Warning "[desktop] Supervisor binary not found at $shellExe; leaving stock Winlogon\Shell intact to avoid a broken desktop."
        return
    }

    $runKey   = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
    $winlogon = "HKCU:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon"
    $dirVerb  = "HKCU:\Software\Classes\Directory\shell\open\command"

    if ($ShellMode -eq "replace") {
        if (-not (Test-Path $winlogon)) { New-Item -Path $winlogon -Force | Out-Null }
        Set-ItemProperty -Path $winlogon -Name "Shell" -Value "`"$shellExe`" --supervisor"
        if (Test-Path $filesExe) {
            if (-not (Test-Path $dirVerb)) { New-Item -Path $dirVerb -Force | Out-Null }
            Set-ItemProperty -Path $dirVerb -Name "(Default)" -Value "`"$filesExe`" `"%1`""
        }
        Remove-ItemProperty -Path $runKey -Name "OSmundShell" -ErrorAction SilentlyContinue
        Write-Host "[desktop] Configured Explorer-Free OSmund supervisor ($shellExe --supervisor -> osmund-wm-win.exe + osmund-shell.exe)." -ForegroundColor Green
    } else {
        if (Test-Path $winlogon) {
            Remove-ItemProperty -Path $winlogon -Name "Shell" -ErrorAction SilentlyContinue
        }
        Set-ItemProperty -Path $runKey -Name "OSmundShell" -Value "`"$shellExe`" --supervisor"
        Write-Host "[desktop] Configured Overlay OSmund supervisor mode." -ForegroundColor Green
    }
}

Export-ModuleMember -Function Install-ObuntuWindowsPackages, Install-ObuntuDesktopConfigs
