"""Exercise the press ownership code from Nightjar's tvOS patch without a UIKit runtime."""

from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SDL = Path(__file__).resolve().parents[2] / "vendor/sdl3-src"
PATCH = SDL / "patches/tvos-back-leaves.patch"


class RemoteBack(unittest.TestCase):
    @unittest.skipUnless(shutil.which("patch") and shutil.which("cc"), "needs patch and a C compiler")
    def test_press_ownership(self):
        with tempfile.TemporaryDirectory() as work:
            source = Path(work) / "SDL_uikitview.m"
            shutil.copyfile(SDL / "SDL/src/video/uikit/SDL_uikitview.m", source)
            subprocess.run(["patch", "-p4", "-i", str(PATCH)], cwd=work, check=True)
            view = source.read_text(encoding="utf-8")
            policy = view.split("// Begin remote press policy", 1)[1].split("// End remote press policy", 1)[0]
            # Each token stands for a distinct UIKit press. An unmatched end must never
            # release another device's held key, even within a mixed batch of presses.
            program = """
#include <assert.h>
#include <stdbool.h>
typedef int UIPress;
#define nil ((void *)0)
""" + policy + """
int main(void) {
    RemotePress select = {0}, menu = {0};
    UIPress remote, pad, back;
    assert(RouteRemotePress(&select, &remote, true, false) == RemoteKey);
    assert(RouteRemotePress(&select, &pad, true, false) == RemoteIgnore);
    assert(RouteRemotePress(&select, &pad, false, false) == RemoteIgnore);
    assert(RouteRemotePress(&menu, &back, true, true) == RemoteHome);
    // End a mixed set after the launcher has changed pages.
    assert(RouteRemotePress(&menu, &back, false, false) == RemoteHome);
    assert(RouteRemotePress(&select, &remote, false, false) == RemoteKey);
    // Cancellation or loss of activity clears ownership. A late release is inert.
    assert(RouteRemotePress(&menu, &back, true, false) == RemoteKey);
    assert(RouteRemotePress(&menu, menu.owner, false, true) == RemoteKey);
    assert(RouteRemotePress(&menu, &back, false, true) == RemoteIgnore);
    assert(RouteRemotePress(&menu, &back, true, true) == RemoteHome);
    assert(RouteRemotePress(&menu, menu.owner, false, false) == RemoteHome);
    assert(!menu.owner && !select.owner);
}
"""
            executable = Path(work) / "press-test"
            subprocess.run(["cc", "-std=c11", "-x", "c", "-", "-o", str(executable)],
                           input=program, text=True, check=True)
            subprocess.run([str(executable)], check=True)
            for phase in ("Began", "Ended", "Cancelled"):
                self.assertIn(f"routeRemote:presses event:event phase:UIPressPhase{phase}", view)
            self.assertIn("name:UIApplicationWillResignActiveNotification", view)
            self.assertIn("[self clearRemotePresses:nil]", view)
            self.assertNotIn("ControllerHolds", view)
