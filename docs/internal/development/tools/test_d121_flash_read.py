import struct
import unittest
import zlib

from d121_flash_read import CAPACITY, Reader, decode_response, request


def response(address, data, status=0):
    packet = struct.pack("<4sIHBB", b"WRF1", address, len(data), status, 0) + data
    return packet + struct.pack("<I", zlib.crc32(packet))


class FlashReadTests(unittest.TestCase):
    def test_reject_ranges_and_any_unrecognized_operation(self):
        for args in [(-1, 1), (0, 0), (0, 1025), (CAPACITY, 1), (CAPACITY-1, 2), (0, 3, 6), (1, 3, 1)]:
            with self.subTest(args=args), self.assertRaises(ValueError):
                request(*args)
        self.assertEqual(len(request(CAPACITY-1, 1)), 16)
        self.assertEqual(request(0, 3, 1)[:12], b"WRD1\0\0\0\0\x03\0\x01\0")

    def test_response_requires_crc_identity_length_and_success(self):
        packet = response(0x1234, b"abcd")
        self.assertEqual(decode_response(packet, 0x1234, 4), b"abcd")
        corrupt = bytearray(packet)
        corrupt[12] ^= 1
        for data, address, length in [(corrupt, 0x1234, 4), (packet, 0x1235, 4),
                                     (packet, 0x1234, 3), (packet[:-1], 0x1234, 4),
                                     (response(0x1234, b"", 2), 0x1234, 4)]:
            with self.subTest(data=data), self.assertRaises(ValueError):
                decode_response(data, address, length)

    def test_repeat_read_mismatch_is_not_accepted(self):
        class ChangingReader(Reader):
            def __init__(self):
                self.count = 0
            def read(self, address, length, operation=0):
                self.count += 1
                return bytes([self.count]) * length
        with self.assertRaisesRegex(ValueError, "repeat-read mismatch"):
            ChangingReader().read_verified(0, 8)

    def test_banner_and_response_are_framed_and_bounded(self):
        class Serial:
            def __init__(self, payload):
                self.payload = bytearray(payload)
            def read(self, length, timeout=2):
                result = bytes(self.payload[:length])
                del self.payload[:length]
                return result
            def write(self, data):
                self.sent = data
        serial = Serial(b"startup banner\r\n" + response(4, b"abcd"))
        self.assertEqual(Reader(serial).read(4, 4), b"abcd")
        self.assertEqual(serial.sent, request(4, 4))
        malformed = Serial(struct.pack("<4sIHBB", b"WRF1", 4, 65535, 0, 0))
        with self.assertRaisesRegex(ValueError, "oversized"):
            Reader(malformed).read(4, 4)


if __name__ == "__main__":
    unittest.main()
