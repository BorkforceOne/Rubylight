# Inserted into Nonary's Sunshine Playnite Connector (GPL-3.0).
# Rubylight 2026-12-27, https://github.com/RamazanKara/Rubylight
# The launcher and connector replay running games from other runspaces.
if (-not (Get-Variable -Name RubylightPlayActions -Scope Global -ErrorAction SilentlyContinue)) {
  $global:RubylightPlayActions = New-Object 'System.Collections.Concurrent.ConcurrentDictionary[string,object]'
}

function Set-StartedAction {
  param($Game, $EventArgs)
  $id = $Game.Id.ToString()
  $action = $null
  if ($EventArgs) { try { $action = $EventArgs.SourceAction } catch {} }
  if ($action) { $global:RubylightPlayActions[$id] = $action }
  else { [void]$global:RubylightPlayActions.TryRemove($id, [ref]$action) }
}

function Get-StartedAction {
  param($Game, [ref]$FilePlay)
  $action = $null
  if ($global:RubylightPlayActions.TryGetValue($Game.Id.ToString(), [ref]$action)) {
    $plays = @($action)
  } else {
    # A running game may predate the connector. Never guess between choices.
    $plays = @($Game.GameActions | Where-Object { $_.IsPlayAction })
  }
  # A shared library folder cannot stand in for an unknown file executable.
  $FilePlay.Value = [bool]($plays | Where-Object { $_.Type -eq 'File' })
  if ($plays.Count -eq 1) { return $plays[0] }
}

function Get-StartedExecutable {
  param($Game, $Action)
  if (-not $Action -or $Action.Type -ne 'File') { return '' }
  try { $Action = $PlayniteApi.ExpandGameVariables($Game, $Action) } catch {}
  $path = ([string]$Action.Path).Trim().Trim('"')
  if (-not $path -or $path -match '\{.+\}') { return '' }
  if ($path -notmatch '^[a-z]:[\\/]') {
    $dir = ([string]$Action.WorkingDir).Trim().Trim('"')
    if ($dir -notmatch '^[a-z]:[\\/]' -or $dir -match '\{.+\}' -or $path -match '(^[\\/]|:)') { return '' }
    $path = $dir.TrimEnd('\','/') + '\' + $path
  }
  if ($path -match '[\\/]\.{1,2}[\\/]') { return [IO.Path]::GetFullPath($path) }
  return $path
}
