import argparse
import base64
import datetime
import sys
import os
import pwd
import filecmp
import shlex
import shutil
import stat
import json
import re
import subprocess
import time

def parse_args():
	p = argparse.ArgumentParser(
		prog="setup-periphery",
		description="Install the Tegu agent, managed by systemd",
		formatter_class=argparse.ArgumentDefaultsHelpFormatter,
	)

	p.add_argument(
		"--binary", "-b",
		required=True,
		help="The agent's program to install: the 'periphery' file 'scripts/build-release.sh' built."
	)

	p.add_argument(
		"--user", "-u",
		action="store_true",
		help="Install systemd '--user' service"
	)

	p.add_argument(
		"--root-directory", "-r",
		help="Specify the agent's root directory. (default: /etc/tegu, or ~/tegu with --user. Where only the folder of Komodo 2.4 exists, or only that one holds the agent's own key, that one: /etc/komodo, or ~/komodo)"
	)

	p.add_argument(
		"--core-address", "-c",
		help="Specify the Tegu Core address for outbound connection. Leave blank to enable inbound connection server."
	)

	p.add_argument(
		"--connect-as", "-n",
		default=os.uname().nodename,
		help="Specify the Server name to connect as. Defaults to hostname."
	)

	p.add_argument(
		"--onboarding-key", "-k",
		help=(
			"Give an onboarding key for automatic Server onboarding into Tegu Core. "
			"It stays in the shell history and shows in 'ps' while the installer runs: "
			f"prefer '--onboarding-key-file' or the {ONBOARDING_KEY_ENV} environment variable."
		)
	)

	p.add_argument(
		"--onboarding-key-file",
		help="Read the onboarding key from this file (surrounding whitespace is ignored)."
	)

	p.add_argument(
		"--force-service-file",
		action="store_true",
		help="Recreate the systemd service file even if it already exists."
	)

	p.add_argument(
		"--core-public-keys",
		default="",
		help=(
			"Comma separated list of the Core public keys the agent accepts: "
			"base64 SPKI keys (Core's is in Tegu, under Settings > Servers), or 'file:/path/to/core.pub' (PEM). "
			"A key is written to <root directory>/keys/core.pub (a second one to keys/core-2.pub, ...), "
			"a file the agent updates when Core rotates its key; a file which holds another key stops the installer. "
			"A key given as '<key>.<fingerprint>' (as Core 2.4 and later shows it) also pins Core's post-quantum key, "
			"in keys/core.pq: Core has to prove both from its first login. "
			"Given again on a re-run, it replaces the Core public keys of the existing config. "
			"Without them, the agent trusts the first Core which connects, and pins its key there."
		)
	)

	return p.parse_args()

ONBOARDING_KEY_ENV = "PERIPHERY_ONBOARDING_KEY"

def resolve_onboarding_key(arg_key, key_file, env_key, read_file):
	"""
	The onboarding key, from one of '--onboarding-key' (arg_key),
	'--onboarding-key-file' (key_file, read with read_file) and the
	PERIPHERY_ONBOARDING_KEY environment variable (env_key), or None.
	An empty argument or variable counts as not given, as an empty
	'--onboarding-key' always did. More than one source is a ValueError
	which names them, as is a key file which can't be read or is empty.
	No error holds the key, or any part of it.
	"""
	if arg_key is not None and not arg_key.strip():
		arg_key = None
	if env_key is not None and not env_key.strip():
		env_key = None
	sources = [
		name for name, value in [
			("--onboarding-key", arg_key),
			("--onboarding-key-file", key_file),
			(ONBOARDING_KEY_ENV, env_key),
		]
		if value is not None
	]
	if len(sources) > 1:
		raise ValueError(
			f"The onboarding key is given more than once ({', '.join(sources)}). Give it one way only."
		)
	if arg_key is not None:
		return arg_key.strip()
	if env_key is not None:
		return env_key.strip()
	if key_file is None:
		return None
	try:
		key = read_file(key_file).strip()
	except OSError as e:
		raise ValueError(f"Failed to read the onboarding key file {key_file}: {e.strerror or type(e).__name__}") from None
	except UnicodeDecodeError:
		raise ValueError(f"The onboarding key file {key_file} isn't UTF-8 text.") from None
	if not key:
		raise ValueError(f"The onboarding key file {key_file} is empty.")
	return key

def read_text_file(path):
	with open(path, encoding="utf-8") as f:
		return f.read()

def read_owned_file(path):
	"""The text of a file with its (uid, gid, mode), both of the same open
	file: what one file holds never goes to the owner of another."""
	with open(path, encoding="utf-8") as f:
		info = os.fstat(f.fileno())
		return f.read(), (info.st_uid, info.st_gid, stat.S_IMODE(info.st_mode))

def create_file(path, text, owner):
	"""Creates a file, never over one which exists. `owner` is its (uid, gid,
	mode), in place before anything is written to it."""
	uid, gid, mode = owner
	fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
	with open(fd, "w", encoding="utf-8", newline="\n") as f:
		# Only root can give a file to another user.
		if os.geteuid() == 0:
			os.fchown(fd, uid, gid)
		os.fchmod(fd, mode)
		f.write(text)
		f.flush()
		os.fsync(fd)

def replace_file(path, text, owner):
	"""Renames a new file over the one at `path`, so an interrupted write
	never leaves half a file."""
	new_file = f"{path}.new"
	if os.path.lexists(new_file):
		os.remove(new_file)
	create_file(new_file, text, owner)
	os.replace(new_file, path)

def make_directory(path, owner):
	"""Creates a directory the agent writes to, with the missing ones above
	it. They belong to the user the agent runs as, as its files do."""
	missing = []
	directory = os.path.abspath(path)
	while not os.path.isdir(directory):
		missing.append(directory)
		directory = os.path.dirname(directory)
	os.makedirs(path, exist_ok=True)
	if os.geteuid() == 0:
		for directory in missing:
			os.chown(directory, owner[0], owner[1], follow_symlinks=False)

