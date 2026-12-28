# Run with -Plugin pointing at the pinned Vibepollo 2.0.0 SunshinePlaynite folder.
param([Parameter(Mandatory)][string]$Plugin)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$stage = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path $stage | Out-Null
try {
    foreach ($file in 'SunshinePlaynite.psm1','extension.yaml') {
        Copy-Item -LiteralPath (Join-Path $Plugin $file) -Destination $stage
    }
    & python (Join-Path $PSScriptRoot 'playnite_action.py') $stage
    if ($LASTEXITCODE -or (Get-Content (Join-Path $stage 'extension.yaml')) -notcontains 'Version: 0.4.14.3') {
        throw 'Playnite staging failed'
    }
    # Parse the real module. Load only the event and serialization functions, never its I/O.
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile(
        (Join-Path $stage 'SunshinePlaynite.psm1'), [ref]$null, [ref]$errors)
    if ($errors) { throw ($errors | Out-String) }
    $functions = 'Get-PlayniteGames','Get-GameActionInfo','Set-StartedAction','Get-StartedAction','Get-StartedExecutable','Build-StatusPayload',
                 'Normalize-GameId','Send-StatusMessage','OnGameStarted','OnGameStopped','Sync-LauncherConnectionActiveGame'
    foreach ($node in $ast.EndBlock.Statements) {
        if (($node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -in $functions) -or
            $node.Extent.Text.StartsWith('if (-not (Get-Variable -Name RubylightPlayActions')) {
            . ([scriptblock]::Create($node.Extent.Text))
        }
    }
} finally {
    Remove-Item -LiteralPath $stage -Recurse -Force
}

function Write-Log {}
function Write-DebugLog {}
function Test-SunshineLaunchedGame { return $true }
function Remove-SunshineLaunchedGame { return $true }
function Remove-PendingLauncherGame {}
function Send-JsonMessage {}
function Send-PayloadToLauncherConnections($Payload) {
    $script:messages += ($Payload | ConvertFrom-Json).status
    return 1
}
function Get-RunningGames { return $script:running }
function Get-CategoryNamesMap { @{} }
function Get-LibraryPluginMap { @{} }
function Get-BoxArtPath { '' }
function Get-IconPath { '' }
$entry = @{Id=[guid]::NewGuid(); GameId='21690'; Name='Renamed'; CategoryIds=@(); GameActions=@(); InstallDirectory=''}
$PlayniteApi = [pscustomobject]@{ Database = @{ Games = @($entry) } }
$export = Get-PlayniteGames
if ($export.id -ne $entry.Id -or $export.gameId -ne '21690') { throw 'Missing store app ID' }
$PlayniteApi | Add-Member ScriptMethod ExpandGameVariables {
    param($game, $value)
    if ($value -is [string]) { return $value.Replace('{PlayniteDir}', 'D:\Portable') }
    $dir = $this.ExpandGameVariables($game, $game.InstallDirectory)
    return @{ Path = $value.Path.Replace('{InstallDir}', $dir)
              WorkingDir = $value.WorkingDir.Replace('{InstallDir}', $dir) }
}
function Assert-Started($game, $exe, $dir, $index = -1) {
    $status = $script:messages[$index]
    if ($status.name -ne 'gameStarted' -or $status.id -ne $game.Id -or $status.installDir -ne $dir -or
        $status.exe -ne $exe -or $status.PSObject.Properties['pid']) { throw ($status | ConvertTo-Json) }
}

$messages = @()
$first = @{ Type='File'; IsPlayAction=$true; Path='C:\Tools\Other.exe'; Arguments='--test'; WorkingDir='' }
$second = @{ Type='File'; IsPlayAction=$true; Path='"D:\My Game\Play.exe"'; WorkingDir='' }
$a = @{ Id=[guid]::NewGuid(); Name='A'; InstallDirectory=''; GameActions=@($first,$second) }
OnGameStarted @{ Game=$a; SourceAction=$second; StartedProcessId=$PID }
Assert-Started $a 'D:\My Game\Play.exe' ''
$snapshot = Get-GameActionInfo $a
if (!$snapshot.filePlay -or $snapshot.exe -ne $first.Path -or $snapshot.args -ne '--test') { throw 'Snapshot changed' }

$relative = @{ Type='File'; IsPlayAction=$true; Path='Bin\Play.exe'; WorkingDir='{InstallDir}' }
$b = @{ Id=[guid]::NewGuid(); Name='B'; InstallDirectory='{PlayniteDir}\B'; GameActions=@($first,$relative) }
OnGameStarted @{ Game=$b; SourceAction=$relative; StartedProcessId=0 }
Assert-Started $b 'D:\Portable\B\Bin\Play.exe' 'D:\Portable\B'
# A Fullscreen launcher has no target id and replays each running game.
$running = @($a,$b)
$messages = @()
Sync-LauncherConnectionActiveGame -Guid 'fullscreen' -Conn @{GameId=''}
if ($messages.Count -ne 2) { throw 'Missing Fullscreen replay' }
Assert-Started $a 'D:\My Game\Play.exe' '' 0
Assert-Started $b 'D:\Portable\B\Bin\Play.exe' 'D:\Portable\B' 1

OnGameStopped @{Game=$a}
if ($global:RubylightPlayActions.ContainsKey($a.Id.ToString())) { throw 'Stopped game still cached' }
# A shared library folder cannot identify an ambiguous or unresolved File action.
$a.InstallDirectory = '{PlayniteDir}\Games'
$running = @($a)
$messages = @()
Sync-LauncherConnectionActiveGame -Guid 'fullscreen' -Conn @{GameId=''}
Assert-Started $a '' ''
foreach ($path in 'Game.exe','{Missing}\Game.exe') {
    OnGameStarted @{Game=$a; SourceAction=@{Type='File'; IsPlayAction=$true; Path=$path; WorkingDir=''}}
    Assert-Started $a '' ''
}
OnGameStarted @{Game=$a; SourceAction=@{Type='URL'; IsPlayAction=$true; Path='steam://run/1'}}
Assert-Started $a '' 'D:\Portable\Games'
$a.GameActions = @()
OnGameStarted @{Game=$a}
Assert-Started $a '' 'D:\Portable\Games'
$a.InstallDirectory = ''
$a.GameActions = @(@{ Type='File'; IsPlayAction=$true; Path='Test.exe'; WorkingDir='C:\Games\A' })
OnGameStarted @{Game=$a}
Assert-Started $a 'C:\Games\A\Test.exe' ''
$a.GameActions[0].WorkingDir = ''
OnGameStarted @{Game=$a; StartedProcessId=$PID}
Assert-Started $a '' ''
$a.GameActions[0].IsPlayAction = $false
$a.GameActions[0].Path = 'C:\Tools\Uninstall.exe'
OnGameStarted @{Game=$a}
Assert-Started $a '' ''
OnGameStarted @{Game=$b; SourceAction=@{Type='Script'; IsPlayAction=$true}; StartedProcessId=$PID}
Assert-Started $b '' 'D:\Portable\B'
$relative.Path = '{InstallDir}\Play.exe'
OnGameStarted @{Game=$b; SourceAction=$relative}
Assert-Started $b 'D:\Portable\B\Play.exe' 'D:\Portable\B'
$emu = @{ Type='Emulator'; IsPlayAction=$true; EmulatorId=[guid]::NewGuid() }
$PlayniteApi.Database = @{ Emulators=@(@{Id=$emu.EmulatorId; InstallDir='D:\Emulator'}) }
OnGameStarted @{Game=$b; SourceAction=$emu}
Assert-Started $b '' 'D:\Emulator'
'Playnite connector status and snapshot checks passed'
