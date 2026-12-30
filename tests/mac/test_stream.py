"""No display or permissions needed for the signed host launcher checks."""
import signal
import unittest
from unittest.mock import patch

from stream import SlotHost


class SlotTests(unittest.TestCase):
    @patch('stream.os.kill')
    @patch('stream.subprocess.run')
    @patch('stream.subprocess.Popen')
    def test_only_signal_the_app_with_our_profile(self, spawn, ps, kill):
        spawn.return_value.stdout.readline.return_value = 'pid 321\n'
        ps.return_value.returncode = 0
        ps.return_value.stdout = 'rubylight --config-dir /test/private --bind 127.0.0.1'
        host = SlotHost('slot', '/test/private', spawn)
        host.send_signal(signal.SIGTERM)
        kill.assert_called_once_with(321, signal.SIGTERM)
        ps.return_value.stdout = 'rubylight --config-dir /test/private-other --bind 127.0.0.1'
        host.kill()
        kill.assert_called_once()
        with self.assertRaises(RuntimeError):
            SlotHost('slot', '/test/private', spawn)
