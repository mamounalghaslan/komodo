#!/bin/sh

## Refuses the old name of this program, Komodo, wherever it isn't on the list below:
##
##   sh scripts/check-old-name.sh
##
## Upper or lower case, in the files git knows and in their names: 'git add' a new file first. To let
## it stay in a new place, add an entry to the list, with the reason. Runs in CI, with GNU or BusyBox
## tools.

set -eu
# Bytes, as not every file is text.
export LC_ALL=C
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

# Only what an install of 2.4 has, and not the new images under the old name (komodo-core:3.0.0).
allow 'docsite/docs/upgrade-from-2\.4\.md' \
  '-p komodo|komodo/(core\.env|periphery\.env|mongo\.compose\.yaml|\*\.(yaml|env))|komodo-(core|periphery)-1|komodo_default|/etc/komodo/periphery\.config\.toml|`/etc/komodo`|~/\.config/komodo/' \
  'The project, folders and containers of 2.4, which an upgraded install keeps.'
allow 'docsite/docs/upgrade-from-2\.4\.md' \
  '(COMPOSE_)?KOMODO_(BACKUPS_(PATH|FOLDER)|KEEP_UPDATES_FOR_DAYS|TITLE=Komodo|DATABASE_DB_NAME|\.\.\.)|s/KOMODO_/|\(KOMODO\|TEGU\)|komodo\.cli\.toml' \
  'The settings of 2.4, and how to rename them.'
allow 'docsite/docs/upgrade-from-2\.4\.md' \
  'komodo-2\.4|komodo_2_4|ghcr\.io/moghtech/komodo-(core|periphery):2\.4\.0' \
  'What is saved of 2.4, to go back to it, and its images.'
allow 'docsite/docs/upgrade-from-2\.4\.md' \
  '\| `komodo` \||`komodo` on this page|, and `komodo` if you|called `komodo`|_PASSWORD" komodo|DATABASE_ADDRESS/komodo' \
  'The name of the project, of its folder and of the database.'
allow 'docsite/docs/upgrade-from-2\.4\.md' \
  'still called Komodo|tab still says Komodo|`title = "Komodo"`|instead of `Komodo`|a schedule in Komodo|`komodo\.example\.com`' \
  'What still says Komodo after the upgrade, or did before it.'
allow 'docsite/docs/install\.md' '`-p komodo`|`komodo-core-1`' \
  'What an install which came from 2.4 has instead.'
allow 'docsite/docs/connect-servers\.md' \
  '`komodo-periphery-1`|`/etc/komodo(/periphery\.config\.toml)?`|`~/\.config/komodo`|`~/komodo/keys`' \
  'The same, for an agent.'
allow 'docsite/docs/configuration\.md' '`/etc/komodo`|`KOMODO_`' 'The same, for the settings.'
allow 'docsite/docs/backup-and-restore\.md' \
  'read `komodo` for|`-p komodo`|`komodo-core-1`|`/etc/komodo/backups`|`KOMODO_DATABASE_DB_NAME`' \
  'The same, for a backup.'
allow 'docsite/docs/jobs-and-keys\.md' '`komodo-core-1`' 'The same, for a login.'
allow 'docsite/docs/(configuration|backup-and-restore)\.md' \
  '`TEGU_DATABASE_DB_NAME` \| `komodo` \||into the name `komodo`' \
  'The default name of the database, see below.'
allow 'docsite/docs/(install|intro)\.md' 'Is Tegu or Komodo|if you have Komodo running' \
  'Leads those who have the old program to the upgrade.'
allow 'readme\.md|docsite/docs/intro\.md' \
  'smaller than a Komodo dragon, as this is a smaller Komodo|Komodo was made by' \
  'Where the name comes from, and the credit.'
allow 'docsite/docs/development\.md' 'the old name, Komodo' 'Tells what this script does.'
allow 'scripts/check-old-name\.sh' '.*' 'This script.'

## Settings and folders of 2.4, which still work

allow 'bin/core/src/config/(env|km_file)\.rs|client/core/rs/src/entities/config/removed\.rs' \
  '(KOMODO|komodo|Komodo)_[A-Za-z0-9_]*' \
  'They read the old names of settings.'
