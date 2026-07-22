# Vito's user level utility codebase

- 把这个仓库当成一个 Rust CLI monorepo，但保持“一个命令 = 一个独立可执行文件”。
- 推荐结构是：源码放 src/，共享逻辑放 src/lib.rs，每个命令放 src/bin/<command>.rs。
- 直接使用 target/release 里的构建产物，不维护额外的 dist 分发目录。
- 因为这是个人 macOS 工具箱，不做 public 发布，默认按“本机优先、最小工程化、便于学习
  Rust”设计，不加跨平台兼容层。
- 命名偏好是统一使用 snake_case；更看重一致性、低心智负担和真实日常可用性，而不是照搬正式项
  目的分发或命名习惯。可以自由发挥，但尽量朝更轻、更直接、更少维护步骤的方向收敛。
- voice_key(虚拟 HID 右⌘ 触发豆包语音)是 root launchd 守护 + socket 客户端的
  双形态命令,背景、更新/卸载流程、Karabiner 鼠标键位表和踩坑记录见
  docs/voice_key.md——动它之前先读。
- Keyboard Maestro 宏由 agent 脚本化增删改(Engine 空跑验证 → Editor 持久化),
  SOP、坑清单和现有热键宏见 docs/keyboard_maestro.md——加宏之前先读。
