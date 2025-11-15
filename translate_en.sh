#!/usr/bin/env bash
# translate_en.sh - Translate Chinese text to natural English using Moonshot API
#
# Usage:
#   translate_en.sh [options] [text]
#   echo "text" | translate_en.sh [options]
#
# Options:
#   -q, --quiet   Do not print; use exit code only
#
# Input:  first arg or STDIN
# Output: English translation to STDOUT; diagnostics to STDERR
# Exit:   0=success, 1=translation failed, 2=usage, 3=runtime
# Deps:   curl, jq
# Env:    MOONSHOT_API_KEY (required), MOONSHOT_BASE_URL (optional)

set -euo pipefail
IFS=$'\n\t'

quiet=false

# Resolve this script's directory to call sibling tools reliably
# Prefer BASH_SOURCE when available (bash); fallback to $0 for sh
_script_path="${BASH_SOURCE:-$0}"
script_dir="$(CDPATH= cd -- "$(dirname -- "$_script_path")" && pwd -P)"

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

# Check if API key is available
if [ -z "${MOONSHOT_API_KEY:-}" ]; then
  echo "Error: MOONSHOT_API_KEY environment variable is not set" >&2
  exit 3
fi

# Check if input is not empty
if [ -z "$input_text" ]; then
  echo "Error: input text is empty" >&2
  exit 2
fi

system_prompt="You are an expert Chinese-to-English translator. Restate the user's Chinese text in natural, idiomatic English that conveys the same intent. Provide only the translation without additional commentary."

# Call the Kimi API using the wrapper script (sibling file)
translation="$("$script_dir"/call_kimi.sh "$input_text" "$system_prompt")" || {
  exit_code=$?
  # call_kimi.sh failed, try OpenRouter as fallback
  echo "Warning: Kimi API failed (exit code $exit_code), trying OpenRouter fallback..." >&2
  translation="$("$script_dir"/call_openrouter.sh "$input_text" "$system_prompt")" || {
    fallback_exit_code=$?
    echo "Error: Both Kimi and OpenRouter APIs failed (exit codes $exit_code, $fallback_exit_code)" >&2
    exit $fallback_exit_code
  }
}

# Output the translation
$quiet || printf '%s\n' "$translation"

# Check if translation appears to be successful (non-empty and different from input)
if [ -n "$translation" ] && [ "$translation" != "$input_text" ]; then
  exit 0
else
  exit 1
fi
