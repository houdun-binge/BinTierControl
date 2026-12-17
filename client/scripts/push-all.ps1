# Push to Gitee (origin) and GitHub (github) in parallel, print raw git output.
param(
    [switch]$NoGithub,
    [switch]$NoGitee
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$logDir = Join-Path $root '.git\push-logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null

$targets = @()
if (-not $NoGitee) { $targets += @{ Name = 'gitee'; Remote = 'origin' } }
if (-not $NoGithub) { $targets += @{ Name = 'github'; Remote = 'github' } }

$procs = @()
foreach ($t in $targets) {
    $out = Join-Path $logDir "$($t.Name).log"
    $err = "$out.err"
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $p = Start-Process -FilePath 'git' -ArgumentList @('push', $t.Remote, 'master') -WorkingDirectory $root -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
    $procs += [pscustomobject]@{ Name = $t.Name; Proc = $p; Out = $out; Err = $err; Watch = $sw }
}

foreach ($x in $procs) {
    $x.Proc.WaitForExit()
    $x.Watch.Stop()
    $body = @()
    if (Test-Path $x.Out) { $body += (Get-Content $x.Out -Raw) }
    if (Test-Path $x.Err) { $body += (Get-Content $x.Err -Raw) }
    $secs = [math]::Round($x.Watch.Elapsed.TotalSeconds, 2)
    Write-Host "--- $($x.Name) ($secs s) ---"
    $text = ($body -join '').Trim()
    if ($text) { Write-Host $text }
}
