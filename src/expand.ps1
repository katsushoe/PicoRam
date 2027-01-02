$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$letter = $env:PICORAM_LETTER
$volumeId = $env:PICORAM_VOLUME
$aim = $env:PICORAM_AIM
$unit = $env:PICORAM_NUMBER
$current = [long]$env:PICORAM_CURRENT
$target = [long]$env:PICORAM_TARGET

function Get-CheckedPartition {
    $partition = Get-Partition -DriveLetter $letter
    $volume = Get-Volume -Partition $partition
    $disk = Get-Disk -Number $partition.DiskNumber
    if ($volume.UniqueId -ne $volumeId -or $volume.FileSystem -ne 'NTFS' -or
        $volume.FileSystemLabel -notin 'PicoRam','RamDrive' -or $volume.HealthStatus -ne 'Healthy' -or
        $partition.IsBoot -or $partition.IsSystem -or $partition.IsReadOnly -or
        $disk.NumberOfPartitions -ne 1 -or $disk.IsOffline -or $disk.IsReadOnly -or
        $disk.FriendlyName -notlike 'Arsenal Virtual*' -or $partition.Offset -ne 1MB) {
        throw 'Unexpected disk'
    }
    return $partition
}
function Invoke-Expansion {
    $failure = 10
    try {
        if ($letter -cnotmatch '^[D-Z]$' -or $unit -cnotmatch '^[A-F0-9]{6}$' -or
            $current -lt 64MB -or $target -lt $current -or $target -ge 2TB -or
            $current % 1MB -or $target % 1MB) { return 10 }
        $p = Get-CheckedPartition
        $n = $p.DiskNumber
        $query = (& $aim -l -u $unit | Out-String)
        if ($LASTEXITCODE -ne 0 -or !$query.Contains($volumeId) -or
            $query -notmatch ('PhysicalDrive' + $n + '\s') -or
            !$query.Contains(('Size: ' + $current + ' bytes')) -or
            !$query.Contains('No image file.') -or !$query.Contains('Virtual Memory')) { return 10 }
        if ($target -gt $current) {
            if ((Get-Disk -Number $n).Size -ne $current) { return 10 }
            $failure = 14
            # AIM accepts the increment in bytes, not the final capacity.
            $null = & $aim -e -u $unit -s ($target - $current)
            if ($LASTEXITCODE -ne 0) { return 14 }
        }
        $failure = 13
        $null = Update-Disk -Number $n
        $p = Get-CheckedPartition
        if ($p.DiskNumber -ne $n -or (Get-Disk -Number $n).Size -ne $target) { return 13 }
        $max = (Get-PartitionSupportedSize -InputObject $p).SizeMax
        if ($max -lt ($target - 2MB) -or $max -gt ($target - $p.Offset) -or $max -lt $p.Size) { return 13 }
        if ($p.Size -lt $max) {
            $null = Resize-Partition -InputObject $p -Size $max -Confirm:$false
        } elseif ($current -eq $target) { return 11 }
        $after = Get-CheckedPartition
        if ($after.DiskNumber -ne $n -or $after.Size -ne $max -or
            (Get-Volume -Partition $after).Size -lt ($max - 1MB)) { return 13 }
        return 0
    } catch { return $failure }
}

$mutex = [Threading.Mutex]::new($false, 'Global\PicoRam.Expand')
try {
    if (!$mutex.WaitOne(0)) { exit 12 }
    try { $code = Invoke-Expansion } finally { $mutex.ReleaseMutex() }
    exit $code
} finally { $mutex.Dispose() }
