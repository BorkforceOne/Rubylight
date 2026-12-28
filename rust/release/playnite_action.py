"""Stage library and gameStarted actions in the Sunshine Playnite Connector.

Nonary, Vibepollo 2.0.0, GPL-3.0. Modified 2026-12-26 through 2026-12-28
by Rubylight (https://github.com/RamazanKara/Rubylight).
"""
from pathlib import Path
import sys


def patch(folder: Path) -> None:
    module = folder / "SunshinePlaynite.psm1"
    manifest = folder / "extension.yaml"
    source = module.read_bytes()
    version = manifest.read_bytes()
    helpers = Path(__file__).with_name("playnite_started.ps1").read_text(encoding="utf-8")
    started = b"function OnGameStarted() {\r\n  param($evnArgs)\r\n  $game = $evnArgs.Game"
    stopped = started.replace(b"OnGameStarted", b"OnGameStopped")
    status = b"$status = @{ name = $Name; id = $Game.Id.ToString(); installDir = $instDir; exe = "
    for original, changed in (
        # Library snapshots keep their default action and the filePlay flag.
        (b"# Best-effort extraction of primary play action",
         b"# Rubylight 2026-12-26: distinguish Play from a fallback utility.\r\n  $filePlay = $false"),
        (b"if ($play.WorkingDir) { $workDir = $play.WorkingDir }",
         b"if ($play.WorkingDir) { $workDir = $play.WorkingDir }\r\n"
         b"        $filePlay = [bool]($play.IsPlayAction -and $play.Type -eq 'File')"),
        (b"return @{ exe = $exe; args = $args;", b"return @{ filePlay = $filePlay; exe = $exe; args = $args;"),
        (b"args            = $act.args", b"args            = $act.args\r\n      filePlay        = $act.filePlay"),
        # Playnite's Id is a GUID. GameId is the library plugin's own key.
        (b"id              = $g.Id.ToString()",
         b"id              = $g.Id.ToString()\r\n"
         b"      gameId          = [string]$g.GameId  # Rubylight 2026-12-28: store app ID"),
        (b"function Build-StatusPayload {",
         helpers.replace("\n", "\r\n").encode() + b"\r\nfunction Build-StatusPayload {"),
        (started, started + b"\r\n  Set-StartedAction $game $evnArgs"),
        (stopped, stopped + b"\r\n  Set-StartedAction $game"),
        # Feed the selected action to the original emulator directory lookup too.
        (b"    $actions = $null\r\n    try { $actions = $Game.GameActions } catch {}",
         b"    $play = $null\r\n"
         b"    $filePlay = $false\r\n"
         b"    if ($Name -eq 'gameStarted') { $actions = @(Get-StartedAction $Game ([ref]$filePlay)) }\r\n"
         b"    else { $actions = $Game.GameActions }"),
        (status + b"(Get-GameActionInfo -Game $Game).exe }",
         b"if ($Name -eq 'gameStarted') {\r\n"
         b"    $exe = ''\r\n"
         b"    try { $exe = Get-StartedExecutable $Game $play } catch {}\r\n"
         b"    if ($filePlay -and -not $exe) { $instDir = '' }\r\n"
         b"    try { if ($instDir) { $instDir = $PlayniteApi.ExpandGameVariables($Game, [string]$instDir) } } catch {}\r\n"
         b"  } else { $exe = (Get-GameActionInfo -Game $Game).exe }\r\n"
         b"  " + status + b"$exe }"),
    ):
        if source.count(original) != 1:
            raise ValueError("unexpected Playnite connector source")
        source = source.replace(original, changed)
    # Pass the same action map to the connector, pipe server and launcher.
    for runspace in (b"    $rs", b"        $rs", b"        $rs2"):
        setter = b"\r\n" + runspace + b".SessionStateProxy.SetVariable"
        marker = setter + b"('Cts', $script:Cts)"
        if source.count(marker) != 1:
            raise ValueError("unexpected Playnite connector runspaces")
        source = source.replace(marker, marker + setter +
                                b"('RubylightPlayActions', $global:RubylightPlayActions)")
    if version.splitlines().count(b"Version: 0.4.14") != 1:
        raise ValueError("unexpected Playnite connector version")
    module.write_bytes(source)
    manifest.write_bytes(version.replace(b"Version: 0.4.14", b"Version: 0.4.14.3"))


if __name__ == "__main__":
    patch(Path(sys.argv[1]))
