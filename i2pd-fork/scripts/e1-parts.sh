# shellcheck shell=sh
# e1-parts.sh -- the stand modes of a part of the CI job e1 (POSIX sh, sourced
# by ci-e1-cases.sh, ci-evidence.sh and e1-selftest.sh; docs/plans/ci-e1-parts.md).
# e1_part_modes <e1-parts.txt> [part]: the modes of that part, or of all parts
# in order when part is empty; status 1 if the file or the part is missing.
e1_part_modes() {
  [ -f "$1" ] || return 1
  if [ -z "${2:-}" ]; then
    _m=$(sed -e 's/#.*//' "$1" | awk 'NF > 1 { for (i = 2; i <= NF; i++) printf "%s ", $i }')
  else
    _m=$(sed -e 's/#.*//' "$1" | awk -v p="$2" '$1 == p { for (i = 2; i <= NF; i++) printf "%s ", $i }')
  fi
  _m=${_m% }
  [ -n "$_m" ] || return 1
  echo "$_m"
}
