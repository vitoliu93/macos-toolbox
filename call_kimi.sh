#!/usr/bin/env bash
# call_kimi.sh - Call Moonshot Kimi API with system and user prompts
#
# Usage:
#   call_kimi.sh [options] [user_prompt] [system_prompt]
#   echo "user_prompt" | call_kimi.sh [options] [system_prompt]
#
# Options:
#   -q, --quiet   Do not print; use exit code only
#
# Input:  user prompt as first arg or STDIN, system prompt as second arg (optional)
# Output: LLM response to STDOUT; diagnostics to STDERR
# Exit:   0=success, 1=API returned empty response, 2=usage, 3=runtime
# Deps:   curl, jq
# Env:    MOONSHOT_API_KEY (required), MOONSHOT_BASE_URL (optional)

set -euo pipefail
IFS=$'\n\t'

quiet=false

# Parse flags
while [ $# -gt 0 ]; do
  case "${1:-}" in
  -q | --quiet)
    quiet=true
    shift
    ;;
  --)
    shift
    break
    ;;
  -*)
    echo "Error: unknown option: $1" >&2
    exit 2
    ;;
  *) break ;;
  esac
done

# Read user input: argument if provided, otherwise STDIN if piped
if [ $# -gt 0 ]; then
  user_prompt="$1"
  shift
elif [ ! -t 0 ]; then
  # Data is being piped in
  user_prompt="$(cat)"
else
  echo "Error: no user prompt. Provide an argument or pipe data." >&2
  exit 2
fi

# Read system prompt: second argument if provided, otherwise use default
if [ $# -gt 0 ]; then
  system_prompt="$1"
else
  system_prompt="You are a helpful AI assistant. Provide clear, concise responses to the user's questions, without any slop text, summary."
fi

# Check if API key is available
if [ -z "${MOONSHOT_API_KEY:-}" ]; then
  echo "Error: MOONSHOT_API_KEY environment variable is not set" >&2
  exit 3
fi

# Check if user prompt is not empty
if [ -z "$user_prompt" ]; then
  echo "Error: user prompt is empty" >&2
  exit 2
fi

MODEL_ID="${MOONSHOT_MODEL_ID:-kimi-k2.5}"
API_KEY="$MOONSHOT_API_KEY"

default_base_url="https://api.moonshot.cn/v1"
base_url="${MOONSHOT_BASE_URL:-$default_base_url}"

# Normalize base URL to avoid duplicate slashes when building endpoint
base_url="${base_url%/}"
API_ENDPOINT="$base_url/chat/completions"

# Prepare the JSON payload
json_payload=$(
  jq -n \
    --arg model "$MODEL_ID" \
    --arg sys "$system_prompt" \
    --arg user "$user_prompt" \
    '{
    model: $model,
    messages: [
      { role: "system", content: $sys },
      { role: "user", content: $user }
    ],
    "thinking": {"type": "disabled"}
  }'
)

# Make API call
response=$(curl -sS -X POST \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer ${API_KEY}" \
  -d "$json_payload" \
  "$API_ENDPOINT" 2>/dev/null) || {
  echo "Error: API request failed" >&2
  exit 3
}

# Check if response contains error
if echo "$response" | jq -e '.error' >/dev/null 2>&1; then
  error_msg=$(echo "$response" | jq -r '.error.message // "Unknown API error"')
  echo "Error: API returned error: $error_msg" >&2
  exit 3
fi

# Extract translation from response
llm_response=$(echo "$response" | jq -r '.choices[0].message.content // empty' 2>/dev/null)

# Check if response was successful
if [ -z "$llm_response" ]; then
  echo "Error: Could not extract response from API" >&2
  exit 1
fi

# Output the response
$quiet || printf '%s\n' "$llm_response"

# Check if response appears to be successful (non-empty)
if [ -n "$llm_response" ]; then
  exit 0
else
  exit 1
fi
