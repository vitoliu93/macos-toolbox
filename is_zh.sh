#!/usr/bin/env bash

# is_zh.sh - Detect Chinese characters (tube-friendly)
#
# Usage:
#   is_zh.sh [text]
#   echo "text" | is_zh.sh
# Options:
#   -q, --quiet   Do not print; use exit code only
# Input:
#   - From first argument, or from STDIN when piped
# Output:
#   - Prints "zh" if any CJK Unified Ideograph (U+4E00–U+9FFF) is present,
#     otherwise prints "other". In quiet mode, prints nothing.
# Exit status:
#   - 0 if Chinese characters found
#   - 1 if not found
#   - 2 on usage error

set -euo pipefail

quiet=false

# Parse flags
while [ $# -gt 0 ]; do
  case "${1:-}" in
    -q|--quiet) quiet=true; shift ;;
    --) shift; break ;;
    -*) echo "Error: unknown option: $1" >&2; exit 2 ;;
    *) break ;;
  esac
done

# Read input: argument if provided, otherwise STDIN if piped
if [ $# -gt 0 ]; then
  input_text="$1"
elif [ ! -t 0 ]; then
  # Data is being piped in
  input_text="$(cat)"
else
  echo "Error: no input. Provide an argument or pipe data." >&2
  exit 2
fi

# Detect presence of Chinese chars using Perl for Unicode handling
if printf '%s' "$input_text" | perl -CS -Mutf8 -ne 'exit((/[\x{4E00}-\x{9FFF}]/)?0:1)'; then
  $quiet || printf '%s\n' "zh"
  exit 0
else
  $quiet || printf '%s\n' "other"
  exit 1
fi
