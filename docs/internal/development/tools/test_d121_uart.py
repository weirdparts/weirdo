import binascii
import struct
import unittest

import d121_image
import d121_uart as uart


class FakeSerial:
    def __init__(self, incoming):
        self.incoming = incoming
        self.sent = []

    def read(self, count, timeout=2):
        if len(self.incoming) < count:
            raise TimeoutError("mock input exhausted")
        result, self.incoming = self.incoming[:count], self.incoming[count:]
        return result

    def write(self, data):
        self.sent.append(data)


class ProtocolTests(unittest.TestCase):
    def test_exec_handoff_leaves_firmware_banner_unconsumed(self):
        serial = FakeSerial(uart.ACK * 4 + b"weird-hal booted\r\n")
        rom = uart.Rom(serial)
        rom.transfer(struct.pack("<I", d121_image.LOAD), expect_status=False)
        self.assertEqual(serial.incoming, b"weird-hal booted\r\n")
        self.assertNotIn(b"\x12", serial.sent)

    def test_crc_known_vector_and_frame_boundaries(self):
        self.assertEqual(binascii.crc_hqx(b"123456789", 0), 0x31C3)
        self.assertEqual(uart.frame(1, b"123456789"), b"\x01\x01\xfe\x09" + b"123456789\x31\xc3")
        self.assertEqual(len(uart.frame(255, bytes(1024))), 1029)
        for count in [0, 177, 1023, 1025]:
            with self.assertRaises(ValueError):
                uart.frame(1, bytes(count))

    def test_receive_crc_retry_duplicate_and_counter_wrap(self):
        bad = bytearray(uart.frame(255, b"a"))
        bad[-1] ^= 1
        serial = FakeSerial(uart.ACK + bad + uart.frame(255, b"a") * 2 + uart.frame(0, b"b"))
        rom = uart.Rom(serial)
        self.assertEqual(rom.receive(2), b"ab")
        self.assertEqual(serial.sent, [b"\x12", uart.NAK, uart.ACK, uart.ACK, uart.ACK])

    def test_bad_transport_tag_is_rejected(self):
        # ACK for CBW mode, CBW frame, receive mode, then payload and CSW mode.
        response = uart.ACK * 3 + uart.frame(0, b"data")
        response += uart.ACK + uart.frame(1, struct.pack("<4sIIB", b"USBS", 99, 0, 0))
        rom = uart.Rom(FakeSerial(response))
        with self.assertRaisesRegex(ValueError, "transport status"):
            rom.transfer(read_size=4)

    def test_response_header_checksum_and_status(self):
        header = struct.pack("<4sBBBBI", b"UPGR", 1, 1, 3, 0, 24)
        header += struct.pack("<I", sum(struct.unpack("<3I", header)))
        self.assertEqual(uart.response_length(header, 3), 24)
        with self.assertRaises(ValueError):
            uart.response_length(header, 2)
        with self.assertRaises(ValueError):
            uart.response_length(header[:-1] + b"\xff", 3)

    def test_loader_refuses_non_rom_without_writing(self):
        serial = FakeSerial(b"")
        rom = uart.Rom(serial)
        with self.assertRaisesRegex(ValueError, "ROM boot stage"):
            rom.run(d121_image.pack(b"abcd"), b"HWINFO" + bytes(34) + b"\x01")
        self.assertEqual(serial.sent, [])

    def test_readback_failure_prevents_exec(self):
        class BadReadback(uart.Rom):
            def command(self, cmd, data=b""):
                commands.append(cmd)
                return b"incorrect"
        commands = []
        rom = BadReadback(FakeSerial(b""))
        with self.assertRaisesRegex(ValueError, "read-back mismatch"):
            rom.run(d121_image.pack(b"abcd"), b"HWINFO" + bytes(35))
        self.assertEqual(commands, [2, 3])


if __name__ == "__main__":
    unittest.main()
