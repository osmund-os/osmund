<#
.SYNOPSIS
    OSmund for Windows — UAC-Safe Clean Rollback to Windows Explorer (or Legacy Fallback)

.DESCRIPTION
    Cleanly rolls back OSmund for Windows without requiring UAC elevation or leaving a
    broken or empty HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell value.

    Modes:
      - explorer (default): Removes per-user Winlogon\Shell override, overlay Run entry,
        and custom folder handler; stops Bloodlang (`osmund-wm-win`, `osmund-shell`),
        supervisor (`osmund-win-shell`), and legacy fallback processes; restores
        HKLM AutoRestartShell=1 when elevated (skipped cleanly without UAC error when
        non-elevated); and launches `explorer.exe`.
      - legacy: Switches `~/.config/osmund/engine.json` (and state mirrors) to legacy
        fallback (`wm: "legacy"` -> `osmund-win-wm.exe`, `shell: "quickshell"` ->
        `quickshell.exe`) when those binaries are present, and restarts the supervisor.
        If legacy binaries are absent, automatically falls back to `explorer.exe` instead
        of leaving a broken shell.

.EXAMPLE
    # Standard user (no UAC needed) clean rollback to explorer.exe:
    .\scripts\rollback-osmund-windows.ps1

.EXAMPLE
    # Preview rollback actions without modifying anything:
    .\scripts\rollback-osmund-windows.ps1 -DryRun

.EXAMPLE
    # Switch from Bloodlang WM/Shell to legacy Rust WM + Qt6 Quickshell fallback (if installed):
    .\scripts\rollback-osmund-windows.ps1 -Mode legacy

.EXAMPLE
    # Restore full pre-change snapshot (with Winlogon\Shell validation):
    .\scripts\rollback-osmund-windows.ps1 -Snapshot latest
