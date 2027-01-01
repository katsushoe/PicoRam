# Run elevated on an installed copy. Use isolated names, never execute the test tasks.
$ErrorActionPreference = 'Stop'
$env:PICORAM_APP = Join-Path (Get-ItemPropertyValue HKLM:\SOFTWARE\PicoRam InstallDir) 'picoram.exe'
$prefix = 'PicoRam-Test-' + [guid]::NewGuid().ToString('N')
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$source = Get-Content (Join-Path $PSScriptRoot '..\src\startup.ps1') -Raw
$source = $source.Replace('RamDrive-Logon-',"$prefix-OldLogon-").Replace('RamDrive-Boot-',"$prefix-OldBoot-")
$script = [scriptblock]::Create($source.Replace('PicoRam-Logon-',"$prefix-Logon-").Replace('PicoRam-Boot-',"$prefix-Boot-"))
$scheduler = New-Object -ComObject Schedule.Service
$scheduler.Connect()
$tasks = $scheduler.GetFolder('\')
function Set-TestStartup($setting,$expected = '') {
    $env:PICORAM_SETTING = $setting
    $env:PICORAM_PREVIOUS = $expected
    & $script
}
try {
    if ((Set-TestStartup read) -ne 'off') { throw 'Initial state' }
    if ((Set-TestStartup '--logon') -ne '--logon') { throw 'Tray only' }
    $initial = '--logon T:|64|NTFS|0|0'
    $updated = '--logon T:|128|NTFS|0|0'
    if ((Set-TestStartup $initial) -ne $initial) { throw 'Pair' }
    $disk = $tasks.GetTask("$prefix-Boot-$sid").Definition
    $tray = $tasks.GetTask("$prefix-Logon-$sid").Definition
    if ($disk.Triggers.Item(1).Type -ne 8 -or $disk.Principal.LogonType -ne 5 -or
        $tray.Triggers.Item(1).Type -ne 9 -or $tray.Principal.LogonType -ne 3 -or
        $tray.Triggers.Item(1).Delay -notin @('', 'PT0S', $null)) { throw 'Trigger or principal' }
    if ((Set-TestStartup $updated $initial) -ne $updated) { throw 'Resize' }
    try { Set-TestStartup $initial $initial; throw 'Stale write allowed' }
    catch { if ($_.Exception.Message -ne 'Task changed') { throw } }
    if ((Set-TestStartup read) -ne $updated) { throw 'Stale write' }
    if ((Set-TestStartup '--logon') -ne '--logon') { throw 'Disable boot' }
    if ((Set-TestStartup off) -ne 'off') { throw 'Disable tray' }
    'PASS tray, boot, resize, conflict, disable'
} finally {
    foreach ($key in "$prefix-Boot-$sid","$prefix-Logon-$sid") {
        try { $tasks.DeleteTask($key,0) } catch { if ($_.Exception.HResult -ne -2147024894) { throw } }
    }
}