CONFIG_FILE = "periphery.config.toml"

def directory_exists(path):
	"""Whether there is a directory at `path`. One which can't be looked at (no
	permission, a link to a disk which isn't mounted) counts as there."""
	try:
		return stat.S_ISDIR(os.stat(path).st_mode)
	except FileNotFoundError:
		return os.path.islink(path)
	except OSError:
		return True

# The agent has the same rule: `pick_root` in client/core/rs/src/entities/config/periphery.rs.
def pick_directory(new, old):
	"""`new`, unless only `old` exists, or both do and only `old` holds the
	agent's own key ('keys/periphery.key'). Where both or neither do, unless only
	`old` holds a 'keys' directory. An agent installed by Komodo 2.4 keeps its
	folder, with the keys in it. The agent picks its root directory by the same
	rule when its config names none."""
	if not directory_exists(old):
		return new
	if not directory_exists(new):
		return old
	return old if held_keys(old) > held_keys(new) else new

def held_keys(directory):
	"""Whether an existing `directory` (directory_exists) holds an agent's own
	key, then whether it holds a 'keys' directory. What can't be looked at counts
	as held."""
	keys = f"{directory}/keys"
	if not os.path.exists(directory):
		return (True, True)
	if not directory_exists(keys):
		return (False, False)
	return (not os.path.exists(keys) or file_exists(f"{keys}/periphery.key"), True)

def file_exists(path):
	"""Whether there is something at `path`, or it can't be looked at."""
	try:
		os.stat(path)
	except FileNotFoundError:
		return os.path.islink(path)
	except OSError:
		pass
	return True

def check_directories(directories):
	"""Stops (ValueError) before anything is installed when a directory to use
	is a link which leads nowhere: the agent wouldn't start without its keys."""
	for directory in directories:
		if os.path.islink(directory) and not os.path.exists(directory):
			raise ValueError(f"{directory} is a link which leads nowhere. Is its disk mounted? The agent's keys may be on it. Remove the link if it isn't used, or give another folder with --root-directory.")

def config_directory(new, old, service_dir):
	"""Where the config file is, or goes: an existing one stays in use, even if
	somebody made the new folder since. With one in both, the one the service
	file names."""
	existing = [directory for directory in [new, old] if os.path.isfile(f"{directory}/{CONFIG_FILE}")]
	if not existing:
		return pick_directory(new, old)
	if len(existing) == 1:
		return existing[0]
	service_file = f"{service_dir}/periphery.service"
	named = [directory for directory in existing if service_names_config(service_file, directory)]
	if len(named) == 1:
		return named[0]
	print(
		f"WARN: There is a config in both {new}/{CONFIG_FILE} and {old}/{CONFIG_FILE}, and {service_file}"
		f" doesn't tell which one is in use. Going on with the first."
	)
	return new

def service_names_config(service_file, directory):
	"""Whether the service starts the agent with the config in `directory`, given
	as the file or the directory. False when the service file can't be read."""
	try:
		service = read_text_file(service_file)
	except (OSError, UnicodeDecodeError):
		return False
	# As write_service_file writes it, or by hand.
	escaped = systemd_escape(directory).replace("$", "$$")
	config = "|".join(re.escape(path) for path in {directory, escaped})
	return re.search(
		rf"""^\s*ExecStart=.*\s(?:--config-path|-c)[ =]['"]?(?:{config})(?:/(?:{re.escape(CONFIG_FILE)})?)?(?:['"\s]|$)""",
		service,
		re.MULTILINE,
	) is not None

def load_paths(args):
	home_dir = os.environ['HOME']
	if args.user:
		return [
			# home_dir
			home_dir,
			# binary location
			f'{home_dir}/.local/bin',
			# config location
			config_directory(
				f'{home_dir}/.config/tegu',
				f'{home_dir}/.config/komodo',
				f'{home_dir}/.config/systemd/user',
			),
			# service file location
	 		f'{home_dir}/.config/systemd/user',
		]
	else:
		return [
			# home_dir
			home_dir,
			# binary location
			"/usr/local/bin",
			# config location
			config_directory("/etc/tegu", "/etc/komodo", "/etc/systemd/system"),
			# service file location
	 		"/etc/systemd/system",
		]

def root_directory(args, home_dir):
	if args.root_directory != None:
		return args.root_directory
	if args.user:
		return pick_directory(f'{home_dir}/tegu', f'{home_dir}/komodo')
	return pick_directory("/etc/tegu", "/etc/komodo")

def systemctl(args, *command):
	user = ["--user"] if args.user else []
	subprocess.run(["systemctl", *user, *command], check=True)

def check_systemctl(args):
	"""Stops (RuntimeError) before anything is installed when systemctl can't
	reach systemd, as with '--user' in a shell without a login session."""
	command = ["systemctl", *(["--user"] if args.user else [])]
	show = subprocess.run(
		[*command, "show", "--property=Version"],
		stdout=subprocess.DEVNULL,
		stderr=subprocess.PIPE,
		universal_newlines=True,
	)
	if show.returncode == 0:
		return
	hint = "\nLog in as this user itself, eg. with ssh: 'su' and 'sudo' don't start its systemd." if args.user else ""
	raise RuntimeError(f"'{' '.join(command)}' doesn't work, nothing was installed: {show.stderr.strip()}{hint}")

def new_file_owner(args):
	"""
	The (uid, gid, mode) of the files this installer creates for the agent:
	only the user the agent runs as can read them. That is who runs the
	installer, or the 'User=' the operator set in the systemd service.
	"""
	uid = os.geteuid()
	if not args.user:
		show = subprocess.run(
			["systemctl", "show", "--property=User", "periphery"],
			stdout=subprocess.PIPE,
			universal_newlines=True,
		)
		user = show.stdout.strip()[len("User="):]
		try:
			uid = pwd.getpwnam(user).pw_uid
		except KeyError:
			# No 'User=', or one given as a number.
			uid = int(user) if user.isdigit() else uid
	return uid, -1, 0o600

