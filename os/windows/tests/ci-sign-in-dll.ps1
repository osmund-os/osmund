<#
    Checks that the sign-in DLL, which Windows runs as SYSTEM, is only ever registered from Program Files.
    It changes how the machine signs in, so it only runs on a disposable CI machine.
#>
param([Parameter(Mandatory)][string]$Dist)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "Refusing to run: this changes sign-in. CI only." }

$clsid = "{7E4D8B12-4F3A-4E81-9C25-0B0A7010B011}"
$tile = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers\$clsid"
$com = "HKLM:\SOFTWARE\Classes\CLSID\$clsid"
$dll = "OSmundCredentialProvider.dll"
$good = Join-Path $env:ProgramFiles "OSmund\bin"
$planted = Join-Path $env:ProgramData "OSmund\greeter"

function Check([bool]$Ok, [string]$What) { if ($Ok) { Write-Host "  ok  $What" } else { throw "FAILED: $What" } }
function Login { $ErrorActionPreference = "Continue"; & (Join-Path $Dist "osmund-win.exe") login @args 2>&1 | Out-Host; $LASTEXITCODE }

Write-Host "=== DLL only in folders a user can write to: refused ==="
if (Test-Path "$good\$dll") { Remove-Item "$good\$dll" }
New-Item -ItemType Directory -Force $planted | Out-Null
Copy-Item "$Dist\$dll" $planted -Force
Check (Test-Path "$Dist\$dll") "a DLL also sits beside the program"
Check ((Login enable-provider) -ne 0) "reports failure"
Check (-not (Test-Path $tile) -and -not (Test-Path $com)) "nothing registered"

Write-Host "=== A spoofed ProgramFiles variable: refused ==="
$real = $env:ProgramFiles
$fake = Join-Path $env:TEMP "fake-pf"
New-Item -ItemType Directory -Force "$fake\OSmund\bin" | Out-Null
Copy-Item "$Dist\$dll" "$fake\OSmund\bin"
try { $env:ProgramFiles = $fake; Check ((Login enable-provider) -ne 0) "reports failure" } finally { $env:ProgramFiles = $real }
Check (-not (Test-Path $tile)) "nothing registered"

Write-Host "=== Installed for all users: registered from Program Files ==="
New-Item -ItemType Directory -Force $good | Out-Null
Copy-Item "$Dist\$dll" $good -Force
Check ((Login enable-provider) -eq 0) "succeeds"
Check (Test-Path $tile) "tile registered"
Check ((Get-ItemProperty "$com\InprocServer32").'(default)' -eq "$good\$dll") "loads from Program Files"

Write-Host "=== Registered elsewhere by an older version: status warns ==="
Set-ItemProperty "$com\InprocServer32" -Name "(default)" -Value "$planted\$dll"
$status = & (Join-Path $Dist "osmund-win.exe") login status 2>&1 | Out-String
Check ($status -match "SECURITY WARNING") "warning shown"
Set-ItemProperty "$com\InprocServer32" -Name "(default)" -Value "$env:ProgramFiles\Obuntu\bin\ObuntuCredentialProvider.dll"
$status = & (Join-Path $Dist "osmund-win.exe") login status 2>&1 | Out-String
Check (($status -match "Credential Provider") -and ($status -notmatch "SECURITY WARNING")) "no warning for an older install in Program Files"

Write-Host "=== Switched off: nothing left ==="
Check ((Login disable-provider) -eq 0) "succeeds"
Check (-not (Test-Path $tile) -and -not (Test-Path $com)) "both keys are gone"
Check (-not (Test-Path "$planted\$dll")) "old copy is gone"
Remove-Item "$good\$dll"
Write-Host "All sign-in DLL checks passed."
# A native command's exit code must not leak out as the script's own.
exit 0
