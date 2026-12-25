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
$env:SPEECHYAAP_LATENCY = "1"
$ErrLog = Join-Path $Work "stderr.log"
$proc = Start-Process -FilePath $Exe -ArgumentList @("--speech-log", $Log, "--exit-after", "900", "--config", $Cfg) -PassThru -RedirectStandardError $ErrLog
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

# --- Switching between applications: each must be named, not a fixed path
function Switch-Check([string]$name, [scriptblock]$start, [string]$pattern) {
    Mark "app-$name"
    $p = & $start
    Start-Sleep -Seconds 4
    $script:report.Add("front window ($name): $(Front)")
    $t = Section "app-$name"
    $script:report.Add("  heard ($name): $($t -replace "`n", ' | ')")
    if ($t -match $pattern) { $script:report.Add("PASS: switching to $name names it") }
    else { $script:report.Add("FAIL: switching to $name names it"); $script:fail = 1 }
    if ($t -match '[A-Za-z]:\\[^ |]*\\') { $script:report.Add("FAIL: $name read a full path"); $script:fail = 1 }
    return $p
}
$apps = @()
$apps += Switch-Check "explorer" { Start-Process explorer.exe -ArgumentList $env:USERPROFILE -PassThru } "(?i)runneradmin|explorer|folder|items"
$apps += Switch-Check "notepad2" { Start-Process notepad -PassThru } "(?i)notepad"
$apps += Switch-Check "settings" { Start-Process "ms-settings:" -PassThru } "(?i)settings"
$apps += Switch-Check "control" { Start-Process control.exe -PassThru } "(?i)control panel"
$apps += Switch-Check "wordpad-or-paint" { Start-Process mspaint -PassThru } "(?i)paint"
Get-Process notepad, mspaint, SystemSettings -ErrorAction SilentlyContinue | Stop-Process -Force
(New-Object -ComObject Shell.Application).Windows() | ForEach-Object { $_.Quit() }
Start-Sleep -Seconds 2

# --- Staying responsive: a window floods output while we type elsewhere
Mark "flood-start"
$flood = Start-Process cmd.exe -ArgumentList "/c", "for /L %i in (1,1,2000000) do @echo flooding line %i" -PassThru
Start-Sleep -Seconds 3
$np3 = Start-Process notepad -PassThru
Start-Sleep -Seconds 3
$missed = 0; $tries = 0
$t0 = Get-Date
while (((Get-Date) - $t0).TotalSeconds -lt 120) {
    $tries++
    $c = [char](97 + ($tries % 26))
    Mark "flood-$tries"
    Keys "type:$c"
    Start-Sleep -Milliseconds 700
    $heard = Section "flood-$tries"
    if ($heard -notmatch "(?m)^$c$") { $missed++ }
    if ($proc.HasExited) { $report.Add("FAIL: Speechyaap exited during the flood (code $($proc.ExitCode))"); $fail = 1; break }
}
$report.Add("flood: $missed of $tries typed letters were not echoed within 0.7 s")
if ($missed -le [math]::Max(2, $tries / 20)) { $report.Add("PASS: stays responsive while another window floods output") } else { $report.Add("FAIL: stays responsive while another window floods output"); $fail = 1 }
Stop-Process -Id $flood.Id -Force -ErrorAction SilentlyContinue
Get-Process conhost -ErrorAction SilentlyContinue | Where-Object { $_.StartTime -gt $t0.AddSeconds(-10) } | Out-Null
Mark "after-flood"
Keys "type:z"
Start-Sleep -Seconds 1
Check "after-flood" "(?m)^z$" "still echoes after the flood stops"
$sp = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
if ($sp) { $report.Add("speechyaap: cpu $([math]::Round($sp.CPU,1)) s, memory $([math]::Round($sp.WorkingSet64/1MB)) MB, threads $($sp.Threads.Count)") }
Stop-Process -Id $np3.Id -Force -ErrorAction SilentlyContinue

# --- quit
Mark "quit"
Keys "key:speechyaap+q"
Start-Sleep -Seconds 3
if (-not $proc.HasExited) { $report.Add("note: still running after speechyaap+q; stopping"); Stop-Process -Id $proc.Id -Force }
Get-Process speechyaap -ErrorAction SilentlyContinue | Stop-Process -Force

$report.Add("----- stderr (latency, warnings) -----")
if (Test-Path $ErrLog) { Get-Content $ErrLog | Select-String -Pattern "latency: |WARN|ERROR|panic|slow" | Select-Object -Last 400 | ForEach-Object { $report.Add($_.Line) } }
$report.Add("----- spoken by Speechyaap -----")
foreach ($l in Get-Content $Log) { $report.Add($l) }
$report | Set-Content $Out
$report | ForEach-Object { Write-Output $_ }
exit $fail
