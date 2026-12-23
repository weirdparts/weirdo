"""Exchange a complete simulated NOR image with the native Arduino adapter."""
import sys
import vfs
import _weird_fixture as fixture
from weird.storage import Flash

fixture.install()
flash = Flash()
mode, image = sys.argv[1:]
block = bytearray(4096)
count = flash.ioctl(4, 0)
if mode == "create":
    vfs.VfsLfs2.mkfs(flash)
else:
    with open(image, "rb") as source:
        for index in range(count):
            assert source.readinto(block) == len(block)
            assert flash.ioctl(6, index) == 0
            assert flash.writeblocks(index, block, 0) == 0
vfs.mount(vfs.VfsLfs2(flash), "/exchange")
if mode == "create":
    with open("/exchange/python.txt", "w") as output:
        output.write("from Python\n")
    with open("/exchange/untouched.txt", "w") as output:
        output.write("keep me\n")
else:
    with open("/exchange/python.txt") as source:
        assert source.read() == "from Python\nfrom Arduino\n"
    with open("/exchange/arduino.txt") as source:
        assert source.read() == "shared filesystem\n"
    with open("/exchange/untouched.txt") as source:
        assert source.read() == "keep me\n"
    print("PASS: MicroPython-created volume, Arduino edits, MicroPython remount and unrelated file preservation")
vfs.umount("/exchange")
if mode == "create":
    with open(image, "wb") as output:
        for index in range(count):
            flash.readblocks(index, block, 0)
            output.write(block)
flash.deinit()