def service_state(args):
	"""What systemd says of the periphery service, as a dict."""
	user = ["--user"] if args.user else []
	show = subprocess.run(
		["systemctl", *user, "show", "--property=ActiveState,SubState,NRestarts,ActiveEnterTimestamp,ActiveEnterTimestampMonotonic", "periphery"],
		stdout=subprocess.PIPE,
		universal_newlines=True,
		# For the timestamp, see installed_works.
		env={**os.environ, "TZ": "UTC"},
	)
	return dict(line.split("=", 1) for line in show.stdout.splitlines() if "=" in line)

def is_running(state):
	return state.get("ActiveState") == "active" and state.get("SubState") == "running"

# How long an agent which can't start (a config it rejects, a key it can't
# read, a port already taken) may take to exit.
START_SECONDS = 5

def start_periphery(args):
	"""
	Restarts the service, and says whether the agent stays up. systemctl only
	reports that the program was launched: one which exits right after is
	launched again and again, and looks active in between, so the count of
	these restarts has to stay the same too.
	"""
	# A restart alone keeps the count of a program which failed until now, and
	# the new one would never be known to work (installed_works). Fails when
	# there is nothing to reset.
	user = ["--user"] if args.user else []
	subprocess.run(["systemctl", *user, "reset-failed", "periphery"], stderr=subprocess.DEVNULL)
	try:
		systemctl(args, "restart", "periphery")
	except subprocess.CalledProcessError:
		return False
	state = service_state(args)
	restarts = state.get("NRestarts")
	deadline = time.monotonic() + START_SECONDS
	while is_running(state) and state.get("NRestarts") == restarts:
		if time.monotonic() >= deadline:
			return True
		time.sleep(0.5)
		state = service_state(args)
	return False

def report_failed_start(args, bin_dir):
	"""Says that the agent doesn't stay up, with the end of its log, and how
	to go back to the program this one replaced."""
	user = " --user" if args.user else ""
	command = f"journalctl{user} -u periphery"
	log = subprocess.run(
		[*command.split(), "--lines=20", "--no-pager"],
		stdout=subprocess.PIPE,
		stderr=subprocess.STDOUT,
		universal_newlines=True,
	)
	print(f"\nERROR: The agent is installed, but doesn't stay running. The end of its log ({command}):\n")
	print(log.stdout.rstrip())
	previous = previous_binary(bin_dir)
	if os.path.isfile(previous):
		print(
			"\nOnce the cause is fixed, run this installer again. Or put the program back which ran before:"
			f"\nmv {shlex.quote(previous)} {shlex.quote(f'{bin_dir}/periphery')} && systemctl{user} restart periphery"
		)

def previous_binary(bin_dir):
	"""Where the program an update replaced is kept."""
	return f"{bin_dir}/periphery.previous"

# How long the installed program has to be running for one which works.
WORKS_SECONDS = 5 * 60

def installed_works(state, bin_path):
	"""
	Whether the program at `bin_path` is one to go back to: it is running
	(service_state), for a while, and systemd never had to start it again
	since somebody started it. One can also fail long after each start.
	"""
	if not is_running(state) or state.get("NRestarts") != "0":
		return False
	try:
		started = datetime.datetime.strptime(state.get("ActiveEnterTimestamp", ""), "%a %Y-%m-%d %H:%M:%S UTC")
		# In microseconds, of the clock time.monotonic() reads. The other one
		# can jump, eg. when the time is first set after a boot.
		running = time.monotonic() - int(state.get("ActiveEnterTimestampMonotonic", "")) / 1_000_000
	except ValueError:
		return False
	started = started.replace(tzinfo=datetime.timezone.utc).timestamp()
	# When the file was put there. After the start, the running program is
	# another one: an install was stopped before it restarted the service.
	# The start has no fractions of a second.
	placed = os.stat(bin_path).st_ctime
	return placed < started + 1 and running >= WORKS_SECONDS

def keep_previous_binary(args, bin_dir, new_path):
	"""Keeps the installed program before `new_path` replaces it, to go back
	to. Not when it is the same one (a re-run), nor when it isn't known to
	work (installed_works) while an earlier one is kept."""
	bin_path = f"{bin_dir}/periphery"
	previous = previous_binary(bin_dir)
	if not os.path.isfile(bin_path) or filecmp.cmp(bin_path, new_path, shallow=False):
		return
	if os.path.isfile(previous) and not installed_works(service_state(args), bin_path):
		print(f"keeping {previous} as it is, the program installed now isn't known to work")
		return
	# Renamed once it is complete: the earlier one is there until then.
	copy = f"{previous}.new"
	try:
		shutil.copy2(bin_path, copy)
		os.replace(copy, previous)
	finally:
		if os.path.exists(copy):
			os.remove(copy)
	print(f"kept the program installed before as {previous}")

