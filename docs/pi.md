# pi 作为 LLM 底座

本仓库的所有 LLM 调用统一走 `pi -p` 子进程，不再自己拼 HTTP 请求。

## 分层

```
[bin commands]    src/bin/*.rs        参数解析、退出码、stdout 约定
[service core]    src/en_core.rs      模式路由、提示词、剪贴板、章节解析、日志
                  src/bin/reader.rs
[agent]           src/agent.rs        唯一知道 pi 存在的模块
[external]        pi → provider       凭证、模型目录、HTTP、重试
```

规则：`agent.rs` 以上的代码不出现 `pi`、provider 名、API key、URL。
`agent.rs` 只暴露一个入口 `run(&Request)`。

## agent.rs 接口

```rust
pub struct Request<'a> {
    pub model: &'a str,           // 友好名，见下表
    pub system: &'a str,
    pub user: &'a str,            // 走 stdin
    pub image: Option<&'a Path>,  // 绝对路径，走 @arg
}

pub fn run(req: &Request) -> Result<String, String>;
```

文本和图片共用一条路径。图片不再手写 base64、不再拼 `image_url` JSON。

## pi 调用契约

```
PI_OFFLINE=1 <pi> -p \
  --provider <provider> --model <model_id> \
  [--thinking off] \
  --system-prompt <system> \
  [@<绝对路径图片>] \
  --no-tools --no-session -nc -ne -ns -np
```

逐条的理由：

| 部分 | 必须的原因 |
|---|---|
| `-nc -ne -ns -np` | 不加会把 cwd 的 CLAUDE.md / AGENTS.md、扩展、skills 注入提示词。实测 input token 288 → 21 |
| `--no-tools` | 这是一次文本补全，不是 agent 循环 |
| `--no-session` | 不往 `~/.pi/agent/sessions/` 写文件 |
| `PI_OFFLINE=1` | 跳过启动期更新检查，短请求总耗时约 0.97s |
| user 走 stdin | 绕开 argv 长度限制（reader 的正文可以很大）；**stdin 必须写完即关**，留着不关会挂住 |
| 图片走 `@绝对路径` | pi 按扩展名推 MIME；相对路径依赖 cwd。文件不存在时 pi 报 `File not found` 并退出 |
| 输出 = text mode | stdout 就是模型原文，Markdown 逐字保留，无任何装饰 |
| 失败判定 | `exit != 0` 或 stdout 为空。错误文本在 stderr |

`--mode json` 能拿到 token 和成本，但要重新引入 JSON 解析——正是这次要删的东西。以后真需要成本统计再说。

## pi 可执行文件定位

直接 spawn `pi`，交给 PATH。`~/.zshenv` 里的 `BUN_INSTALL` 让交互式和非交互式 zsh 都能解析到 `~/.bun/bin/pi`，本仓库的命令也都是从 shell 起的。

只有 launchd、Keyboard Maestro 这类不走 zsh 启动文件的宿主才会找不到 pi。真出现了再加一个 `PI_BIN` 环境变量覆盖，现在不加。

## 模型注册表

模型只在代码里选，没有命令行开关。注册表只留有调用方的项。

| 友好名 | pi provider | pi model | thinking | 调用方 |
|---|---|---|---|---|
| `deepseek-v4-flash` | `deepseek` | `deepseek-v4-flash` | 默认 | `en_core` 文本、`translate_en`、`reader` 清洗 |
| `gemini-3.1-flash-lite-preview` | `google` | `gemini-3.1-flash-lite-preview` | 默认 | `reader` 摘要 |
| `gpt-5.6-luna` | `openrouter` | `openai/gpt-5.6-luna` | 默认 | `en_core` 图片 |
| `kimi-k3` | `moonshotai-cn` | `kimi-k3` | `off` | 回退 |

回退链留在 Rust 里，pi 没有这个功能：主模型失败且 provider 不是 `moonshotai-cn` 时，重试一次 `kimi-k3`。图片路径现在也走同一条回退，不再单独写一份。

`cerebras` 没有调用方，直接删。

## OpenRouter 在 pi 里怎么配

**凭证**：本机已由 `~/.zshenv` 的 `OPENROUTER_API_KEY` 提供，pi 直接读，无需任何配置文件。
`pi auth check --provider openrouter --json` 返回 `ready` 即可用。
另外两条路：`~/.pi/agent/auth.json` 写 `{"openrouter": {"type": "api_key", "key": "sk-or-..."}}`（优先级高于环境变量），或交互式 `/login openrouter` 走 OAuth 换一把长期 key。

**选模型**：`--provider openrouter --model openai/gpt-5.6-luna`。模型目录是 pi 内置的，`pi --list-models | grep openrouter` 能看到全量。

**上游路由**：不配。旧代码的 `provider.only: ["OpenAI"]` 不迁移。

`openai/gpt-5.6-luna` 在 OpenRouter 上有 6 条上游线路：3 条 OpenAI（最低 $0.05/$0.30 每百万 token）、2 条 Azure、1 条 Amazon Bedrock（都是 $0.20/$1.20 起）。OpenRouter 默认按价格和可用性排序，最便宜的就是 OpenAI，实测不带 `only` 也落在 OpenAI。

`only` 只在 OpenAI 全部线路不可用时才起作用，效果是把「降级到 Azure」变成「请求失败」——本仓库的用量下这点差价可以忽略，降级比失败好。去掉它同时省掉整个 `~/.pi/agent/models.json`，那个文件是交互式 pi 也读的仓库外状态。

## 语义变化

- `MOONSHOT_BASE_URL` / `DEEPSEEK_BASE_URL` 这类环境变量覆盖失效。pi 不读它们。当前没有调用方依赖，真要换 endpoint 就写 `~/.pi/agent/models.json` 的 `baseUrl`。
- `MOONSHOT_MODEL_ID` 这类「provider 默认模型」环境变量失效。模型只从注册表来。
- API key 不再作为 curl 参数传递，不会出现在 `ps` 输出里。凭证由 pi 从环境变量解析。
- 凭证变量名与现在一致：`moonshotai-cn` 读 `MOONSHOT_API_KEY`，`deepseek` 读 `DEEPSEEK_API_KEY`，`google` 读 `GEMINI_API_KEY`，`openrouter` 读 `OPENROUTER_API_KEY`。这些都在 `~/.zshenv` 里，非交互式 shell 也拿得到。

## 图片

`Payload::Image` 持有一个绝对路径，不再持有 base64。剪贴板里的图片由 `read_clipboard_image` 落到 `$TMPDIR/en_clip_<pid>.png`，请求结束就删。

## 测试

`agent::tests::pi_smoke_test` 标了 `#[ignore]`，动过 `spawn_pi` 之后跑一次 `cargo test -- --ignored`，它需要 pi 和网络。

## 已知代价

- 每次调用多约 0.33s 的 Node 启动开销。
- 多一个运行时依赖：`pi` 必须装着。当前 0.84.1。
- pi 是快速迭代的 npm CLI，`-p` 的输出契约可能变。smoke test 是唯一的哨兵。
