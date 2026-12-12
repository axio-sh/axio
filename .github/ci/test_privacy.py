import unittest

from privacy import contains_private_data


class PrivacyTests(unittest.TestCase):
    def test_machine_address_in_trailer(self):
        trailer = b"Co-authored-by: Example <me@" + b"build-host.LOCAL>"
        self.assertTrue(contains_private_data(trailer))

    def test_personal_paths(self):
        for path in (
            b"/Users/" + b"example/src",
            b"/home/" + b"example/project",
            b"C:" + rb"\Users\example\src",
            b"C:" + rb"\\Users\\example\\src",
        ):
            with self.subTest(path=path):
                self.assertTrue(contains_private_data(b"build failed in " + path))

    def test_portable_paths_and_public_identities(self):
        for value in (
            b"123+example@users.noreply.github.com",
            b"~/.local/bin/axio",
            b"https://example.org/users/example",
            b"src/home/view.rs",
            b"$HOME/src",
        ):
            with self.subTest(value=value):
                self.assertFalse(contains_private_data(value))
