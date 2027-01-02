# No real storage commands. Load only the functions and substitute storage and AIM.
$ErrorActionPreference = 'Stop'
$source = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\src\expand.ps1') -Raw
$null = [scriptblock]::Create($source)
. ([scriptblock]::Create($source.Substring($source.IndexOf('function Get-CheckedPartition'),$source.IndexOf('$mutex =')-$source.IndexOf('function Get-CheckedPartition'))))
$aim = 'Invoke-TestAim'
$unit = '00000A'
$letter = 'T'
$volumeId = 'test-volume'
function Get-Partition($DriveLetter) { [pscustomobject]@{DiskNumber=8;Size=$script:partitionBytes;Offset=1MB} }
function Get-Volume($Partition) { [pscustomobject]@{UniqueId=$script:identity;FileSystem=$script:fs;FileSystemLabel='PicoRam';HealthStatus='Healthy';Size=$script:partitionBytes-4096} }
function Get-Disk($Number) { [pscustomobject]@{NumberOfPartitions=1;FriendlyName='Arsenal Virtual';Size=$script:diskBytes} }
function Update-Disk($Number) {}
function Get-PartitionSupportedSize($InputObject) { [pscustomobject]@{SizeMax=$script:diskBytes-1MB} }
function Resize-Partition($InputObject,$Size,$Confirm) {
    if ($script:fail) {throw 'simulated'}
    $script:partitionBytes=$Size
}
function Invoke-TestAim {
    $script:LASTEXITCODE=0
    if (($args -join ' ') -eq '-l -u 00000A') {
        return "PhysicalDrive8 No image file. Size: $script:diskBytes bytes Virtual Memory $volumeId"
    }
    if (($args -join ' ') -ne '-e -u 00000A -s 1073741824') {throw 'unexpected mutation'}
    $script:edits++
    $script:diskBytes+=1GB
}
function Assert-Result($code,$changes) {
    $actual=Invoke-Expansion
    if ($actual -ne $code -or $script:edits -ne $changes) {throw "expected $code/$changes got $actual/$script:edits"}
}
$edits=0
$current=$diskBytes=3GB
$target=4GB
$partitionBytes=$diskBytes-1MB
$identity='other'
$fs='NTFS'
Assert-Result 10 0
$identity=$volumeId
$fs='exFAT'
Assert-Result 10 0
$fs='NTFS'
$target=2GB
Assert-Result 10 0
$target=4GB
$fail=$true
Assert-Result 13 1
$current=4GB
$fail=$false
Assert-Result 0 1
Assert-Result 11 1
$current=$diskBytes=3GB
$partitionBytes=$diskBytes-1MB
Assert-Result 0 2
'Expansion checks passed (7)'
