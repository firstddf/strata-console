# Admin-only setup: register the StrataRouter scheduled task (SYSTEM, AtStartup, no time limit)
# and add the LAN firewall rule for TCP 9931. Pure ASCII. Writes admin-install-result.txt.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSCommandPath
$result = Join-Path $root 'admin-install-result.txt'
try {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $pr = New-Object Security.Principal.WindowsPrincipal($id)
    if (-not $pr.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'not elevated' }
    $user = $id.Name

    Get-NetFirewallRule -DisplayName 'Strata Router 9931' -ErrorAction SilentlyContinue | Remove-NetFirewallRule
    New-NetFirewallRule -DisplayName 'Strata Router 9931' -Direction Inbound -Protocol TCP -LocalPort 9931 -Action Allow -Profile Private -Enabled True | Out-Null

    Unregister-ScheduledTask -TaskName 'StrataRouter' -Confirm:$false -ErrorAction SilentlyContinue
    $action = New-ScheduledTaskAction -Execute 'cmd.exe' -Argument ('/c "' + $root + '\run-strata-router.bat"') -WorkingDirectory $root
    $trigger = New-ScheduledTaskTrigger -AtStartup
    $principal = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Highest
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
    Register-ScheduledTask -TaskName 'StrataRouter' -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Description 'Strata lazy router on TCP 9931: API up at boot, model loads on first request, unloads after idle.' -Force | Out-Null

    Start-ScheduledTask -TaskName 'StrataRouter'
    $t = Get-ScheduledTask -TaskName 'StrataRouter'
    $ti = Get-ScheduledTaskInfo -TaskName 'StrataRouter'
    $fw = Get-NetFirewallRule -DisplayName 'Strata Router 9931'
    @(
        "OK user=$user",
        "task=$($t.TaskName) state=$($t.State) runlevel=$($t.Principal.RunLevel) userid=$($t.Principal.UserId) actions=$($t.Actions[0].Execute) $($t.Actions[0].Arguments)",
        "triggers=$($t.Triggers | ForEach-Object { $_.CimClass.CimClassName })",
        "execution_time_limit=$($t.Settings.ExecutionTimeLimit) multiple_instances=$($t.Settings.MultipleInstances)",
        "last_result=$($ti.LastTaskResult) last_run=$($ti.LastRunTime)",
        "firewall=$($fw.DisplayName) enabled=$($fw.Enabled) direction=$($fw.Direction) action=$($fw.Action)"
    ) | Set-Content -Encoding ASCII $result
    exit 0
} catch {
    "ERROR: $($_.Exception.Message)" | Set-Content -Encoding ASCII $result
    exit 1
}
