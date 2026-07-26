# voice_key — 虚拟 HID 右⌘,触发豆包语音输入

## 为什么存在(背景,一句话版)

豆包输入法在 **IOKit HID 层**监听物理右⌘ 触发语音输入;一切 CGEvent 合成按键
(Keyboard Maestro / BTT / OpenLogi 的注入)都会被它忽略。唯一软件可走的路是
**DriverKit 虚拟键盘**——系统眼里它是一块真键盘。Karabiner-Elements 的
Karabiner-DriverKit-VirtualHIDDevice 驱动提供了这个能力,`voice_key` 借它发键。

## 架构

- `src/bin/voice_key.rs`,依赖 `karabiner-driverkit` crate(kanata 同款,
  封装了对 Karabiner 驱动守护的 C++ 客户端)。
- **daemon 形态**:`voice_key daemon` 以 root 常驻(launchd LaunchDaemon
  `vito.voice_key`),启动时注册一个不存在的 vid:pid(0x5A5A:0x5A5A)骗过
  `grab()` 的前置检查——只建虚拟键盘、不 seize 任何真实设备;虚拟键盘持久
  存在(避免每次弹 Keyboard Setup Assistant + 2 秒握手延迟)。
- **客户端**:`voice_key toggle|tap|down|up|hold <ms>` 经
  `/var/run/voice_key.sock`(0666)发一行命令,毫秒级、无需 sudo。
  toggle 状态由 daemon 维护(第一次=按下,再次=松开)。
- 豆包语义:按下右⌘=开始听,松开=结束并落字(长按模式);tap 的一按一松
  会"开始+立即结束",所以对豆包用 toggle / down+up / hold,不用 tap。

## 安装/更新/卸载

装机现状:二进制在 `/usr/local/bin/voice_key`(root 属主,不直接跑
target/release 里的产物——root 服务不执行用户可写文件),plist 在
`/Library/LaunchDaemons/vito.voice_key.plist`(RunAtLoad + KeepAlive),
日志 `/var/log/voice_key.log`。

```sh
# 更新
cargo build --release --bin voice_key
sudo cp target/release/voice_key /usr/local/bin/voice_key
sudo launchctl kickstart -k system/vito.voice_key

# 卸载(4 处落点)
sudo launchctl bootout system/vito.voice_key
sudo rm /Library/LaunchDaemons/vito.voice_key.plist
sudo rm /usr/local/bin/voice_key /var/log/voice_key.log
# /var/run/voice_key.sock 是运行时产物,可不管
```

## 依赖与共存

- **硬依赖 Karabiner 的 DriverKit 驱动扩展**处于 activated 状态(装
  Karabiner-Elements 时批准的那个系统扩展)。卸载 Karabiner-Elements 会带走
  驱动,voice_key 随之失效。
- 与 Karabiner 主程序(karabiner_grabber)**共存无冲突**:驱动守护支持多客户端,
  voice_key 是第二块虚拟键盘,和 KE 自己那块并行。
- 与 macOS 键盘助理:虚拟键盘首次出现会弹 Keyboard Setup Assistant,认一次
  (或 Quit)即永久记住。

## 配套的 Karabiner 鼠标键位(MX Master 3S,BLE,vid 1133 pid 45108)

`~/.config/karabiner/karabiner.json`,为 voice vibe coding 设计的按键簇:

| 物理键 | Karabiner from | 输出 | 用途 |
|---|---|---|---|
| 前进侧键 | button5 | right_command | 按住说话(豆包长按模式) |
| 后退侧键 | button4 | return_or_enter | 说完提交(enter 最高频,放最好按的侧键) |
| 滚轮中键 | button3 | escape | 打断/取消 |
| 拇指托手势键 | button6 | delete_or_backspace | 删错字(button6 可靠性见坑 1) |
| 滚轮后方 SmartShift 键 | 未映射 | — | 保留原切换滚动模式功能 |

USB 键盘(vid 1204 pid 16450)在 Karabiner 里 ignore:true——放行以保住系统
设置里按设备的 ⌘/⌥ 交换。键盘一律不由 Karabiner 管控(用户决定)。

## 已踩过的坑(省几小时的那种)

1. **MX Master 拇指托的手势键**默认固件下可能根本不发标准 HID 按钮
   (它是 HID++ CID 0xC3,常由驱动截流),button6 的映射若无效即此因,
   届时删掉该条即可。
2. **HID++ divert 残留**:Logitech 驱动(OpenLogi/Options+)异常退出可能把
   按键截流在私有通道,表现为"某颗键在整个系统层面消失"。解法:鼠标底部
   电源开关断电重启即复位。排查按键失灵先做这个。
3. **macOS 27 beta 蓝牙 HID++ 无回包**:OpenLogi/CLI 能 open 通道但收不到
   任何响应 → OpenLogi 在本机暂时无法管理这只蓝牙鼠标(装了 v0.6.21,闲置)。
   等 macOS 修复或改用 Bolt 接收器再试。
4. **豆包不认 tap**:50ms 一按一松 = 开始+立即结束,面板闪退。用 toggle/hold。
5. MX Master 3S **没有** HID++ 0x1c00/0x8100,设备侧持久重映射(让鼠标自己发
   键盘报文)在硬件上不存在,别再找这条路。
6. **Logi Options+ 与 Karabiner 冲突**:Options+ 的 agent 运行期间会把侧键
   divert 到私有通道,Karabiner 抓着设备也收不到 button4/5/6。停掉 agent
   (`launchctl bootout gui/501/com.logi.cp-dev-mgr`,注意 launchd label
   不是 com.logi.optionsplus)+ 鼠标断电重连即恢复。agent 是登录项,
   下次登录会自启并再次生效。
7. **karabiner.json 鼠标条目必须显式 `"ignore": false`**:指点设备默认
   ignore:true,编辑配置时丢掉这个键 = Karabiner 直接放开鼠标,全部映射
   静默失效(2026-07-20 实测踩中)。
