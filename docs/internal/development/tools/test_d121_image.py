import hashlib
import struct
import unittest

import d121_image as image


def elf_fixture(address=image.ENTRY, memory=8, payload=b"\x13\x00\x00\x00"):
    header = b"\x7fELF\x01\x01\x01" + bytes(9)
    header += struct.pack("<HHIIIIIHHHHHH", 2, 243, 1, image.ENTRY, 52, 0, 0, 52, 32, 1, 0, 0, 0)
    return header + struct.pack("<8I", 1, 84, address, address, len(payload), memory, 5, 4) + payload


class ImageTests(unittest.TestCase):
    def test_vendor_header_layout(self):
        result = image.pack(image.elf_payload(elf_fixture()))
        self.assertEqual(len(result), 528)
        self.assertEqual(struct.unpack_from("<7I", result, 8),
                         (0x10001, 528, 0, 4, image.LOAD, image.ENTRY, 0))
        self.assertEqual(struct.unpack_from("<II", result, 40), (512, 16))
        self.assertEqual(result[256:260], b"\x13\x00\x00\x00")
        self.assertEqual(sum(x[0] for x in struct.iter_unpack("<I", result)) & 0xFFFFFFFF, 0xFFFFFFFF)
        self.assertEqual(hashlib.md5(result[8:-16]).digest(), result[-16:])
        # Generated independently with the pinned vendor mk_image.py functions.
        self.assertEqual(hashlib.sha256(result).hexdigest(),
                         "c81e6a17f32a0aacb56b7efc993f1cf3cabf741465fd5144f92ebda79984b9bf")

    def test_rejects_corruption_even_with_repaired_checksum(self):
        damaged = bytearray(image.pack(b"abcd"))
        damaged[256] ^= 1
        with self.assertRaisesRegex(ValueError, "checksum"):
            image.validate(damaged)
        struct.pack_into("<I", damaged, 4, 0)
        struct.pack_into("<I", damaged, 4, image.checksum(damaged))
        with self.assertRaisesRegex(ValueError, "MD5"):
            image.validate(damaged)

    def test_memory_limits_include_bss_padding_and_stack(self):
        with self.assertRaises(ValueError):
            image.elf_payload(elf_fixture(memory=0x5000))
        with self.assertRaises(ValueError):
            image.pack(bytes(image.STACK_BOTTOM - image.ENTRY))
        with self.assertRaises(ValueError):
            image.elf_payload(elf_fixture(address=0x40000000))

    def test_rejects_wrong_or_truncated_elf(self):
        for data in [b"", elf_fixture()[:51], elf_fixture()[:-1]]:
            with self.subTest(length=len(data)), self.assertRaises(ValueError):
                image.elf_payload(data)


if __name__ == "__main__":
    unittest.main()
