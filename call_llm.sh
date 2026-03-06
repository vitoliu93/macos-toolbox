#!/usr/bin/env bash
# call_llm.sh - 极简版 OpenAI 兼容 API 调用脚本
# 依赖: curl, jq

set -e

# 1. 极简的输入处理
if [ $# -gt 0 ] && [ -n "$1" ]; then
	user_prompt="$1"
	sys_prompt="${2:-You are a helpful AI assistant. Provide clear, concise responses.}"
elif [ ! -t 0 ]; then
	user_prompt="$(cat)"
	sys_prompt="${1:-You are a helpful AI assistant. Provide clear, concise responses.}"
else
	echo "Error: no user prompt. Provide an argument or pipe data." >&2
	exit 2
fi

if [ -z "$user_prompt" ]; then
	echo "Error: user prompt is empty" >&2
	exit 2
fi

# 2. 根据脚本名称 (例如 call_kimi.sh -> kimi) 匹配配置
provider=$(basename "$0" | sed 's/call_//;s/\.sh//')
extra_args="{}"

case "$provider" in
kimi)
	api_key="$MOONSHOT_API_KEY"
	model="${MOONSHOT_MODEL_ID:-moonshot-v1-8k}"
	url="${MOONSHOT_BASE_URL:-https://api.moonshot.cn/v1}/chat/completions"
	extra_args='{"thinking": {"type": "disabled"}}'
	;;
cerebras)
	api_key="$CEREBRAS_API_KEY"
	model="${CEREBRAS_MODEL_ID:-llama3.1-8b}"
	url="${CEREBRAS_BASE_URL:-https://api.cerebras.ai/v1}/chat/completions"
	;;
gemini)
	api_key="$GEMINI_API_KEY"
	model="${GEMINI_MODEL_ID:-gemini-2.5-flash}"
	url="${GEMINI_BASE_URL:-https://generativelanguage.googleapis.com/v1beta/openai}/chat/completions"
	;;
openrouter)
	api_key="$OPENROUTER_API_KEY"
	model="${OPENROUTER_MODEL_ID:-openai/gpt-4o-mini}"
	url="${OPENROUTER_BASE_URL:-https://openrouter.ai/api/v1}/chat/completions"
	;;
llm)
	api_key="$GEMINI_API_KEY"
	model="${GEMINI_MODEL_ID:-gemini-2.5-flash}"
	url="${GEMINI_BASE_URL:-https://generativelanguage.googleapis.com/v1beta/openai}/chat/completions"
	;;
*)
	echo "Unknown provider: $provider" >&2
	exit 1
	;;
esac

# 3. 构造 Payload 并发送请求
jq -n \
	--arg model "$model" \
	--arg sys "$sys_prompt" \
	--arg user "$user_prompt" \
	--argjson extra "$extra_args" \
	'{
    model: $model,
    messages: [
      { role: "system", content: $sys },
      { role: "user", content: $user }
    ]
  } + $extra' |
	curl -sS -X POST "$url" \
		-H "Content-Type: application/json" \
		-H "Authorization: Bearer $api_key" \
		-d @- |
	jq -r 'if type == "object" and .choices[0].message.content != null then .choices[0].message.content else . end'
