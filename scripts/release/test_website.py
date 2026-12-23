import unittest
from website import downloads


def release(tag="v1.2.3"):
    prefix = f"Weirdware-{tag[1:]}-"
    updates = [
        "aarch64-apple-darwin.app.tar.gz", "x86_64-apple-darwin.app.tar.gz",
        "x86_64-unknown-linux-gnu.deb", "aarch64-unknown-linux-gnu.deb",
        "x86_64-pc-windows-msvc.exe",
    ]
    names = ["latest.json", "SHA256SUMS", prefix + "aarch64-apple-darwin.zip",
             prefix + "x86_64-apple-darwin.zip"]
    names += [prefix + item + suffix for item in updates for suffix in ("", ".sig")]
    return dict(tag_name=tag, draft=False, prerelease=False,
                assets=[dict(name=name, state="uploaded", size=32) for name in names])


class WebsiteTests(unittest.TestCase):
    def test_no_release(self):
        for item in [dict(release(), draft=True), dict(release(), prerelease=True),
                     release("ag32-v1.2.3"), release("v1.0.0-beta")]:
            self.assertIsNone(downloads([item]))
        self.assertIsNone(downloads([]))

    def test_keep_previous_release_until_every_asset_is_ready(self):
        for asset in release()["assets"]:
            partial = release()
            next(a for a in partial["assets"] if a["name"] == asset["name"])["size"] = 0
            self.assertEqual(downloads([partial, release("v1.2.2")])["version"], "1.2.2")

    def test_downloads_use_published_installers(self):
        links = downloads([release()])
        self.assertEqual(len(links), 6)
        self.assertEqual(links["darwin-aarch64"],
                         "https://github.com/weirdparts/weirdo/releases/download/v1.2.3/"
                         "Weirdware-1.2.3-aarch64-apple-darwin.zip")
        self.assertTrue(links["windows-x86_64"].endswith(".exe"))
        self.assertTrue(links["linux-aarch64"].endswith(".deb"))


if __name__ == "__main__":
    unittest.main()
