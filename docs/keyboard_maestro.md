# keyboard_maestro — Agent 动态配置 KM 宏的 SOP

Agent(Claude 等)全程脚本化增删改 Keyboard Maestro 宏,不需要用户碰编辑器 UI。
2026-07-20 首次实践:建 `vito_windows` 组两个窗口热键宏,全流程已验证。

## 两个入口

- **Engine**(`tell application "Keyboard Maestro Engine"`):执行侧。
  - `do script <action XML>` — 不建宏直接空跑动作,**开发期迭代用这个**;
  - `do script "<宏名>"` — 按名执行已有宏;
  - `calculate "表达式"` / `getvariable` / `setvariable` — 读算写;
  - `gethotkeys with asstring` — 列出已注册热键,验证注册结果。
- **Editor**(`tell application "Keyboard Maestro"`):持久化侧。
  `make new macro group / macro / trigger / action`,trigger 和 action 的
  `xml` 属性可写,宏本体 XML 只读。

## SOP(按序,勿跳)

1. **空跑验证动作 XML**:Engine `do script`,用 `%WindowFrame%1%` 等 token 写进
   KM 变量再 `getvariable` 读回,确认动作真的生效(无效 XML **静默无操作**,
   不报错——"没报错"不等于"成功")。
2. **拿真窗口沙盒测**:开 TextEdit 临时文档当靶子,别动用户正在用的窗口;
   测完 `close every document saving no` 并复原现场。
3. **持久化**:Editor `make new`(组 → 宏 → trigger + action,XML 用 python
   `plistlib` 生成,别手拼转义)。
4. **验证注册**:`gethotkeys` 确认热键在;`do script "<宏名>"` 端到端跑一遍。
5. 清理测试用 KM 变量(`setvariable` 置空即删除)。

## 已踩过的坑(每条都花过真时间)

1. **ManipulateWindow 的 `Targeting` 必须是 `FrontWindow`**,写 `Front` 静默无效。
   合法字段名从 `/Applications/Keyboard Maestro.app/Contents/Resources/Keyboard
   Maestro Libraries/*.kmlibrary` 里抄,那是官方真实 XML 样本库。
2. **`Preset` 键不存在**——UI 里的"Full Screen/Left Column"预设只是帮你填
   Horizontal/Vertical/Width/HeightExpression 四个表达式,XML 层没有预设。
3. **`calculate` 返回文本不是数字**:AppleScript 里直接和数字比较走字典序,
   逻辑随缘错。所有 `calculate` 结果必须 `as number`/`as integer`。
4. **SCREEN() 数字索引和关键字对不上**(`SCREEN(2)` ≠ `SCREEN(Second)`),
   多屏定位一律用关键字 Main/Second/Third;`SCREEN(Back)` 在三屏下只在两块屏
   之间打转,做不了全循环。
5. **AppleScript 变量名会撞 KM 字典术语**:`sT` 这种两字母名在
   `tell "Keyboard Maestro Engine"` 块里编译失败且报错信息离题
   ("found st")。用长名;写完先 `osacompile -o /dev/null` 过一遍。
6. **热键 Modifiers 是 Carbon 位掩码**:⌘=256、⇧=512、⌥=2048、⌃=4096,求和。
   KeyCode 常用:M=46、↑=126、↓=125。
7. 本 shell 的 osascript **没有辅助功能权限**,System Events 直接用会 -1719;
   但 KM Engine 有——窗口操作放进宏的 ExecuteAppleScript 动作里执行即可。
8. ExecuteAppleScript 动作 XML 最小形态:`MacroActionType=ExecuteAppleScript`
   + `Text`(脚本源码)+ `DisplayKind=None` + `UseText=true`。

## 现有宏(真源在 KM 里,这里是备份口径)

组 `vito_windows`:

| 热键 | 宏名 | 行为 |
|---|---|---|
| ⇧⌃⌥M | move_window_next_screen | 前台窗口挪到下一块屏,按目标屏比例缩放;屏幕数每次实时读,1~3 块屏自适应,>3 块只循环前三块 |
| ⌃⌥⌘↑ | maximize_window | 前台窗口填满当前屏可见区域(非全屏模式) |

move_window_next_screen 是单个 ExecuteAppleScript 动作:KM `calculate` 用
Main/Second/Third 关键字找到窗口中心所在屏 → 算下一屏目标框架(SCREENVISIBLE
比例映射)→ System Events 落位(前台无窗口时静默退出)。丢失可按此思路 + 上表
行为描述重建,或让 agent 读 KM 里的宏 XML 反查。
