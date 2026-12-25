# Windows end-to-end test on a real desktop (GitHub's Windows runners have
# one): Speechyaap runs with its own keyboard hook and UI Automation, keys are
# sent as if typed, and what Speechyaap would say is written to a log.
# Usage: ci/windows-e2e.ps1 -Exe target\release\speechyaap.exe -Out report.txt
param(
    [string]$Exe = "target\release\speechyaap.exe",
    [string]$Out = "windows-e2e-report.txt"
)
$ErrorActionPreference = "Continue"
$Exe = (Resolve-Path $Exe).Path
$Work = Join-Path $env:TEMP "speechyaap-e2e"
Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $Work | Out-Null
$Log = Join-Path $Work "speech.log"
$Cfg = Join-Path $Work "speechyaap.toml"
Set-Content $Cfg "[general]`nauto_say_all = false`nannounce_startup = true`n[speech]`nsynth = `"capture`"`nauto_language = false`n"
New-Item -ItemType File -Force $Log | Out-Null
$report = New-Object System.Collections.Generic.List[string]
$fail = 0

function Keys([string]$spec) { & $Exe --send-keys $spec | Out-Null; Start-Sleep -Milliseconds 300 }
function Mark([string]$name) { Add-Content $Log "=== $name" }
function Section([string]$name) {
    $lines = Get-Content $Log
    $on = $false; $out = @()
    foreach ($l in $lines) {
        if ($l -eq "=== $name") { $on = $true; continue }
        if ($on -and $l.StartsWith("=== ")) { break }
        if ($on) { $out += $l }
    }
    return ($out -join "`n")
}
function Check([string]$section, [string]$pattern, [string]$what) {
    $t = Section $section
    if ($t -match $pattern) { $script:report.Add("PASS: $what") }
    else { $script:report.Add("FAIL: $what  [heard: $($t -replace "`n", ' | ')]"); $script:fail = 1 }
}
function Front { Add-Type -Name W -Namespace U -MemberDefinition '[DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern int GetWindowText(System.IntPtr h, System.Text.StringBuilder s, int n);' -ErrorAction SilentlyContinue; $sb = New-Object System.Text.StringBuilder 256; [void][U.W]::GetWindowText([U.W]::GetForegroundWindow(), $sb, 256); return $sb.ToString() }

# --- self-test on real Windows (fake desktop, real speech manager and router)
$st = & $Exe --selftest 2>&1 | Select-Object -Last 1
$report.Add("selftest: $st")
if ($st -notmatch " 0 failed") { $fail = 1 }

# --- start the screen reader
$proc = Start-Process -FilePath $Exe -ArgumentList @("--speech-log", $Log, "--exit-after", "300", "--config", $Cfg) -PassThru
Start-Sleep -Seconds 5
if ((Get-Item $Log).Length -gt 0) { $report.Add("PASS: starts and speaks") } else { $report.Add("FAIL: starts and speaks (nothing logged)"); $fail = 1 }
$startup = (Get-Content $Log | Select-Object -First 3) -join " | "
$report.Add("startup said: $startup")

$loops = (Get-Content $Log | Where-Object { $_ -match "SPEAK:" }).Count
if ($loops -eq 0) { $report.Add("PASS: does not read its own console output") } else { $report.Add("FAIL: read its own console output $loops times"); $fail = 1 }

# --- Notepad: typing echo, deletion, arrows, title
Mark "notepad"
$np = Start-Process notepad -PassThru
Start-Sleep -Seconds 3
$report.Add("front window: $(Front)")
$focus = (& $Exe --dump-focus 2>&1 | Out-String)
$report.Add("focus in Notepad: $($focus -replace "`r?`n", ' / ')")
Mark "typing"
Keys "type:hello world"
Start-Sleep -Milliseconds 800
Check "typing" "(?s)h.*e.*l.*l.*o.*w.*o.*r.*l.*d" "Notepad: typed characters are echoed"
Mark "backspace"
Keys "key:backspace"
Start-Sleep -Milliseconds 800
Check "backspace" "d" "Notepad: backspace says the deleted character"
Mark "left"
Keys "key:home|sleep:300|key:rightArrow"
Start-Sleep -Milliseconds 800
Check "left" "^e$|\be\b" "Notepad: right arrow reads the next character"
Mark "line"
Keys "key:speechyaap+l"
Start-Sleep -Milliseconds 800
Check "line" "hello worl" "Notepad: read current line"
Mark "title"
Keys "key:speechyaap+t"
Start-Sleep -Milliseconds 800
Check "title" "(?i)notepad" "Notepad: window title"
$zeros = (Get-Content $Log | Where-Object { $_.Trim() -eq "0" }).Count
if ($zeros -eq 0) { $report.Add("PASS: no stray '0' readings") } else { $report.Add("FAIL: '0' read $zeros times"); $fail = 1 }
Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 1

# --- Command Prompt: output, history recall
Mark "cmd"
$cmd = Start-Process cmd.exe -ArgumentList "/k", "prompt $ " -PassThru
Start-Sleep -Seconds 3
$report.Add("front window: $(Front)")
Mark "cmd-output"
Keys "type:echo speechyaap rocks|key:enter"
Start-Sleep -Seconds 2
Check "cmd-output" "speechyaap rocks" "Command Prompt: command output is read"
Mark "cmd-history"
Keys "key:upArrow"
Start-Sleep -Seconds 2
Check "cmd-history" "echo speechyaap rocks" "Command Prompt: Up arrow reads the recalled command"
Stop-Process -Id $cmd.Id -Force -ErrorAction SilentlyContinue

# --- quit
Mark "quit"
Keys "key:speechyaap+q"
Start-Sleep -Seconds 3
if (-not $proc.HasExited) { $report.Add("note: still running after speechyaap+q; stopping"); Stop-Process -Id $proc.Id -Force }
Get-Process speechyaap -ErrorAction SilentlyContinue | Stop-Process -Force

$report.Add("----- spoken by Speechyaap -----")
foreach ($l in Get-Content $Log) { $report.Add($l) }
$report | Set-Content $Out
$report | ForEach-Object { Write-Output $_ }
exit $fail
