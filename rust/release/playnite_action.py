"""Mark explicit file play actions in the staged Sunshine Playnite Connector.

Nonary, Vibepollo 2.0.0, GPL-3.0. Modified 2026-12-26 by Rubylight
(https://github.com/RamazanKara/Rubylight). Keep the connector's fallback
for normal Playnite launches. A background game must never use it.
"""
from pathlib import Path
import sys


def patch(folder: Path) -> None:
    module = folder / "SunshinePlaynite.psm1"
    manifest = folder / "extension.yaml"
    source = module.read_bytes()
    version = manifest.read_bytes()
    # The pinned module also uses Get-GameActionInfo for gameStarted. Only
    # the snapshot needs the extra flag. An exception leaves it false.
    for original, changed in (
        (b"# Best-effort extraction of primary play action",
         b"# Rubylight 2026-12-26: distinguish Play from a fallback utility.\r\n  $filePlay = $false"),
        (b"if ($play.WorkingDir) { $workDir = $play.WorkingDir }",
         b"if ($play.WorkingDir) { $workDir = $play.WorkingDir }\r\n"
         b"        $filePlay = [bool]($play.IsPlayAction -and $play.Type -eq 'File')"),
        (b"return @{ exe = $exe; args = $args;", b"return @{ filePlay = $filePlay; exe = $exe; args = $args;"),
        (b"args            = $act.args", b"args            = $act.args\r\n      filePlay        = $act.filePlay"),
    ):
        if source.count(original) != 1:
            raise ValueError("unexpected Playnite connector source")
        source = source.replace(original, changed)
    if version.splitlines().count(b"Version: 0.4.14") != 1:
        raise ValueError("unexpected Playnite connector version")
    module.write_bytes(source)
    manifest.write_bytes(version.replace(b"Version: 0.4.14", b"Version: 0.4.14.1"))


if __name__ == "__main__":
    patch(Path(sys.argv[1]))
