. "$PSScriptRoot\lib\orvyn-test.ps1"
$log = "D:\build\qa\failfast-close.log"
$dialogs = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -match 'Fail Fast|Исключение Fail Fast' })
Add-Content -Path $log -Value "$(Get-Date -Format HH:mm:ss.fff) seen=$($dialogs.Count)" -Encoding UTF8
Close-FailFastDialogs
Start-Sleep -Milliseconds 300
$after = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -match 'Fail Fast|Исключение Fail Fast' })
Add-Content -Path $log -Value "$(Get-Date -Format HH:mm:ss.fff) after=$($after.Count)" -Encoding UTF8