allow 'bin/core/src/config/env\.rs' \
  '"KOMODO"|KOMODOTITLE|Core was Komodo|db_name, "komodo"|stays_komodo|/etc/komodo' \
  'The old prefix, the old folder and the default name of the database, see below.'
allow 'bin/core/src/config/env\.rs|client/core/rs/src/entities/config/removed\.rs' 'komodo\.example' \
  'An address an install of 2.4 has set, in tests.'
allow 'bin/core/src/recovery\.rs' 'KOMODO_DATABASE_DB_NAME|"KOMODO_"|"komodo"' \
  'What Komodo 2.4 reads a restored database from, and the default name of the database, in tests.'
allow 'bin/core/src/config/km_file\.rs' 'komodo\.cli|\.config/komodo' \
  'The file and folder of the old program km.'
allow 'bin/(core|periphery)/tests/fixtures/.*-2\.4\.toml' '.*' 'Files of 2.4, for the tests.'
allow 'config/core\.config\.toml' \
  'KOMODO_TITLE for TEGU_TITLE|KOMODO_MONGO_\*|the older KOMODO_(PERIPHERY_PUBLIC_KEY|CLI_BACKUPS_FOLDER|CLI_MAX_BACKUPS)|`komodo\.cli\.\*`' \
  'The old names of settings.'
allow 'client/core/rs/src/entities/config/core\.rs' \
  '`KOMODO_` in place of|older variable KOMODO_CLI_(BACKUPS_FOLDER|MAX_BACKUPS)' \
  'The same.'
allow 'bin/core/src/config/mod\.rs' \
  'named KOMODO_\.\.\.|"KOMODO_(CONFIG_PATHS|AWS_ACCESS_KEY_ID|\{\})"|`komodo\.cli\.\*`' \
  'The same, in a message of Core and in tests.'
allow 'bin/core/src/auth/login_tests\.rs' '"KOMODO_(CONFIG_PATHS|LOCAL_AUTH)"' 'The same, in a test.'
allow 'bin/core/healthcheck\.sh' 'KOMODO_(PORT|SSL_ENABLED)' 'The same.'
allow 'bin/core/src/(main|config/mod)\.rs' '"https://(komodo\.example|example\.komodo)\.com"' \
  'The example addresses in the settings of 2.4. Core warns when one is still set.'
allow 'config/periphery\.config\.toml' 'or /etc/komodo where only|`komodo` in place of `tegu`' \
  'The folders of an agent which 2.4 installed. It keeps them, with its keys.'
allow 'scripts/setup-periphery\.py|scripts/readme\.md' \
  '/etc/komodo, or ~/komodo\)|"/etc/komodo"|\{home_dir\}/(\.config/)?komodo|`/etc/komodo`|`\$HOME/(\.config/)?komodo`' \
  'The same.'
allow 'client/core/rs/src/entities/config/periphery\.rs|bin/periphery/src/config/mod\.rs' \
  '`/etc/komodo`|"/etc/komodo"|(join|contains)\("komodo"\)' \
  'The same, in the code and its tests.'
allow 'ui/src/pages/settings/add-server\.tsx' '<Named>/etc/komodo</Named>' 'The same, on the page.'
allow 'scripts/test_setup_periphery\.py' '.*' 'Tests which of the old and new folders is used.'

## Data 2.4 stored

allow 'lib/database/src/encryption/.*\.rs|bin/core/src/encryption\.rs' \
  '["`]komodo:|"komodo-encryption-key-id-v1"|still called Komodo' \
  'Part of every encrypted value and of the id of its key. With another text, none could be read.'
allow 'config/core\.config\.toml|client/core/rs/src/entities/config/mod\.rs' \
  'Default: (komodo\. That is the name from before|`komodo`\.)|# database\.db_name = "komodo"|"komodo"\.to_string\(\)' \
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

# Separated by zero bytes, as git writes some names in another way otherwise.
git ls-files -z >"${work}/files"
[ -s "${work}/files" ] || { echo "No files found to check" >&2; exit 1; }

# <path>:<line>:<text>, with line 0 for a path itself. No match at all isn't an error here.
# -a: a match in a file which isn't text would only be told in other words, and not be seen below.
{
  tr '\0' '\n' <"${work}/files" | sed 's/^.*$/&:0:&/' | grep -ai 'komodo' || true
  xargs -0 grep -aHins 'komodo' <"${work}/files" || true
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
