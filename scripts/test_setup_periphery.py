"""Which folders the installer uses: python3 scripts/test_setup_periphery.py"""
import argparse
import contextlib
import importlib.util
import io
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

	def test_a_link_to_a_disk_which_is_not_mounted_counts(self):
		self.make("tegu")
		os.symlink(f"{self.home}/disk", f"{self.home}/komodo")
		self.assertEqual(self.folders()[1], "komodo")
		os.rename(f"{self.home}/komodo", f"{self.home}/link")
		os.rmdir(f"{self.home}/tegu")
		os.rename(f"{self.home}/link", f"{self.home}/tegu")
		self.make("komodo/keys")
		self.assertEqual(self.folders()[1], "tegu")

	def test_a_folder_which_leads_nowhere_stops_the_installer(self):
		self.make("there")
		os.symlink(f"{self.home}/disk", f"{self.home}/link")
		setup.check_directories([f"{self.home}/there", f"{self.home}/missing"])
		with self.assertRaisesRegex(ValueError, f"{self.home}/link .*mounted"):
			setup.check_directories([f"{self.home}/there", f"{self.home}/link"])

	def test_with_two_configs_the_one_of_the_service_counts(self):
		self.make(".config/komodo", config=True)
		self.make(".config/tegu", config=True)
		self.make(".config/systemd/user")
		new, old = (f"{self.home}/.config/{name}" for name in ["tegu", "komodo"])
		start = f'ExecStart=/bin/sh -lc "{self.home}/.local/bin/periphery --config-path'
		for service, expected, warns in [
			(f'{start} {old}/{setup.CONFIG_FILE}"', "komodo", False),
			(f'{start} {new}/{setup.CONFIG_FILE}"', "tegu", False),
			(f"ExecStart=/x/periphery -c {old}", "komodo", False),
			(f"ExecStart=/x/periphery --config-path={old}/", "komodo", False),
			(f"# {start} {new}/{setup.CONFIG_FILE}\"\n{start} {old}/{setup.CONFIG_FILE}\"", "komodo", False),
			(f"ExecStart=/x/periphery -c {old} -c {new}", "tegu", True),
			(f"ExecStart=/x/periphery -c {old}-2", "tegu", True),
			("ExecStart=/x/start-the-agent", "tegu", True),
			(None, "tegu", True),
		]:
			file = f"{self.home}/.config/systemd/user/periphery.service"
			if service is None:
				os.remove(file)
			else:
				with open(file, "w") as f:
					f.write(f"[Service]\n{service}\nRestart=on-failure\n")
			output = io.StringIO()
			with contextlib.redirect_stdout(output):
				self.assertEqual(self.folders()[0], f".config/{expected}", service)
			for directory in [new, old]:
				self.assertEqual(f"{directory}/{setup.CONFIG_FILE}" in output.getvalue(), warns, service)

	def test_the_service_file_the_installer_writes_is_read(self):
		self.home += "/a 100% $home"
		self.make(".config/komodo", config=True)
		self.make(".config/tegu", config=True)
		old, service = f"{self.home}/.config/komodo", f"{self.home}/.config/systemd/user"
		self.args.force_service_file = False
		with mock.patch.object(setup, "systemctl"), contextlib.redirect_stdout(io.StringIO()):
			setup.write_service_file(self.args, self.home, "/x", old, service)
		self.assertEqual(self.folders()[0], ".config/komodo")

	def test_an_existing_config_stays_in_use(self):
		self.make(".config/komodo", config=True)
		self.make(".config/tegu")
		self.assertEqual(self.folders()[0], ".config/komodo")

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