def install_binary(args, bin_dir):
	# ensure bin_dir exists
	if not os.path.isdir(bin_dir):
		os.makedirs(bin_dir)

	bin_path = f'{bin_dir}/periphery'
	# Copy next to the installed binary, and only replace it once the new one
	# is complete and runs. Until then the installed binary, and a running agent,
	# are left as they are.
	new_path = f'{bin_path}.new'

	try:
		try:
			shutil.copyfile(args.binary, new_path)
		except OSError as e:
			raise RuntimeError(f"Failed to copy {args.binary} to {bin_dir}: {e}")

		# add executable permissions
		os.chmod(new_path, 0o755)

		try:
			res = subprocess.run(
				[new_path, "--version"],
				stdout=subprocess.PIPE,
				stderr=subprocess.PIPE,
				universal_newlines=True,
				timeout=60,
			)
		except (OSError, subprocess.TimeoutExpired) as e:
			raise RuntimeError(f"{args.binary} doesn't run on this host (is it built for its architecture?): {e}")
		if res.returncode != 0:
			raise RuntimeError(f"{args.binary} doesn't run on this host: {res.stderr.strip()}")
		if not res.stdout.startswith("periphery "):
			raise RuntimeError(f"{args.binary} isn't the agent's program: '--version' says '{res.stdout.strip()[:100]}'")

		try:
			keep_previous_binary(args, bin_dir, new_path)
		except OSError as e:
			raise RuntimeError(f"Failed to keep the installed program as {previous_binary(bin_dir)}: {e}")
		# Atomic. A running agent keeps running the binary it started with,
		# until it is restarted.
		os.replace(new_path, bin_path)
		print(f'installed {res.stdout.strip()} at {bin_path}')
	finally:
		if os.path.exists(new_path):
			os.remove(new_path)

def config_template():
	"""The config file new ones are written from: beside this script, as
	'scripts/build-release.sh' puts them, or in the repo the script is in."""
	script_dir = os.path.dirname(os.path.abspath(__file__))
	for path in [
		f"{script_dir}/periphery.config.toml",
		f"{script_dir}/../config/periphery.config.toml",
	]:
		if os.path.isfile(path):
			return path
	raise ValueError(
		f"periphery.config.toml is missing beside this script ({script_dir}): copy it from the folder of the release too."
	)

def toml_string(value):
	# JSON string escapes are valid in TOML basic strings.
	return json.dumps(value, ensure_ascii=False)

# The start of an X25519 public key as base64 SPKI DER (what the Tegu
# Settings page shows, and the agent reads): the 12 byte header, then the
# 32 byte key.
X25519_SPKI_PREFIX = bytes.fromhex("302a300506032b656e032100")

# The SHA-256 of nothing, as base64: what a fingerprint recipe gives when
# the command before the digest failed. Never the fingerprint of a key.
SHA256_OF_NOTHING = "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="

def split_core_public_key(entry):
	"""
	A Core public key as the Tegu Settings page shows it: the X25519 key
	(base64 SPKI DER), which Core 2.4 and later follows with a '.' and the
	fingerprint of its post-quantum (ML-DSA-65) key (the base64 SHA-256 of
	that public key). Gives (key, fingerprint) in their canonical form, the
	fingerprint None when the entry has none. ValueError for what is
	neither form.
	"""
	key, dot, fingerprint = entry.partition(".")
	der = base64.b64decode(key, validate=True)
	if len(der) != len(X25519_SPKI_PREFIX) + 32 or not der.startswith(X25519_SPKI_PREFIX):
		raise ValueError("not an X25519 public key")
	key = base64.b64encode(der).decode("ascii")
	if not dot:
		return key, None
	digest = base64.b64decode(fingerprint, validate=True)
	fingerprint = base64.b64encode(digest).decode("ascii")
	if len(digest) != 32 or fingerprint == SHA256_OF_NOTHING:
		raise ValueError("not the fingerprint of a post-quantum key")
	return key, fingerprint

def parse_core_public_keys(value):
	"""
	The entries of '--core-public-keys' (comma separated, as the agent
	reads 'core_public_keys'): ("file", spec) for a 'file:' spec, kept as
	given, and ("key", key) for a key, in its canonical form: base64 SPKI
	DER, followed by '.<fingerprint>' when it was given with the
	fingerprint of Core's post-quantum key (split_core_public_key).
	An entry which is neither is a ValueError naming it (a public key is
	no secret). Empty: no entries.
	"""
	entries = []
	for entry in value.split(","):
		entry = entry.strip()
		if not entry:
			continue
		if entry.startswith("file:"):
			if not entry[len("file:"):].strip():
				raise ValueError(f"'{entry}' in --core-public-keys names no file.")
			entries.append(("file", entry))
			continue
		try:
			key, fingerprint = split_core_public_key(entry)
		except ValueError:
			raise ValueError(
				f"'{entry}' in --core-public-keys is neither a Core public key (base64, as in Tegu under Settings > Servers)"
				" nor a 'file:/path/to/core.pub'."
			) from None
		entries.append(("key", key if fingerprint is None else f"{key}.{fingerprint}"))
	return entries

def core_key_pem(key):
	"""A public key (base64 SPKI DER) as PEM, as the agent writes its Core
	public key file itself (mogh_pki: 64 characters a line)."""
	lines = [key[i:i + 64] for i in range(0, len(key), 64)]
	return "-----BEGIN PUBLIC KEY-----\n" + "\n".join(lines) + "\n-----END PUBLIC KEY-----\n"

def pinned_core_key(contents):
	"""
	The key a Core public key file holds, as the agent reads it: PEM or base64
	SPKI DER, which a '.' and the fingerprint of Core's post-quantum key may
	follow (as the Tegu Settings page shows Core's key). Gives
	(key, fingerprint), the fingerprint None without one, or None when the
	file holds no key.
	"""
	text, dot, fingerprint = contents.strip().rpartition(".")
	if not dot:
		text, fingerprint = fingerprint, None
	elif not is_post_quantum_fingerprint(fingerprint):
		return None
	lines = text.strip().splitlines()
	# As PEM, the key is the one line between the two which frame it.
	if len(lines) == 3 and lines[0].startswith("-----BEGIN") and lines[2].startswith("-----END"):
		lines = lines[1:2]
	if len(lines) != 1 or not is_core_public_key(lines[0]):
		return None
	return lines[0], fingerprint

