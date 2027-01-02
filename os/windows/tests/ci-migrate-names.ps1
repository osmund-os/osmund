<#
    Runs `osmund-win migrate-names` for real: sign-in setting, scheduled tasks and data folders.
    It changes how the current user signs in, so it only runs on a disposable CI machine.
#>
param([Parameter(Mandatory)][string]$Dist)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "Refusing to run: this changes the sign-in shell. CI only." }

$winlogon = "HKCU:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon"
$old = Join-Path $env:LOCALAPPDATA "Obuntu"
$new = Join-Path $env:LOCALAPPDATA "OSmund"
$bin = Join-Path $new "bin"
$newShell = Join-Path $bin "osmund-win-shell.exe"
$oldValue = "`"$bin\obuntu-win-shell.exe`" --supervisor"
$wantValue = "`"$newShell`" --supervisor"

function Check([bool]$Ok, [string]$What) { if ($Ok) { Write-Host "  ok  $What" } else { throw "FAILED: $What" } }
function ShellValue { (Get-ItemProperty $winlogon -Name Shell -ErrorAction SilentlyContinue).Shell }
function HasTask([string]$Name) { [bool](Get-ScheduledTask -TaskName $Name -ErrorAction SilentlyContinue) }
# Native exit codes are checked by hand, so stderr text must not stop the script.
function Migrate { $ErrorActionPreference = "Continue"; & (Join-Path $Dist "osmund-win.exe") migrate-names @args 2>&1 | Out-Host; $LASTEXITCODE }
function Put([string]$Path, [string]$Text) { New-Item -ItemType Directory -Force (Split-Path $Path) | Out-Null; Set-Content $Path $Text -NoNewline }

if (-not (Test-Path $winlogon)) { New-Item -Path $winlogon -Force | Out-Null }
Set-ItemProperty $winlogon -Name Shell -Value $oldValue
foreach ($t in "ObuntuWinShellWatchdog", "ObuntuWinLivePatchTask") {
    schtasks /Create /TN $t /TR "cmd.exe /c exit" /SC ONCE /ST 00:00 /F | Out-Null
}
foreach ($t in "OSmundShellWatchdog", "OSmundLivePatchTask") {
    Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue
}
Remove-Item (Join-Path $new ".migrated-from-previous-name") -Force -ErrorAction SilentlyContinue
Put "$old\ci\only-old.txt" "kept"
Put "$old\ci\both.txt" "old copy"
Put "$new\ci\both.txt" "new copy"
Put "$old\bin\ci-old-program.txt" "program"

Write-Host "=== New shell program missing: nothing may change ==="
Remove-Item $newShell -Force -ErrorAction SilentlyContinue
Check ((Migrate) -ne 0) "reports failure"
Check ((ShellValue) -eq $oldValue) "sign-in untouched"
Check (HasTask "ObuntuWinShellWatchdog") "old task still there"
Check (-not (Test-Path "$new\ci\only-old.txt")) "no data copied"

New-Item -ItemType Directory -Force $bin | Out-Null
Copy-Item (Join-Path $Dist "osmund-win-shell.exe"), (Join-Path $Dist "osmund-win.exe") $bin -Force

Write-Host "=== Dry run: nothing may change ==="
Check ((Migrate --dry-run) -eq 0) "succeeds"
Check ((ShellValue) -eq $oldValue) "sign-in untouched"
Check (-not (Test-Path "$new\ci\only-old.txt")) "no data copied"
Check (-not (HasTask "OSmundShellWatchdog")) "no task created"

Write-Host "=== Migrate ==="
Check ((Migrate) -eq 0) "succeeds"
Check ((ShellValue) -eq $wantValue) "sign-in starts the new program"
Check ((HasTask "OSmundShellWatchdog") -and (HasTask "OSmundLivePatchTask")) "new tasks exist"
Check (-not (HasTask "ObuntuWinShellWatchdog") -and -not (HasTask "ObuntuWinLivePatchTask")) "old tasks are gone"
$action = (Get-ScheduledTask -TaskName "OSmundShellWatchdog").Actions[0]
Check ($action.Execute.Trim('"') -eq $newShell) "watchdog starts the new program"
$patch = (Get-ScheduledTask -TaskName "OSmundLivePatchTask").Actions[0]
Check ($patch.Execute -notmatch "obuntu") "update task has no old path"
Check ((Get-Content "$new\ci\only-old.txt" -Raw) -eq "kept") "old data copied"
Check ((Get-Content "$new\ci\both.txt" -Raw) -eq "new copy") "newer copy wins"
Check ((Get-Content "$new\backup\previous-name\app-data\ci\both.txt" -Raw) -eq "old copy") "older copy in the backup"
Check (-not (Test-Path "$bin\ci-old-program.txt")) "old programs not copied"
Check ((Test-Path "$old\ci\only-old.txt") -and (Test-Path "$old\bin\ci-old-program.txt")) "old folder left whole"

Write-Host "=== Again: no change ==="
Remove-Item "$new\ci\only-old.txt"
Check ((Migrate) -eq 0) "succeeds"
Check ((ShellValue) -eq $wantValue) "sign-in unchanged"
Check (-not (Test-Path "$new\ci\only-old.txt")) "deleted file stays deleted"

Write-Host "=== Undo ==="
Check ((Migrate --undo) -eq 0) "succeeds"
Check ((ShellValue) -eq $oldValue) "sign-in is back as it was"

Write-Host "=== Someone else's sign-in shell is never changed ==="
Set-ItemProperty $winlogon -Name Shell -Value "C:\Kiosk\app.exe"
Check ((Migrate) -eq 0) "succeeds"
Check ((ShellValue) -eq "C:\Kiosk\app.exe") "left alone"

Remove-ItemProperty $winlogon -Name Shell
foreach ($t in "OSmundShellWatchdog", "OSmundLivePatchTask") { Unregister-ScheduledTask -TaskName $t -Confirm:$false }
Write-Host "All migration checks passed."
# A native command's exit code must not leak out as the script's own.
exit 0
