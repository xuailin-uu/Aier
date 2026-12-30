#!/usr/bin/env bash
set -eu
input=$1
output=$2
printf 'wsl\n' > "$output"
cat "$input" >> "$output"