def core_pin_plan(entries, root_dir):
	"""
	How the Core public keys of '--core-public-keys' (parse_core_public_keys)
	are pinned: (files, spec). `files` is the list of (path, key) to write
	(the key as given, also with its fingerprint), the first key at
	<root_dir>/keys/core.pub, the n-th at keys/core-<n>.pub.
	`spec` is the 'core_public_keys' value of the config, or None to leave it
	unset: a single key at keys/core.pub is the default pin of the agent,
	which a Core key rotation updates where it is.
	Several entries name every file, 'file:' specs as given.
	A file holds the X25519 key alone: the fingerprint a key was given with
	goes to the file of post-quantum pins (post_quantum_pins).
	"""
	files = []
	specs = []
	for kind, value in entries:
		if kind == "file":
			specs.append(value)
			continue
		name = "core.pub" if not files else f"core-{len(files) + 1}.pub"
		path = f"{root_dir}/keys/{name}"
		files.append((path, value))
		specs.append(f"file:{path}")
	if not specs:
		return files, None
	if len(specs) == 1 and files:
		return files, None
	return files, ", ".join(specs)

# What the agent starts its file of post-quantum pins with.
POST_QUANTUM_PINS_HEADER = (
	"# The post-quantum (ML-DSA-65) keys this agent pinned for the Core public keys it trusts,\n"
	"# as <public key>.<fingerprint>: a Core has to prove the one of its key when it logs in.\n"
	"# Written by the agent. Remove a line to accept that Core without (then restart the agent).\n"
)

def post_quantum_pins(entries):
	"""The keys of '--core-public-keys' (parse_core_public_keys) which were
	given with the fingerprint of Core's post-quantum key, each as
	'<key>.<fingerprint>'."""
	return [value for kind, value in entries if kind == "key" and "." in value]

def post_quantum_pins_file(root_dir):
	"""Where the agent keeps the post-quantum keys it requires of the Cores
	it trusts, a '<key>.<fingerprint>' on each line: beside the default Core
	public key file. It adds the one a Core proves first there itself, so a
	key given with its fingerprint is written there too."""
	return f"{root_dir}/keys/core.pq"

# The fingerprint no key has (32 zero bytes), which the agent writes for a
# line of its file of post-quantum pins whose fingerprint it couldn't read.
UNPROVABLE_FINGERPRINT = "A" * 43 + "="

# The characters of base64: a line of the file of post-quantum pins starts
# with a key when the run of these it starts with is one.
BASE64_CHARACTERS = frozenset("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=")

def canonical_base64(text):
	"""The bytes `text` is the base64 of, when it is their one canonical
	spelling (padded, no bits left over in the last character): the only one
	the agent reads. None for anything else, also the other spellings of the
	same bytes which Python's decoder takes."""
	try:
		data = base64.b64decode(text, validate=True)
	except ValueError:
		return None
	return data if base64.b64encode(data).decode("ascii") == text else None

def is_core_public_key(text):
	"""Whether `text` is an X25519 public key as the agent reads one in its
	file of post-quantum pins: base64 SPKI DER, in its canonical spelling."""
	der = canonical_base64(text)
	return der is not None and len(der) == len(X25519_SPKI_PREFIX) + 32 and der.startswith(X25519_SPKI_PREFIX)

def is_post_quantum_fingerprint(text):
	"""Whether `text` is the fingerprint of a post-quantum key as the agent
	reads one: the base64 of 32 bytes in its canonical spelling (44
	characters), other than the SHA-256 of nothing."""
	digest = canonical_base64(text)
	return digest is not None and len(digest) == 32 and text != SHA256_OF_NOTHING

def post_quantum_pin_line(line):
	"""
	A line of the file of post-quantum pins, as the agent reads it:
	- (key, fingerprint) for a pin, '<key>.<fingerprint>'.
	- (key, None) for a line which starts with a key, followed by something
	  which is no fingerprint. The agent keeps that key pinned, to a
	  fingerprint no key has: no Core logs in with the key until the line is
	  corrected or removed.
	- None for a line which pins nothing: empty, a comment, a key alone, or
	  what starts with no key.
	"""
	line = line.strip()
	if not line or line.startswith("#"):
		return None
	key, dot, fingerprint = line.rpartition(".")
	if dot:
		key = key.strip()
		if is_core_public_key(key) and is_post_quantum_fingerprint(fingerprint):
			return key, fingerprint
	elif is_core_public_key(line):
		return None
	end = 0
	while end < len(line) and line[end] in BASE64_CHARACTERS:
		end += 1
	return (line[:end], None) if is_core_public_key(line[:end]) else None

def add_post_quantum_pins(path, contents, pins):
	"""
	The text of the file of post-quantum pins at `path` (holding `contents`,
	None when there is no file) with the `pins` it doesn't hold yet added,
	or None when it holds them all. The lines are read as the agent reads
	them (post_quantum_pin_line): the first line of a key counts, and lines
	which pin nothing are skipped. The installer never replaces a line
	(the agent recorded it of a Core it trusted), so these are a ValueError:
	- A file which pins another post-quantum key for one of the keys.
	- A line which starts with a key, followed by something which is no
	  fingerprint: the agent accepts no Core with that key, so the file
	  never counts as holding its pin, and a pin added below the line
	  would not be read.
	"""
	pinned = {}
	for line in (contents or "").split("\n"):
		entry = post_quantum_pin_line(line)
		if entry is None:
			continue
		key, fingerprint = entry
		if key in pinned:
			continue
		if fingerprint is None:
			raise ValueError(
				f"The line '{line.strip()}' of {path} starts with a Core public key, but what follows is no fingerprint of a"
				" post-quantum key (the base64 of 32 bytes, 44 characters): the agent accepts no Core with that public key"
				" while the line is there. Correct the line ('<public key>.<fingerprint>', as Tegu shows"
				" Core's key) or remove it."
			)
		pinned[key] = fingerprint
	added = []
	for pin in pins:
		key, fingerprint = pin.split(".")
		if key not in pinned:
			pinned[key] = fingerprint
			added.append(pin)
		elif pinned[key] == fingerprint:
			continue
		elif pinned[key] == UNPROVABLE_FINGERPRINT:
			raise ValueError(
				f"{path} pins the Core public key {key} to the fingerprint no post-quantum key has ({UNPROVABLE_FINGERPRINT}):"
				" the agent wrote it for a line whose fingerprint it couldn't read, and accepts no Core with that public key."
				" Remove that line to pin the given one."
			)
		else:
			raise ValueError(
				f"{path} pins another post-quantum key ({pinned[key]}) for the Core public key {key},"
				" eg. the one this Core proved at its first login. Give the key without the fingerprint to keep it,"
				" or remove that line to pin the given one."
			)
	if not added:
		return None
	updated = POST_QUANTUM_PINS_HEADER if contents is None else contents
	if updated and not updated.endswith("\n"):
		updated += "\n"
	return updated + "".join(f"{pin}\n" for pin in added)

