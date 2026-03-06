# Vito's user level utility codebase

- 把这个仓库当成一个 Rust CLI monorepo，但保持“一个命令 = 一个独立可执行文件”。
- 推荐结构是：源码放 src/，共享逻辑放 src/lib.rs，每个命令放 src/bin/<command>.rs。
- 直接使用 target/release 里的构建产物，不维护额外的 dist 分发目录。
- 因为这是个人 macOS 工具箱，不做 public 发布，默认按“本机优先、最小工程化、便于学习
  Rust”设计，不加跨平台兼容层。
