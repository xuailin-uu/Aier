#!/usr/bin/env bash
set -eu
target=$1
input=$2
output=$3
if [ "$target" != wsl ]; then
    printf '%s\n' 'expected WSL route' >&2
    exit 2
fi
directory=$(cd "$(dirname "$0")" && pwd)
bash "$directory/worker.sh" $input $output