def config_value(config, *names):
	"""The value of a top-level setting (under one of its `names`) as the text
	of an existing config has it, or None when the config doesn't set it."""
	for line in config.split("\n"):
		line = line.strip()
		if line.startswith("["):
			return None
		name, equals, value = line.partition("=")
		if equals and name.strip() in names:
			return value.split(" #")[0].strip()
	return None

def config_string(config, name):
	"""A top-level string setting of an existing config's text, or None when
	it sets none or one this can't read (a single line string only)."""
	value = config_value(config, name) or ""
	try:
		if value.startswith('"') and not value.startswith('"""'):
			return json.loads(value)
	except ValueError:
		return None
	if value.startswith("'") and not value.startswith("'''") and value.endswith("'") and len(value) > 1:
		return value[1:-1]
	return None

def key_file_conflict(path, contents, given):
	"""
	Why the existing file at `path` (holding `contents`) can't be the pin of
	the `given` key ('<key>', or '<key>.<fingerprint>'), or None when it pins
	that key already. The installer never writes over it: it may be the key
	Core rotated to since.
	"""
	pinned = pinned_core_key(contents)
	if pinned is None:
		return f"{path} exists, and holds no Core public key the agent can read. Remove it to pin the given key there."
	key, fingerprint = pinned
	given_key, _, given_fingerprint = given.partition(".")
	if key != given_key:
		return (
			f"{path} pins another Core public key ({key}), eg. one Core rotated to since."
			" Leave '--core-public-keys' out to keep it, or remove the file to pin the given key."
		)
	if given_fingerprint and fingerprint not in (None, given_fingerprint):
		return (
			f"{path} pins another post-quantum key ({fingerprint}) for the Core public key {key}."
			" Give the key without the fingerprint to keep it, or remove the file to pin the given one."
		)
	return None

def set_core_public_keys(config, spec):
	"""
	The config text `config` with its 'core_public_keys' set to `spec`, or
	unset (commented out) for None, for a re-run given '--core-public-keys':
	(new config, the line replaced or None). Only a top-level single line
	setting is replaced; one which goes on over several lines is a
	ValueError (to edit by hand). Without a setting, the template's commented
	'# core_public_keys =' line takes it, else it goes before the first table.
	"""
	lines = config.split("\n")
	first_table = next(
		(i for i, line in enumerate(lines) if line.strip().startswith("[")),
		len(lines),
	)
	set_at = [
		i for i in range(first_table)
		if lines[i].strip().startswith("core_public_keys") and lines[i].strip()[len("core_public_keys"):].lstrip().startswith("=")
	]
	if len(set_at) > 1:
		raise ValueError("'core_public_keys' is set more than once in the config: edit it by hand.")
	new_line = None if spec is None else f"core_public_keys = {toml_string(spec)}"
	if set_at:
		i = set_at[0]
		old = lines[i]
		value = old.split("=", 1)[1].strip()
		single_line = (
			(value.startswith('"') and not value.startswith('"""') and value.count('"') >= 2)
			or (value.startswith("'") and not value.startswith("'''") and value.count("'") >= 2)
			or (value.startswith("[") and "]" in value)
		)
		if not single_line:
			raise ValueError("'core_public_keys' goes on over several lines in the config: edit it by hand.")
		if new_line == old.strip():
			return config, None
		lines[i] = new_line if new_line is not None else f"# {old.strip()}"
		return "\n".join(lines), old.strip()
	if new_line is None:
		return config, None
	template = next(
		(i for i in range(first_table) if lines[i].startswith("# core_public_keys =")),
		None,
	)
	if template is not None:
		lines[template] = new_line
	else:
		lines.insert(first_table, new_line)
	return "\n".join(lines), None

def map_config_line(args, root_dir, line):
	## Handle root directory: always written, so it stays this one whatever
	## folders are made later.
	if line.startswith(("root_directory =", "# root_directory =")):
		return f'root_directory = {toml_string(root_dir)}'
	## Handle core_address
	if line.startswith("# core_address =") and args.core_address != None:
		return f'core_address = {toml_string(args.core_address)}'
	## Handle connect_as
	if line.startswith("# connect_as ="):
		return f'connect_as = {toml_string(args.connect_as)}'
	## Handle onboarding key
	if line.startswith("# onboarding_key =") and args.onboarding_key != None:
		return f'onboarding_key = {toml_string(args.onboarding_key)}'
	## Handle core public keys: set only when the keys are not the default
	## file pin (see core_pin_plan).
	if line.startswith("# core_public_keys =") and args.core_public_keys_spec:
		return f'core_public_keys = {toml_string(args.core_public_keys_spec)}'
	return line

