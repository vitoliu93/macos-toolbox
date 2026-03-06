#!/usr/bin/env bash
# translate_en.sh - Minimal English translator

set -e
_script_path="${BASH_SOURCE:-$0}"
script_dir="$(CDPATH= cd -- "$(dirname -- "$_script_path")" && pwd -P)"

# 极简的输入处理
if [ $# -gt 0 ] && [ -n "$1" ]; then
	input_text="$1"
elif [ ! -t 0 ]; then
	input_text="$(cat)"
else
	echo "Error: no input. Provide an argument or pipe data." >&2
	exit 1
fi

if [ -z "$input_text" ]; then
	echo "Error: input text is empty" >&2
	exit 1
fi

sys_prompt="You are an expert Chinese-to-English translator. Restate the user's Chinese text in natural, idiomatic English that conveys the same intent. Provide only the translation without additional commentary."

# 直接调用 kimi (由 call_llm.sh 驱动)
"$script_dir/call_kimi.sh" "$input_text" "$sys_prompt"
