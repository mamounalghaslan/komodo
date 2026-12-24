"""Which folders the installer uses: python3 scripts/test_setup_periphery.py"""
import argparse
import importlib.util
import os
import tempfile
import unittest
from unittest import mock

path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "setup-periphery.py")
spec = importlib.util.spec_from_file_location("setup_periphery", path)
setup = importlib.util.module_from_spec(spec)
spec.loader.exec_module(setup)

class Folders(unittest.TestCase):
	def setUp(self):
		directory = tempfile.TemporaryDirectory()
		self.addCleanup(directory.cleanup)
		self.home = directory.name
		self.args = argparse.Namespace(user=True, root_directory=None)

	def make(self, name, config=False):
		os.makedirs(f"{self.home}/{name}", exist_ok=True)
		if config:
			open(f"{self.home}/{name}/{setup.CONFIG_FILE}", "w").close()

	def folders(self):
		"""The config folder and the root directory with '--user'. Without it,
		the same two functions get the folders in /etc."""
		with mock.patch.dict(os.environ, {"HOME": self.home}):
			config_dir = setup.load_paths(self.args)[2]
		root = setup.root_directory(self.args, self.home)
		return [os.path.relpath(path, self.home) for path in (config_dir, root)]

	def test_a_new_install_gets_the_new_folders(self):
		self.assertEqual(self.folders(), [".config/tegu", "tegu"])

	def test_an_install_of_2_4_keeps_its_folders(self):
		self.make(".config/komodo", config=True)
		self.make("komodo")
		self.assertEqual(self.folders(), [".config/komodo", "komodo"])

	def test_with_both_folders_the_one_with_the_keys_counts(self):
		for name in [".config/komodo", ".config/tegu", "komodo", "tegu"]:
			self.make(name)
		self.assertEqual(self.folders(), [".config/tegu", "tegu"])
		self.make("komodo/keys")
		self.assertEqual(self.folders(), [".config/tegu", "komodo"])
		self.make("tegu/keys")
		self.assertEqual(self.folders(), [".config/tegu", "tegu"])
		os.rmdir(f"{self.home}/komodo/keys")
		self.assertEqual(self.folders(), [".config/tegu", "tegu"])

	def test_a_folder_which_cannot_be_read_counts(self):
		# A link to itself can't be followed, by root neither.
		self.make("komodo/keys")
		os.symlink(f"{self.home}/tegu", f"{self.home}/tegu")
		self.assertEqual(self.folders()[1], "tegu")
		os.remove(f"{self.home}/tegu")
		self.make("tegu")
		os.symlink(f"{self.home}/tegu/keys", f"{self.home}/tegu/keys")
		self.assertEqual(self.folders()[1], "tegu")
		os.remove(f"{self.home}/tegu/keys")
		os.rmdir(f"{self.home}/komodo/keys")
		os.symlink(f"{self.home}/komodo/keys", f"{self.home}/komodo/keys")
		self.assertEqual(self.folders()[1], "komodo")

	def test_an_existing_config_stays_in_use(self):
		self.make(".config/komodo", config=True)
		self.make(".config/tegu")
		self.assertEqual(self.folders()[0], ".config/komodo")
		self.make(".config/tegu", config=True)
		self.assertEqual(self.folders()[0], ".config/tegu")

	def test_a_root_directory_given_counts(self):
		self.make("komodo")
		self.args.root_directory = f"{self.home}/given"
		self.assertEqual(self.folders()[1], "given")

	def test_a_new_config_names_the_root_directory(self):
		for line in ['root_directory = "/etc/other"', '# root_directory = "/etc/other"']:
			self.assertEqual(
				setup.map_config_line(self.args, "/etc/komodo", line),
				'root_directory = "/etc/komodo"',
			)

if __name__ == "__main__":
	unittest.main()
