# Speechyaap with the bundled natural voice (as users get it), not the silent
# test voice: say all through a long document, then typing and checks that it
# still answers, for 4 minutes. The real voice paces speech, as on a real PC.
param(
    [string]$Exe = "target\release\speechyaap.exe",
    [string]$Out = "windows-voice-report.txt"
)
$ErrorActionPreference = "Continue"
$Exe = (Resolve-Path $Exe).Path
$Work = Join-Path $env:TEMP "speechyaap-voice"
Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $Work | Out-Null
$Log = Join-Path $Work "speech.log"
$Cfg = Join-Path $Work "speechyaap.toml"
Set-Content $Cfg "[general]`nauto_say_all = false`nannounce_startup = true`n[speech]`nsynth = `"auto`"`nrate = 90`nauto_language = false`n"
New-Item -ItemType File -Force $Log | Out-Null
$report = New-Object System.Collections.Generic.List[string]
$fail = 0
function Keys([string]$spec) { & $Exe --send-keys $spec | Out-Null; Start-Sleep -Milliseconds 300 }
function Mark([string]$name) { Add-Content $Log "=== $name" }
function Section([string]$name) {
    $on = $false; $out = @()
    foreach ($l in Get-Content $Log) {
        if ($l -eq "=== $name") { $on = $true; continue }
        if ($on -and $l.StartsWith("=== ")) { break }
        if ($on) { $out += $l }
    }
    return ($out -join "`n")
}

$devices = Get-CimInstance Win32_SoundDevice -ErrorAction SilentlyContinue | ForEach-Object { $_.Name }
$report.Add("sound devices: $($devices -join '; ')")
$report.Add("audio service: $((Get-Service Audiosrv -ErrorAction SilentlyContinue).Status)")
$env:SPEECHYAAP_LATENCY = "1"
$ErrLog = Join-Path $Work "stderr.log"
$proc = Start-Process -FilePath $Exe -ArgumentList @("--speech-log", $Log, "--exit-after", "900", "--config", $Cfg) -PassThru -RedirectStandardError $ErrLog
Start-Sleep -Seconds 8
$voice = Get-Content $ErrLog -ErrorAction SilentlyContinue | Select-String "speech: using" | Select-Object -First 1
$report.Add("voice: $voice")

$doc = Join-Path $Work "long.txt"
Set-Content $doc (1..120 | ForEach-Object { "Line $_ is read aloud." })
$np = Start-Process notepad -ArgumentList $doc -PassThru
Start-Sleep -Seconds 4
Mark "sayall"
Keys "key:control+home|key:speechyaap+a"
$seen = @()
for ($i = 1; $i -le 12; $i++) {
    Start-Sleep -Seconds 10
    $m = [regex]::Matches((Section "sayall"), "Line (\d+) is") | ForEach-Object { [int]$_.Groups[1].Value }
    $seen += [int](($m | Measure-Object -Maximum).Maximum)
}
$report.Add("say all progress every 10 s: $($seen -join ', ')")
if ($seen[-1] -ge 120) { $report.Add("PASS: say all with the real voice reads to the end") } else { $report.Add("FAIL: say all with the real voice reads to the end"); $fail = 1 }
Keys "key:control"

$dead = 0; $round = 0; $t1 = Get-Date
while (((Get-Date) - $t1).TotalSeconds -lt 240) {
    $round++
    Keys "key:control+end|type: word$round"
    Mark "probe-$round"
    Keys "key:speechyaap+t"
    Start-Sleep -Seconds 2
    if ((Section "probe-$round").Trim() -eq "") { $dead++ }
    if ($proc.HasExited) { $report.Add("FAIL: Speechyaap exited (code $($proc.ExitCode))"); $fail = 1; break }
}
$report.Add("typing and checks: $round rounds, $dead without an answer")
if ($dead -le 1) { $report.Add("PASS: keeps answering with the real voice") } else { $report.Add("FAIL: keeps answering with the real voice"); $fail = 1 }
$recov = (Get-Content $Log | Where-Object { $_ -match "recovered from an error" }).Count
$report.Add("restarts after an error: $recov")
if ($recov -gt 0) { $fail = 1 }
Get-Process speechyaap -ErrorAction SilentlyContinue | ForEach-Object { $report.Add("process $($_.Id): cpu $([math]::Round($_.CPU,1)) s, memory $([math]::Round($_.WorkingSet64/1MB)) MB, threads $($_.Threads.Count)") }
Keys "key:speechyaap+q"
Start-Sleep -Seconds 3
Get-Process speechyaap, notepad -ErrorAction SilentlyContinue | Stop-Process -Force

$report.Add("----- stderr -----")
if (Test-Path $ErrLog) { Get-Content $ErrLog | Select-String -Pattern "speech:|audio|neural|sapi|WARN|ERROR|panic|stalled" | Select-Object -Last 200 | ForEach-Object { $report.Add($_.Line) } }
$report.Add("----- spoken -----")
foreach ($l in Get-Content $Log | Select-Object -First 300) { $report.Add($l) }
$report | Set-Content $Out
$report | ForEach-Object { Write-Output $_ }
exit $fail
