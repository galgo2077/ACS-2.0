#!/bin/sh
# Run only from a trusted release checkout. No caller-selected input path.
set -eu
cd "$(dirname "$0")"
export NIX_PATH=''
data=$(nix-instantiate --eval --strict --json --restrict-eval - < ../../acs.nix)
case "${1-}" in
    --check) printf '%s\n' "$data" | cmp - defaults-v1.json ;;
    '') printf '%s\n' "$data" ;;
    *) echo 'usage: sh src/config/export.sh [--check]' >&2; exit 2 ;;
esac
