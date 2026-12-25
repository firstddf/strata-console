# StrataRouter control helper (no desktop app needed).
# Usage (normal user):   powershell -ExecutionPolicy Bypass -File <ROUTER_DIR>\strata-router.ps1 status
# Actions: status, load, unload, web, key, logs [N], start, stop, restart,
#          service-on, service-off (toggle boot autostart of the \StrataRouter task)
# start/stop/restart ask for UAC once (Task Scheduler needs elevation).
[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [ValidateSet('status', 'load', 'unload', 'web', 'key', 'logs', 'start', 'stop', 'restart', 'service-on', 'service-off', '_admin-start', '_admin-stop', '_admin-task-enable', '_admin-task-disable')]
    [string]$Action = 'status',
    [Parameter(Position = 1)]
    [string]$Value = ''
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$base = 'http://127.0.0.1:9931'
$keyFile = Join-Path $root 'api-key.txt'
$key = if (Test-Path $keyFile) { (Get-Content -Raw $keyFile).Trim() } else { '' }
$headers = @{ Authorization = "Bearer $key" }

function Get-Health {
    try { return Invoke-RestMethod -Uri "$base/health" -TimeoutSec 3 } catch { return $null }
}
function Test-IsAdmin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    return (New-Object Security.Principal.WindowsPrincipal($id)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}
function Invoke-Elevated([string]$sub) {
    $a = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Hidden', '-File', $PSCommandPath, $sub)
    $p = Start-Process -FilePath 'powershell.exe' -Verb RunAs -ArgumentList $a -PassThru -Wait
    return $p.ExitCode
}
function Show-Status {
    $h = Get-Health
    if (-not $h) { Write-Host "StrataRouter: DOWN (no answer at $base)"; return $false }
    Write-Host "StrataRouter: UP   model=$($h.model)   loaded=$($h.loaded)   max_context=$($h.max_context)   api_key_required=$($h.api_key)"
    try {
        $m = Invoke-RestMethod -Uri "$base/v1/models" -Headers $headers -TimeoutSec 5
        foreach ($x in $m.data) { Write-Host "  model id=$($x.id)  status=$($x.status.value)  ctx=$($x.max_model_len)" }
        $s = Invoke-RestMethod -Uri "$base/v1/status" -Headers $headers -TimeoutSec 5
        Write-Host "  uptime_s=$($s.uptime_s)  requests=$($s.activity.requests)  in_flight=$($s.activity.in_flight)"
    } catch { Write-Host "  (models/status with key failed: $($_.Exception.Message))" }
    $eng = @(Get-Process -Name strata, strata-vision -ErrorAction SilentlyContinue)
    Write-Host "  engine processes: $($eng.Count)"
    $gpu = & nvidia-smi --query-gpu=memory.used,memory.free --format=csv,noheader 2>$null
    if ($gpu) { Write-Host "  gpu (used, free): $gpu" }
    return $true
}
function Test-Port9931 {
    return [bool](Get-NetTCPConnection -State Listen -LocalPort 9931 -ErrorAction SilentlyContinue | Select-Object -First 1)
}

switch ($Action) {
    'status' { [void](Show-Status) }
    'key' { Write-Output $key }
    'web' { Start-Process "$base/" }
    'logs' {
        $n = 30
        if ($Value -match '^\d+$') { $n = [int]$Value }
        $log = Join-Path $root 'logs\strata-router-service.log'
        if (Test-Path $log) { Get-Content $log -Tail $n } else { Write-Output "no log at $log" }
    }
    'load' {
        Write-Output 'POST /load (waits for the engine; can take 20-60 s) ...'
        $r = Invoke-WebRequest -Uri "$base/load" -Method Post -Headers $headers -ContentType 'application/json' -Body '{}' -TimeoutSec 900 -UseBasicParsing
        Write-Output $r.Content
    }
    'unload' {
        $r = Invoke-WebRequest -Uri "$base/unload" -Method Post -Headers $headers -ContentType 'application/json' -Body '{}' -TimeoutSec 60 -UseBasicParsing
        Write-Output $r.Content
    }
    'start' {
        if (Get-Health) { Write-Output 'StrataRouter: already UP'; break }
        try { $ec = Invoke-Elevated '_admin-start' } catch { Write-Output "UAC cancelled or failed: $($_.Exception.Message)"; exit 1 }
        if ($ec -ne 0) { Write-Output "elevated start failed (exit $ec)"; exit 1 }
        $ok = $false
        for ($i = 0; $i -lt 40; $i++) { if (Get-Health) { $ok = $true; break }; Start-Sleep -Milliseconds 500 }
        if ($ok) { Write-Output 'StrataRouter: started' } else { Write-Output 'StrataRouter: did not answer after start'; exit 1 }
    }
    'stop' {
        # release the engine first (best effort, no admin needed), then end the task + listener as admin
        try { Invoke-WebRequest -Uri "$base/unload" -Method Post -Headers $headers -ContentType 'application/json' -Body '{}' -TimeoutSec 30 -UseBasicParsing | Out-Null } catch {}
        try { $ec = Invoke-Elevated '_admin-stop' } catch { Write-Output "UAC cancelled or failed: $($_.Exception.Message)"; exit 1 }
        if ($ec -ne 0) { Write-Output "elevated stop failed (exit $ec)"; exit 1 }
        Start-Sleep -Seconds 1
        if (Test-Port9931) { Write-Output 'WARNING: 9931 still listening'; exit 1 } else { Write-Output 'StrataRouter: stopped' }
    }
    'restart' {
        try { Invoke-WebRequest -Uri "$base/unload" -Method Post -Headers $headers -ContentType 'application/json' -Body '{}' -TimeoutSec 30 -UseBasicParsing | Out-Null } catch {}
        try { $ec = Invoke-Elevated '_admin-stop' } catch { Write-Output "UAC cancelled or failed: $($_.Exception.Message)"; exit 1 }
        if ($ec -ne 0) { Write-Output "elevated stop failed (exit $ec)"; exit 1 }
        Start-Sleep -Seconds 1
        try { $ec = Invoke-Elevated '_admin-start' } catch { Write-Output "UAC cancelled or failed: $($_.Exception.Message)"; exit 1 }
        if ($ec -ne 0) { Write-Output "elevated start failed (exit $ec)"; exit 1 }
        $ok = $false
        for ($i = 0; $i -lt 40; $i++) { if (Get-Health) { $ok = $true; break }; Start-Sleep -Milliseconds 500 }
        if ($ok) { Write-Output 'StrataRouter: restarted (model unloaded)'; } else { Write-Output 'StrataRouter: did not answer after restart'; exit 1 }
    }
    'service-on' {
        # boot autostart only: enable the scheduled task; running instance untouched
        try { $ec = Invoke-Elevated '_admin-task-enable' } catch { Write-Output "UAC cancelled or failed: $($_.Exception.Message)"; exit 1 }
        if ($ec -ne 0) { Write-Output "elevated enable failed (exit $ec)"; exit 1 }
        Write-Output 'StrataRouter task: boot autostart ENABLED'
        exit 0
    }
    'service-off' {
        # boot autostart only: disable the scheduled task; running instance untouched
        try { $ec = Invoke-Elevated '_admin-task-disable' } catch { Write-Output "UAC cancelled or failed: $($_.Exception.Message)"; exit 1 }
        if ($ec -ne 0) { Write-Output "elevated disable failed (exit $ec)"; exit 1 }
        Write-Output 'StrataRouter task: boot autostart DISABLED (running instance untouched)'
        exit 0
    }
    '_admin-start' {
        if (-not (Test-IsAdmin)) { Write-Error 'administrator required'; exit 1 }
        Start-ScheduledTask -TaskName 'StrataRouter'
        exit 0
    }
    '_admin-stop' {
        if (-not (Test-IsAdmin)) { Write-Error 'administrator required'; exit 1 }
        try { Stop-ScheduledTask -TaskName 'StrataRouter' -ErrorAction SilentlyContinue } catch {}
        Start-Sleep -Seconds 1
        foreach ($c in @(Get-NetTCPConnection -State Listen -LocalPort 9931 -ErrorAction SilentlyContinue)) {
            try { Stop-Process -Id $c.OwningProcess -Force -ErrorAction Stop } catch {}
        }
        exit 0
    }
    '_admin-task-enable' {
        if (-not (Test-IsAdmin)) { Write-Error 'administrator required'; exit 1 }
        Enable-ScheduledTask -TaskName 'StrataRouter'
        exit 0
    }
    '_admin-task-disable' {
        if (-not (Test-IsAdmin)) { Write-Error 'administrator required'; exit 1 }
        Disable-ScheduledTask -TaskName 'StrataRouter'
        exit 0
    }
}