def write_config(args, root_dir, config_dir, owner):
	"""
	Writes a new config file for the `owner` of new files (new_file_owner): it
	can hold the onboarding key, and later other secrets. Returns whether it
	wrote one.
	"""
	config_file = f'{config_dir}/{CONFIG_FILE}'

	# early return if config file already exists
	if os.path.isfile(config_file):
		print(f'Config at {config_file} already exists, skipping...')
		# Config files written by earlier versions of this script are world readable.
		info = os.stat(config_file)
		if owner[0] not in (0, info.st_uid):
			# The agent runs as neither root nor the owner of the file: it reads
			# it through the group, or as every user can, and needs that to start.
			if info.st_mode & 0o004:
				print(
					f"WARN: Every user can read {config_file}, and it can hold secrets. It is left so, as the agent runs as"
					" another user than its owner: give it to that user with 'chown', then make it readable by its owner only"
					" with 'chmod 600'."
				)
		elif info.st_mode & 0o077:
			print(f'making {config_file} readable by its owner only')
			try:
				os.chmod(config_file, 0o600)
			except OSError as e:
				print(f'WARN: Failed to change the permissions of {config_file}: {e}')
		return False

	print(f'creating config at {config_file}')

	make_directory(config_dir, owner)

	template = read_text_file(config_template()).split("\n")
	lines = [map_config_line(args, root_dir, line) for line in template]
	create_file(config_file, "\n".join(lines), owner)

	return True

def check_core_key_files(files):
	"""Stops (ValueError) before anything is installed when a Core public key
	file to write exists and doesn't pin the key (key_file_conflict)."""
	for path, key in files:
		if not os.path.lexists(path):
			continue
		try:
			contents = read_text_file(path)
		except (OSError, UnicodeDecodeError) as e:
			raise ValueError(f"{path} exists and can't be read ({e}): remove it to pin the given key there.") from None
		conflict = key_file_conflict(path, contents, key)
		if conflict:
			raise ValueError(conflict)

def write_core_key_files(files, owner):
	"""Writes each Core public key file which isn't there yet, as PEM, for the
	`owner` of new files (new_file_owner), never over a file. It holds the
	X25519 key alone (core_pin_plan)."""
	for path, given in files:
		key = given.partition(".")[0]
		if os.path.lexists(path):
			print(f'Core public key file {path} already pins this key, keeping it')
			continue
		make_directory(os.path.dirname(path), owner)
		create_file(path, core_key_pem(key), owner)
		print(f'pinned the Core public key {key} at {path}, a file the agent updates when Core rotates its key')

def read_post_quantum_pins(path):
	"""The text of the file of post-quantum pins with its owner
	(read_owned_file), both None when there is none. ValueError for one which
	can't be read."""
	if not os.path.lexists(path):
		return None, None
	try:
		return read_owned_file(path)
	except (OSError, UnicodeDecodeError) as e:
		raise ValueError(
			f"{path} exists and can't be read ({e}): fix or remove it to pin the given post-quantum key there."
		) from None

def write_post_quantum_pins(path, pins, owner):
	"""Adds the post-quantum `pins` (post_quantum_pins) which the file at
	`path` doesn't hold yet (add_post_quantum_pins). The file keeps its owner
	and mode, a new one is for the `owner` of new files (new_file_owner)."""
	if not pins:
		return
	contents, existing_owner = read_post_quantum_pins(path)
	updated = add_post_quantum_pins(path, contents, pins)
	if updated is None:
		print(f"{path} already pins the post-quantum key given with the Core public key, keeping it")
		return
	make_directory(os.path.dirname(path), owner)
	replace_file(path, updated, existing_owner or owner)
	print(f"pinned the post-quantum key given with the Core public key at {path}: Core has to prove both from its first login")

def update_core_public_keys(config_file, spec):
	"""A re-run given '--core-public-keys' with an existing config: sets its
	'core_public_keys' to `spec` (or unsets it for the default file pin), and
	says what changed. The config keeps its owner and mode."""
	config, owner = read_owned_file(config_file)
	updated, replaced = set_core_public_keys(config, spec)
	if updated == config:
		print(f"'core_public_keys' of {config_file} unchanged")
		return
	replace_file(config_file, updated, owner)
	if replaced is None:
		print(f"set 'core_public_keys' in {config_file}: {spec}")
	elif spec is None:
		print(
			f"commented out '{replaced}' in {config_file}: the agent reads Core's public key from the file"
			" pinned above, which a Core key rotation updates (an inline value can't be updated)"
		)
	else:
		print(f"replaced '{replaced}' in {config_file} with: core_public_keys = {toml_string(spec)}")

def systemd_escape(text):
	"""`text` inside double quotes in a systemd unit file."""
	return text.replace("\\", "\\\\").replace('"', '\\"').replace("%", "%%")

def write_service_file(args, home_dir, bin_dir, config_dir, service_dir):
	service_file = f'{service_dir}/periphery.service'

	if args.force_service_file:
		print("forcing service file recreation")

	# early return is service file already exists
	if os.path.isfile(service_file):
		if args.force_service_file:
			print("deleting existing service file")
			os.remove(service_file)
		else:
			print(f'service file already exists at {service_file}, skipping...')
			return

	print(f'creating service file at {service_file}')

	# Quoted for the shell which runs it, then escaped for systemd, which also
	# reads '$' in a command (as '$$'). Paths without special characters stay as they are.
	command = f"{shlex.quote(f'{bin_dir}/periphery')} --config-path {shlex.quote(f'{config_dir}/periphery.config.toml')}"
	command = systemd_escape(command).replace("$", "$$")

	# ensure service_dir exists
	if not os.path.isdir(service_dir):
		os.makedirs(service_dir)

	with open(service_file, "x") as f:
		f.write((
			"[Unit]\n"
			"Description=Agent to connect with Tegu Core\n"
			"\n"
			"[Service]\n"
			f'Environment="HOME={systemd_escape(home_dir)}"\n'
			f'ExecStart=/bin/sh -lc "{command}"\n'
			"Restart=on-failure\n"
			# Any sooner, and systemd gives up after a few tries, eg. while
			# the port is taken.
			"RestartSec=5\n"
			"TimeoutStartSec=0\n"
			"\n"
			"[Install]\n"
			"WantedBy=default.target"
		))

	systemctl(args, "daemon-reload")

