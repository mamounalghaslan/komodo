#!/bin/sh

## Refuses the old name of this program, Komodo, wherever it isn't on the list below:
##
##   sh scripts/check-old-name.sh
##
## Upper or lower case, in the files of this repository and in their names. To let it stay in a new
## place, add a line to the list, with the reason. Runs in CI, with GNU or BusyBox tools.

set -eu
cd "$(dirname "$0")/.."

work="$(mktemp -d)"
trap 'rm -rf "${work}"' EXIT
: >"${work}/list"

# allow <files> <text> <reason>
# Where the old name may stay. <files> is a regular expression for the whole path, <text> one for
# the part of the line which may be there: the rest of the line is still checked.
allow() {
  printf '%s\t%s\n' "$1" "$2" >>"${work}/list"
}

## Anywhere

allow '.*' 'Komodo v?2\.4|2\.4 Komodo|older Komodo' \
  'The version before this one was called so. What it did or stored has to be told apart.'
allow '.*' '(\[Komodo\]\()?https://github\.com/moghtech/komodo(">Komodo)?' \
  'The original project, which this is a fork of.'

## Docs

allow 'docsite/docs/upgrade-from-2\.4\.md' '.*' \
  'It is about the change from the old name to the new one.'
allow 'docsite/docs/(install|connect-servers|configuration|backup-and-restore|jobs-and-keys)\.md' \
  '-p komodo|komodo-(core|periphery)-1|KOMODO_[A-Z_]*|/etc/komodo|~/(\.config/)?komodo|read `komodo`' \
  'What an install which came from 2.4 still has: containers, settings, folders.'
allow 'docsite/docs/(configuration|backup-and-restore)\.md' '\| `komodo` \||name `komodo`' \
  'The default name of the database, see below.'
allow 'docsite/docs/(install|intro)\.md' 'Is Tegu or Komodo|if you have Komodo running' \
  'Leads those who have the old program to the upgrade.'
allow 'readme\.md|docsite/docs/intro\.md' \
  'smaller than a Komodo dragon, as this is a smaller Komodo|Komodo was made by' \
  'Where the name comes from, and the credit.'
allow 'docsite/docs/development\.md' 'the old name, Komodo' 'Tells what this script does.'
allow 'scripts/check-old-name\.sh' '.*' 'This script.'

## Settings and folders of 2.4, which still work

allow 'bin/core/src/config/(env|km_file)\.rs|client/core/rs/src/entities/config/removed\.rs' '.*' \
  'They read the old names of settings, and the file of the old program km.'
allow 'bin/(core|periphery)/tests/fixtures/.*-2\.4\.toml' '.*' 'Files of 2.4, for the tests.'
allow 'config/core\.config\.toml|client/core/rs/src/entities/config/core\.rs|bin/core/(src/config/mod|src/auth/login_tests)\.rs|bin/core/healthcheck\.sh' \
  'KOMODO_[A-Z_]*|`?komodo\.cli' \
  'The old names of settings.'
allow 'bin/core/src/(main|config/mod)\.rs' 'https://(komodo\.example|example\.komodo)\.com' \
  'The example addresses in the settings of 2.4. Core warns when one is still set.'
allow 'config/periphery\.config\.toml|scripts/(setup-periphery\.py|readme\.md)|client/core/rs/src/entities/config/periphery\.rs|bin/periphery/src/config/mod\.rs|ui/src/pages/settings/add-server\.tsx' \
  '/etc/komodo|(~|\$HOME|\{home_dir\})?/(\.config/)?komodo|`komodo` in place of `tegu`|(join|contains)\("komodo"\)' \
  'The folders of an agent which 2.4 installed. It keeps them, with its keys.'
allow 'scripts/test_setup_periphery\.py' '.*' 'Tests which of the old and new folders is used.'

## Data 2.4 stored

allow 'lib/database/src/encryption/.*\.rs|bin/core/src/encryption\.rs' \
  'komodo:|komodo-encryption-key-id-v1|still called Komodo' \
  'Part of every encrypted value and of the id of its key. With another text, none could be read.'
allow 'config/core\.config\.toml|client/core/rs/src/entities/config/mod\.rs' \
  'Default: `?komodo`?\.|db_name = "komodo"|"komodo"\.to_string\(\)' \
  'The default name of the database. With another one, a Core which upgrades would open an empty one.'
allow 'bin/core/src/(auth/mod|helpers/status)\.rs' 'komodo\.(User|Server)' \
  'An error of MongoDB, with the default name of the database.'
allow 'bin/core/src/auth/mod\.rs' 'by "Komodo"|provider\("Komodo"\)' \
  'Who issued the logins of 2.4. They must not count anymore.'
allow 'bin/core/src/helpers/update\.rs|lib/database/src/encryption/updates/tests\.rs' '"Komodo shutdown"' \
  'A text 2.4 stored in Updates.'
allow 'ui/src/lib/disk\.test\.mjs' 'say Komodo|"Komodo"' 'The same text, which the page still knows.'
allow 'lib/transport/src/websocket/session\.rs' 'the handshake of Komodo$' \
  'Goes on with "before v2.4" on the next line.'

# With files which are new and not added yet, but not the ignored ones.
git ls-files -co --exclude-standard >"${work}/files"
[ -s "${work}/files" ] || { echo "No files found to check" >&2; exit 1; }

# <path>:<line>:<text>, with line 0 for a path itself. No match at all isn't an error here.
{
  sed 's/^.*$/&:0:&/' "${work}/files" | grep -i 'komodo' || true
  tr '\n' '\0' <"${work}/files" | xargs -0 grep -Hins 'komodo' || true
} >"${work}/found"

awk '
  # The list
  NR == FNR {
    tab = index($0, "\t")
    files[++n] = "^(" substr($0, 1, tab - 1) ")$"
    text[n] = substr($0, tab + 1)
    next
  }
  {
    path = $0; sub(/:.*/, "", path)
    rest = substr($0, length(path) + 2)
    line = rest; sub(/:.*/, "", line)
    rest = substr(rest, length(line) + 2)
    left = rest
    for (i = 1; i <= n; i++)
      if (path ~ files[i] && gsub(text[i], " ", left)) used[i] = 1
    if (tolower(left) ~ /komodo/) {
      print path (line > 0 ? ":" line : " (its name)") ": " substr(rest, 1, 200)
      bad = 1
    }
  }
  END {
    if (bad) print "\nThe program is called Tegu now. If the old name has to stay there, add it to the list in scripts/check-old-name.sh, with the reason."
    for (i = 1; i <= n; i++)
      if (!used[i]) {
        print "On the list in scripts/check-old-name.sh, but found nowhere, take it out: " files[i] "  " text[i]
        bad = 1
      }
    exit bad
  }
' "${work}/list" "${work}/found"