#>
[CmdletBinding()]
param(
    [ValidateSet("explorer", "legacy")]
    [string]$Mode = "explorer",

    [string]$Snapshot = "",
    [switch]$DryRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Test-IsAdmin {
    try {
        $id = [Security.Principal.WindowsIdentity]::GetCurrent()
        $principal = New-Object Security.Principal.WindowsPrincipal($id)
        return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    } catch {
        return $false
    }
}

function Find-OsmundBinDir {
    $candidates = @()
    if ($env:ProgramFiles) {
        $candidates += (Join-Path $env:ProgramFiles "OSmund\bin")
        $candidates += (Join-Path $env:ProgramFiles "Obuntu\bin")
    }
    if ($env:LOCALAPPDATA) {
        $candidates += (Join-Path $env:LOCALAPPDATA "OSmund\bin")
        $candidates += (Join-Path $env:LOCALAPPDATA "Obuntu\bin")
    }
    if ($PSScriptRoot) {
        $parent = Split-Path -Parent $PSScriptRoot
        $candidates += (Join-Path $parent "bin")
        $candidates += (Join-Path $parent "dist\windows")
    }
    foreach ($dir in $candidates) {
        if ($dir -and (Test-Path (Join-Path $dir "osmund-win-shell.exe"))) {
            return $dir
        }
    }
    return $null
}

function Resolve-ShellExecutablePath {
    param([string]$ShellValue)
    if ([string]::IsNullOrWhiteSpace($ShellValue)) { return $null }
    $trimmed = $ShellValue.Trim()
    if ($trimmed.StartsWith('"')) {
        $endQuote = $trimmed.IndexOf('"', 1)
        if ($endQuote -gt 1) {
            return $trimmed.Substring(1, $endQuote - 1)
        }
    }
    return ($trimmed -split '\s+')[0]
}

function Clear-BrokenOrOsmundWinlogonShell {
    param([switch]$DryRun)

    $hkcuWinlogon = "HKCU:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon"
    $hkcuRun      = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
    $hkcuDirOpen  = "HKCU:\Software\Classes\Directory\shell\open\command"
    $hklmWinlogon = "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon"

    if ($DryRun) {
        Write-Host "[dry-run] Would remove HKCU Winlogon\Shell override (restoring stock explorer.exe)" -ForegroundColor DarkGray
        Write-Host "[dry-run] Would remove HKCU Run\OSmundShell and custom Directory\shell\open\command" -ForegroundColor DarkGray
        Write-Host "[dry-run] Would set HKLM Winlogon\AutoRestartShell=1 if elevated (skipped cleanly without UAC otherwise)" -ForegroundColor DarkGray
        return
    }

    if (Test-Path $hkcuWinlogon) {
        Remove-ItemProperty -Path $hkcuWinlogon -Name "Shell" -ErrorAction SilentlyContinue
    }
    if (Test-Path $hkcuRun) {
        Remove-ItemProperty -Path $hkcuRun -Name "OSmundShell" -ErrorAction SilentlyContinue
    }
    if (Test-Path $hkcuDirOpen) {
        Remove-Item -Path $hkcuDirOpen -Recurse -Force -ErrorAction SilentlyContinue
    }

    # Remove watchdog tasks without failing if non-elevated or absent
    foreach ($taskName in @("OSmundShellWatchdog", "ObuntuWinShellWatchdog")) {
        try {
            & schtasks.exe /Delete /TN $taskName /F *> $null
        } catch {
            # Non-fatal when task does not exist or requires elevation
        }
    }

    # Only touch HKLM when already elevated — never trigger UAC failure for standard users
    if (Test-IsAdmin) {
        try {
            if (Test-Path $hklmWinlogon) {
                Set-ItemProperty -Path $hklmWinlogon -Name "AutoRestartShell" -Value 1 -Type DWord -ErrorAction Stop
            }
        } catch {
            Write-Warning "[rollback] Could not update HKLM AutoRestartShell: $($_.Exception.Message)"
        }
    } else {
        Write-Host "[rollback] Running non-elevated: per-user Winlogon\Shell restored cleanly (HKLM AutoRestartShell skipped without UAC)." -ForegroundColor DarkGray
    }
}

function Stop-OsmundDesktopProcesses {
    param([switch]$DryRun)
    $procs = @(
        "osmund-wm-win",
        "osmund-shell",
        "osmund-win-shell",
        "obuntu-win-shell",
        "osmund-win-wm",
        "quickshell"
    )
    if ($DryRun) {
        Write-Host ("[dry-run] Would stop OSmund desktop processes: {0}" -f ($procs -join ", ")) -ForegroundColor DarkGray
        return
    }
    Get-Process -Name $procs -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue

    # Clean stale per-session WM IPC token
    if ($env:LOCALAPPDATA) {
        $tokenFile = Join-Path $env:LOCALAPPDATA "OSmund\current\wm-ipc.token"
        if (Test-Path $tokenFile) {
            Remove-Item -Path $tokenFile -Force -ErrorAction SilentlyContinue
        }
    }
}

function Ensure-ExplorerRunning {
    param([switch]$DryRun)
    if ($DryRun) {
        Write-Host "[dry-run] Would verify explorer.exe is running" -ForegroundColor DarkGray
        return
    }
    if (-not (Get-Process -Name "explorer" -ErrorAction SilentlyContinue)) {
        Start-Process "explorer.exe"
    }
}

# --- Snapshot restore mode (delegates to Snapshot.psm1 with Winlogon\Shell safety check) ---
if (-not [string]::IsNullOrWhiteSpace($Snapshot)) {
    $snapMod = $null
    if ($PSScriptRoot) {
        $candidateMod = Join-Path (Split-Path -Parent $PSScriptRoot) "windows\modules\Snapshot.psm1"
        if (Test-Path $candidateMod) { $snapMod = $candidateMod }
    }
    if ($snapMod) {
        Import-Module $snapMod -Force
        Restore-ObuntuSnapshot -SnapshotPath $Snapshot -DryRun:$DryRun
    } else {
        Write-Warning "[rollback] Snapshot.psm1 not found alongside script; performing clean explorer.exe rollback instead."
        Clear-BrokenOrOsmundWinlogonShell -DryRun:$DryRun
        Stop-OsmundDesktopProcesses -DryRun:$DryRun
        Ensure-ExplorerRunning -DryRun:$DryRun
    }

    # Final safety net: verify HKCU Winlogon\Shell is never empty or pointing to a missing binary
    if (-not $DryRun) {
        $hkcuWinlogon = "HKCU:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon"
        $val = (Get-ItemProperty -Path $hkcuWinlogon -Name "Shell" -ErrorAction SilentlyContinue).Shell
        if ($null -ne $val) {
            $exe = Resolve-ShellExecutablePath -ShellValue $val
            if ([string]::IsNullOrWhiteSpace($exe) -or (-not (Test-Path $exe) -and $exe -notmatch '^(?i)explorer(\.exe)?$')) {
                Write-Warning "[rollback] Snapshot left invalid Winlogon\Shell ('$val'); removing override so stock explorer.exe boots cleanly."
                Remove-ItemProperty -Path $hkcuWinlogon -Name "Shell" -ErrorAction SilentlyContinue
                Ensure-ExplorerRunning
            }
        }
    }
    return
}

# --- Legacy fallback mode (Bloodlang -> legacy Rust WM + Qt6 Quickshell when present) ---
if ($Mode -eq "legacy") {
    $binDir = Find-OsmundBinDir
    $legacyWm = if ($binDir) { Join-Path $binDir "osmund-win-wm.exe" } else { $null }
    $supervisor = if ($binDir) { Join-Path $binDir "osmund-win-shell.exe" } else { $null }

    if ($legacyWm -and (Test-Path $legacyWm) -and $supervisor -and (Test-Path $supervisor)) {
        $enginePayload = (@{ wm = "legacy"; shell = "quickshell" } | ConvertTo-Json)
        $configDirs = @(
            (Join-Path $env:USERPROFILE ".config\osmund"),
            (Join-Path $env:USERPROFILE ".config\obuntu")
        )
        if ($env:LOCALAPPDATA) {
            $configDirs += (Join-Path $env:LOCALAPPDATA "OSmund")
            $configDirs += (Join-Path $env:LOCALAPPDATA "Obuntu")
        }
        if ($DryRun) {
            Write-Host "[dry-run] Would write engine.json (wm=legacy, shell=quickshell) and restart $supervisor --supervisor" -ForegroundColor DarkGray
            return
        }
        foreach ($d in $configDirs) {
            if (-not $d) { continue }
            New-Item -ItemType Directory -Force -Path $d | Out-Null
            Set-Content -Path (Join-Path $d "engine.json") -Value $enginePayload -Encoding UTF8
        }
        Stop-OsmundDesktopProcesses
        Start-Process -FilePath $supervisor -ArgumentList "--supervisor"
        Write-Host "[rollback] Switched desktop engine to legacy fallback (osmund-win-wm.exe + quickshell.exe)." -ForegroundColor Green
        return
    }

    Write-Warning "[rollback] Legacy fallback binaries (osmund-win-wm.exe / osmund-win-shell.exe) not found; rolling back cleanly to explorer.exe."
}

# --- Default clean rollback to stock Windows Explorer ---
Clear-BrokenOrOsmundWinlogonShell -DryRun:$DryRun
Stop-OsmundDesktopProcesses -DryRun:$DryRun
Ensure-ExplorerRunning -DryRun:$DryRun
if (-not $DryRun) {
    Write-Host "[rollback] Cleanly restored stock Windows Explorer (explorer.exe) with intact Winlogon\Shell." -ForegroundColor Green
}
