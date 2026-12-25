# One-shot StrataRouter restart (stop task + free 9931 + start task). ASCII only.
Stop-ScheduledTask -TaskName 'StrataRouter' -ErrorAction SilentlyContinue
Start-Sleep -Seconds 1
Get-NetTCPConnection -State Listen -LocalPort 9931 -ErrorAction SilentlyContinue |
  ForEach-Object { Stop-Process -Id $_.OwningProcess -Force -ErrorAction SilentlyContinue }
Start-Sleep -Seconds 1
Start-ScheduledTask -TaskName 'StrataRouter'
exit 0
