[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Source,
    [ValidateSet('smoke','missing','files','cycles','complete','fixed','launch-failure','reset-during-open','cursor-delay','controls','single','double','refused','repeat')]
    [string]$Mode='smoke',
    [string]$TargetDir=(Join-Path $env:TEMP 'vitality-native-validation'),
    [ValidatePattern('^[a-z-]+-[0-9]{8}-[0-9]{6}-[0-9]{3}$')]
    [string]$ReuseTestProfile,
    [switch]$SkipBuild,
    [switch]$Offline,
    [int]$TimeoutSeconds=0
)
$ErrorActionPreference='Stop'
function Get-Headroom {
    $memory=Get-CimInstance Win32_PerfFormattedData_PerfOS_Memory -Property AvailableMBytes,CommittedBytes,CommitLimit
    return [math]::Min([double]$memory.AvailableMBytes, ($memory.CommitLimit-$memory.CommittedBytes)/1MB)
}
if ((Get-Headroom) -lt 3072) {throw 'Insufficient free RAM or commit space for a safe desktop test'}
$root=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$sourcePath=(Resolve-Path -LiteralPath $Source).Path
$targetPath=[IO.Path]::GetFullPath($TargetDir)
$testConfig='{"identifier":"com.kingmo.vitality-keeper.nativeqa.x07","productName":"Vitality QA","app":{"windows":[{"label":"main","url":"dashboard.html","visible":false,"width":1024,"height":720,"decorations":false,"title":"Vitality QA"}]}}'
if (!$SkipBuild) {
    $options=@('build','--manifest-path',(Join-Path $root 'src-tauri/Cargo.toml'),'--target-dir',$targetPath,'--release','--locked','--features','diagnostics,tauri/custom-protocol')
    if ($Offline) { $options+='--offline' }
    # An environment change outlives the script scope in an interactive shell.
    $previousConfig=$env:TAURI_CONFIG
    try {
        $env:TAURI_CONFIG=$testConfig
        & cargo @options
        if ($LASTEXITCODE -ne 0) { throw 'Native QA build failed' }
    } finally {
        $env:TAURI_CONFIG=$previousConfig
    }
}
$binary=(Resolve-Path -LiteralPath (Join-Path $targetPath 'release/vitality-keeper.exe')).Path
if (!(rg -a -o -F 'com.kingmo.vitality-keeper.nativeqa.x07' $binary) -or !(rg -a -o -F 'audit_checkpoint' $binary)) {
    throw 'Not a diagnostics build'
}
if (Get-Process -Name 'vitality-keeper' -ErrorAction SilentlyContinue | Where-Object Path -eq $binary) {
    throw 'Another validation is running'
}
if (!$SkipBuild -and (Get-Headroom) -lt 3072) {throw 'Insufficient headroom after compilation, no test window started'}
$logs=Join-Path $targetPath ('reports/'+$Mode+'-'+[DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss-fff'))
$null=New-Item -ItemType Directory -Path $logs
$out=Join-Path $logs 'qa.log'
$err=Join-Path $logs 'webview.log'
$resources=Join-Path $logs 'resources.csv'
if (!$TimeoutSeconds) { $TimeoutSeconds=if ($Mode -eq 'complete') {10800} elseif ($Mode -eq 'cycles') {600} else {150} }
# A previous WebView2 instance may still own its folder while shutting down.
# Only the hidden child receives this override, never the user's installed app.
if ($ReuseTestProfile) {
    $prior=Get-Item -LiteralPath (Join-Path $targetPath "reports/$ReuseTestProfile")
    $data=Get-Item -LiteralPath (Join-Path $prior.FullName 'webview-data')
    if ($data.LinkType -or $prior.LinkType -or !(Test-Path -LiteralPath (Join-Path $prior.FullName 'qa.log'))) {
        throw 'Only an existing, non-linked native QA directory is allowed'
    }
    $active=Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -like "*$ReuseTestProfile*" }
    if ($active) {throw 'The requested diagnostic profile is still in use'}
    $profilePath=$data.FullName
} else {
    $profilePath=Join-Path $logs 'webview-data'
}
$overrides=@{
    WEBVIEW2_USER_DATA_FOLDER=$profilePath
    VK_TEST_SOURCE=$sourcePath
    VK_TEST_MODE=$Mode
    TAURI_CONFIG=$testConfig
}
if (!(Get-Command Start-Process).Parameters.ContainsKey('Environment')) {throw 'Use PowerShell 7.4 or later for isolated desktop checks'}
$p=Start-Process -FilePath $binary -WindowStyle Hidden -WorkingDirectory $root -PassThru -RedirectStandardOutput $out -RedirectStandardError $err -Environment $overrides
function Measure-ProcessTree([int]$RootId) {
    $all=@(Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$RootId OR Name LIKE 'msedgewebview2%'" -Property IDProcess,CreatingProcessID,PrivateBytes,WorkingSetPrivate,HandleCount,ThreadCount)
    $tree=[Collections.Generic.HashSet[uint32]]::new()
    $null=$tree.Add($RootId)
    do {
        $previous=$tree.Count
        foreach ($row in $all) {
            if ($tree.Contains($row.CreatingProcessID)) { $null=$tree.Add($row.IDProcess) }
        }
    } while ($previous -lt $tree.Count)
    $rows=@($all | Where-Object { $tree.Contains($_.IDProcess) })
    $total=@{ processes=$rows.Count }
    foreach ($metric in @('PrivateBytes','WorkingSetPrivate','HandleCount','ThreadCount')) {
        $total[$metric]=($rows | Measure-Object -Property $metric -Sum).Sum
    }
    return $total
}
$sampleDelay=if ($Mode -eq 'complete') {30000} else {1500}
$watch=[Diagnostics.Stopwatch]::StartNew()
"Running $Mode, isolated PID $($p.Id), reports $logs"
try {
    while (!$p.WaitForExit($sampleDelay)) {
        if ($watch.Elapsed.TotalSeconds -ge $TimeoutSeconds) {throw "QA timeout after $TimeoutSeconds s"}
        $headroom=Get-Headroom
        if ($headroom -lt 1536) {throw 'Desktop test stopped: low system memory or commit headroom'}
        $tree=Measure-ProcessTree $p.Id
        $p.Refresh()
        if ($p.HasExited) {break}
        [pscustomobject]@{elapsedMs=$watch.ElapsedMilliseconds; handles=$p.HandleCount; threads=$p.Threads.Count; cpuMs=[math]::Round($p.TotalProcessorTime.TotalMilliseconds); privateBytes=$p.PrivateMemorySize64; workingSetBytes=$p.WorkingSet64;
            headroomMB=[math]::Round($headroom);treeProcesses=$tree.processes; treePrivateBytes=$tree.PrivateBytes; treeResidentBytes=$tree.WorkingSetPrivate;
            treeHandles=$tree.HandleCount; treeThreads=$tree.ThreadCount} |
            Export-Csv -LiteralPath $resources -Append
    }
} finally {
    if (!$p.HasExited -and $p.Path -eq $binary) {Stop-Process -InputObject $p}
}
$lines=@(Get-Content -LiteralPath $out -Encoding utf8 | Where-Object {$_ -match '^VK_QA [0-9]+ [a-z-]+ [0-9]+$'})
$lines | Where-Object {$_ -match ' (failed|cycle|done|handover|controls|ready|completed-ms|replay-preview) '} | Select-Object -Last 12
if ($p.ExitCode -ne 0 -or !($lines -match ' done 0$') -or ($lines -match ' failed ')) {throw 'Native QA failed'}
if ($lines -match ' (position|size)-error [1-9]') {throw 'A break window missed the display bounds'}
if ($Mode -eq 'cursor-delay' -and !($lines -match ' advanced-in-order ')) {throw 'Write-order check missing'}
if ($Mode -eq 'complete') {
    $expected=0
    foreach ($line in $lines) {
        if ($line -match ' ready ([0-9]+)$') { $screens=[int]$Matches[1] }
        if ($line -match ' completed-ms ') { $expected+=$screens }
    }
    if (!$expected -or @($lines -match ' stopped ').Count -ne $expected) {throw 'Missing an end-of-playback receipt'}
}
if ($Mode -eq 'fixed') {
    $count=[int](($lines -match ' ready ')[0].Split(' ')[3])
    if (!$count -or @($lines -match ' stopped ').Count -ne $count) {throw 'Not all fixed timers stopped playback'}
}
if ($Mode -in @('single','double','refused','repeat')) {
    $screens=if ($Mode -eq 'single') {1} else {2}
    foreach ($event in @('start-command','cursor-write','selected','correct-screens')) {
        if (@($lines -match " $event ").Count -ne 1) {throw "Unexpected count for $event"}
    }
    if (@($lines -match ' ready-request ').Count -ne $screens -or !($lines -match " correct-screens $screens$")) {throw 'Missing screen acknowledgement'}
    if ($Mode -eq 'refused') {
        $retries=@($lines -match ' retry-click ' | ForEach-Object { $_.Split(' ')[3] })
        if ($retries.Count -ne $screens -or @($retries | Sort-Object -Unique).Count -ne $screens) {throw 'Expected exactly one recovery click per screen'}
    }
    $lines | Where-Object {$_ -match ' (intent|ready-request|correct-screens|source-sets|play-calls|clicked|cursor-write|retry-click) '}
}
if ($Mode -eq 'controls') {
    foreach ($event in @('drift-ms','control-ms')) {
        $values=@($lines | Where-Object {$_ -like "* $event *"} | ForEach-Object {[int]$_.Split(' ')[3]} | Sort-Object)
        if ($values.Count -lt 100) {throw "Not enough $event samples"}
        $index=[math]::Ceiling(0.95*$values.Count)-1
        "$event N=$($values.Count) P95=$($values[$index]) max=$($values[-1])"
    }
}
if ($Mode -eq 'cycles' -and @($lines -match ' cycle ').Count -ne 100) {throw 'Not all open-close cycles finished'}
"Exit $($p.ExitCode), $($watch.ElapsedMilliseconds) ms, $(@($lines -match ' closed ').Count) verified closes, $(@(Get-Content -LiteralPath $err).Count) WebView diagnostics"
