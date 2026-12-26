"""The timing probe must never treat background output as a response."""
import time
import unittest
from unittest.mock import Mock, patch

import measure


class FrameTiming(unittest.TestCase):
    def read(self, *chunks):
        proc = Mock()
        proc.poll.return_value = None
        with patch.object(measure.select, "select", return_value=([1], [], [])), \
                patch.object(measure.os, "read", side_effect=chunks) as reader:
            result = measure.wait_frame(1, proc, time.monotonic(), b"x_")
            self.assertEqual(reader.call_count, len(chunks))
            return result

    def test_fragmented_and_coalesced_frames(self):
        end = measure.FRAME_END
        self.assertGreaterEqual(self.read(
            b"tick" + end + b"x" + end + b"_" + end + b"x\x1b[",
            b"31m_" + end[:4], end[4:],
        ), 0)

    def test_unfinished_frame_is_not_feedback(self):
        with self.assertRaisesRegex(RuntimeError, "closed PTY"):
            self.read(b"x_", b"")

    def test_unexpected_output_is_bounded(self):
        with self.assertRaisesRegex(RuntimeError, "frame format"):
            self.read(b"?" * (2**20 + 1))


if __name__ == "__main__":
    unittest.main()
