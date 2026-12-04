# Runs ONE cargo command for this workspace with its build directory on a RAM disk, one build at a
# time on the machine. Optional: plain `cargo` works everywhere; this wrapper exists for machines
# whose SSDs must never receive a build.
#   powershell -File tools/compile-in-ram.ps1 build
#   powershell -File tools/compile-in-ram.ps1 gates
# Settings (environment): REQUIRED, no default (where a machine builds is the machine's choice):
#   ASSAY_TARGET        build directory on the RAM disk
#   ASSAY_BUILD_MUTEX   machine-wide mutex name, shared by every project compiling on that RAM disk
#   ASSAY_BUILD_BUDGET_S  wall-clock budget  (default 40)
# Exit codes: cargo's own; 4 = refused (mutex held, drive missing); 6 = over budget.
# WARNING: The mutex is a KERNEL object: released by the kernel if this script dies, never a lock file
# (two builds on one RAM disk erase each other's build directory).
# WARNING: Over budget, ONLY this script's own cargo process tree is killed, never a wide kill.
$ErrorActionPreference = 'Stop'
$target = $env:ASSAY_TARGET; if (-not $target) { Write-Host 'REFUSED: set ASSAY_TARGET (build directory)'; exit 4 }
$mutexName = $env:ASSAY_BUILD_MUTEX; if (-not $mutexName) { Write-Host 'REFUSED: set ASSAY_BUILD_MUTEX (machine-wide build mutex)'; exit 4 }
$budget = if ($env:ASSAY_BUILD_BUDGET_S) { [int]$env:ASSAY_BUILD_BUDGET_S } else { 40 }
$drive = [IO.Path]::GetPathRoot($target)
if (-not (Test-Path $drive)) { Write-Host "REFUSED: drive $drive of $target does not exist"; exit 4 }
$lock = New-Object Threading.Mutex($false, $mutexName)
try {
    if (-not $lock.WaitOne(0)) { Write-Host "REFUSED: another RAM-disk build holds $mutexName"; exit 4 }
} catch [Threading.AbandonedMutexException] {
    # The previous holder died: the kernel handed the mutex to us.
}
$tmp = Join-Path $drive 'tmp'
New-Item -ItemType Directory -Force $target, $tmp | Out-Null
$env:TEMP = $tmp; $env:TMP = $tmp; $env:CARGO_TARGET_DIR = $target
Set-Location (Split-Path $PSScriptRoot -Parent)
$p = Start-Process cargo -ArgumentList $args -NoNewWindow -PassThru
# WARNING: Read the handle now: without it Windows PowerShell 5.1 reports an EMPTY exit code at the end.
$null = $p.Handle
if (-not $p.WaitForExit($budget * 1000)) {
    taskkill /T /F /PID $p.Id | Out-Null
    Write-Host "OVER BUDGET: cargo $($args -join ' ') ran past $budget s; its own process tree was stopped"
    exit 6
}
exit $p.ExitCode
