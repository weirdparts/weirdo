"""Reject shell echoes and incomplete values when detecting active scanout."""
import unittest

from d121_factory_inspect import display_enabled


class DisplayEnableTests(unittest.TestCase):
    def test_register_value_not_prompt_or_echo(self):
        self.assertTrue(display_enabled(b"18a001d0: 00000001 00000000\r\naic />"))
        self.assertTrue(display_enabled(b"18A001D0: 0000FF01 00000000\n"))
        for reply in (
            b"p 0x18a001d0 10\naic />",
            b"18a001d0: 0000ff00 00000000\naic />",
            b"18a001d0: 0000000",
            b"18a001d0: 000000001\naic />",
            b"18a001e0: 00000001\naic />",
        ):
            with self.subTest(reply=reply):
                self.assertFalse(display_enabled(reply))


if __name__ == "__main__":
    unittest.main()