def uses_systemd():
	# First check if systemctl is an available command, then check if systemd is the init system
	return shutil.which("systemctl") is not None and os.path.exists("/run/systemd/system/")

def main():
	args = parse_args()

	# Before anything is installed. The key itself is never printed.
	try:
		args.onboarding_key = resolve_onboarding_key(
			args.onboarding_key,
			args.onboarding_key_file,
			os.environ.get(ONBOARDING_KEY_ENV),
			read_text_file,
		)
	except ValueError as e:
		print(f"ERROR: {e}")
		sys.exit(1)
	try:
		core_pins = parse_core_public_keys(args.core_public_keys)
	except ValueError as e:
		print(f"ERROR: {e}")
		sys.exit(1)

	print("======================")
	print(" TEGU AGENT INSTALLER ")
	print("======================")

	if not uses_systemd():
		print("This installer requires systemd and systemd wasn't found. Exiting")
		sys.exit(1)

	[home_dir, bin_dir, config_dir, service_dir] = load_paths(args)
	config_file = f'{config_dir}/{CONFIG_FILE}'

	# The Core public key files go where the agent looks for them: under the
	# root directory of the config it runs with, which a re-run keeps.
	root_dir = root_directory(args, home_dir)
	pin_root = root_dir
	existing_config = None
	if core_pins and os.path.isfile(config_file):
		try:
			existing_config = read_text_file(config_file)
		except (OSError, UnicodeDecodeError) as e:
			print(f"ERROR: Failed to read {config_file}: {e}")
			sys.exit(1)
		pin_root = config_string(existing_config, "root_directory") or pin_root
	core_key_files, args.core_public_keys_spec = core_pin_plan(core_pins, pin_root)
	# Before anything is installed: the program and the config template, the
	# key files, and the edit of an existing config.
	core_post_quantum_pins = post_quantum_pins(core_pins)
	core_post_quantum_file = post_quantum_pins_file(pin_root)
	try:
		if not os.path.isfile(args.binary):
			raise ValueError(f"There is no file {args.binary} to install.")
		if not os.path.isfile(config_file):
			config_template()
			check_directories([config_dir, root_dir])
		check_core_key_files(core_key_files)
		if core_post_quantum_pins:
			add_post_quantum_pins(
				core_post_quantum_file,
				read_post_quantum_pins(core_post_quantum_file)[0],
				core_post_quantum_pins,
			)
		if core_pins and existing_config is not None:
			set_core_public_keys(existing_config, args.core_public_keys_spec)
	except ValueError as e:
		print(f"ERROR: {e}")
		sys.exit(1)

	print(f'binary: {args.binary}')
	print(f'core address: {args.core_address}')
	if args.core_public_keys:
		print(f'core public keys: {args.core_public_keys}')

	print(f'connect as: {args.connect_as}')
	print(f'user install: {args.user}')
	print(f'home dir: {home_dir}')
	print(f'bin dir: {bin_dir}')
	print(f'config dir: {config_dir}')
	print(f'service file dir: {service_dir}')

	try:
		check_systemctl(args)
		install_binary(args, bin_dir)
	except RuntimeError as e:
		print(f"ERROR: {e}")
		sys.exit(1)
	owner = new_file_owner(args)
	new_config = write_config(args, root_dir, config_dir, owner)
	write_core_key_files(core_key_files, owner)
	try:
		write_post_quantum_pins(
			core_post_quantum_file,
			core_post_quantum_pins,
			owner,
		)
	except ValueError as e:
		print(f"ERROR: {e}")
		sys.exit(1)
	if not new_config and core_pins:
		try:
			update_core_public_keys(config_file, args.core_public_keys_spec)
		except ValueError as e:
			print(f"ERROR: {e}")
			sys.exit(1)
	try:
		write_service_file(args, home_dir, bin_dir, config_dir, service_dir)
	except subprocess.CalledProcessError as e:
		# systemctl itself says why, above this.
		print(f"ERROR: '{' '.join(e.cmd)}' failed. The agent is installed, but not started: run this installer again once it works.")
		sys.exit(1)

	user = ""
	if args.user:
		user = " --user"

	if new_config and args.core_address is None and not args.core_public_keys:
		print(
			"\nNote. The agent accepts inbound connections (no '--core-address'), and no '--core-public-keys' were given."
			"\nIt trusts the first Core which connects, and pins that Core's public key at"
			f"\n{root_dir}/keys/core.pub. Until then, anyone who can reach port 8120 could connect first."
			"\nLet only Core reach the port until it has connected, or pin Core's public key (in Tegu, under Settings > Servers)"
			"\nup front: run this installer again with '--core-public-keys=<key>', which writes it there."
		)

	if new_config and args.onboarding_key:
		print(
			f"\nNote. Once the Server shows up in Tegu, remove 'onboarding_key' from {config_file}."
			"\nIt isn't needed anymore: a key adds one Server."
		)

	# Last, once everything else is done: until then a running agent stays as it is.
	print("\nStarting the agent...")
	if not start_periphery(args):
		report_failed_start(args, bin_dir)
		sys.exit(1)

	print("Finished setting up the agent.\n")
	print(f'Note. Use "systemctl{user} status periphery" to make sure the agent is running')
	print(f'Note. Use "systemctl{user} enable periphery" to have the agent start on system boot')
	if args.user:
		print(f'Note. Use "sudo loginctl enable-linger $USER" to make sure the agent keeps running after user logs out')

if __name__ == "__main__":
	main()
