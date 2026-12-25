# 快捷键与鼠标交互规范（Keybindings & Mouse）

所有页面必须遵守本规范，避免快捷键冲突，并保证**键盘与鼠标操作完全对等**（参考 Codex CLI / OpenCode / lazygit 交互习惯）。

---

## 一、全局快捷键（非文本输入模式下始终生效）

| 按键 | 对应 `Action` | 行为说明 |
| :--- | :--- | :--- |
| `1` ~ `6` | `SwitchTab(Tab)` | 直达 6 个主页面（概览/节点/配置/连接/日志/设置） |
| `Tab` / `Shift+Tab` | `NextTab` / `PrevTab` | 循环切换主页面 |
| `Ctrl+P` 或 `:` | `OpenCommandPalette` | 打开模糊搜索命令面板 |
| `?` | `ToggleHelpModal` | 打开/关闭快捷键帮助浮层 |
| `m` | `CycleMode` | 循环切换代理模式（Rule → Global → Direct） |
| `r` | `RefreshCurrentView` | 刷新当前页面数据 |
| `Esc` | `DismissOverlay` | 依次关闭弹窗 → 退出搜索模式 → 清除临时提示 |
| `q` | `Quit` | 无弹窗且非输入模式时退出 TUI（不影响后台内核） |
| `Ctrl+C` | `ForceQuit` | 任何状态下立即恢复终端并退出 TUI |

---

## 二、通用列表与多栏导航

| 按键 | 对应 `Action` | 行为说明 |
| :--- | :--- | :--- |
| `↑` / `k` | `MoveUp` | 列表光标上移一行 |
| `↓` / `j` | `MoveDown` | 列表光标下移一行 |
| `PageUp` / `Ctrl+U` | `PageUp` | 向上翻半页/一页 |
| `PageDown` / `Ctrl+D` | `PageDown` | 向下翻半页/一页 |
| `g` / `Home` | `JumpTop` | 跳至列表顶部 |
| `G` / `End` | `JumpBottom` | 跳至列表底部 |
| `←` / `h` | `FocusLeft` | 多栏布局焦点切至左栏 |
| `→` / `l` | `FocusRight` | 多栏布局焦点切至右栏 |
| `/` | `EnterSearch` | 进入当前页实时过滤输入 |
| `Enter` | `Confirm` | 执行当前焦点项的主操作 |

---

## 三、页面专属快捷键

| 页面 | 按键 | 行为说明 |
| :--- | :--- | :--- |
| **1 概览（Overview）** | `T` / `Space` | 切换 TUN 开关（弹窗确认或直接切换，按设置） |
| **2 节点（Proxies）** | `Enter` | 切换当前分组选中节点 |
| | `t` | 测试当前高亮节点延迟 |
| | `T` | 并发测试当前分组全部节点延迟 |
| | `u` | 取消当前分组的固定节点（`DELETE /proxies/:name`） |
| | `s` | 循环切换节点排序（默认 / 延迟升序 / 名称字母序） |
| **3 配置（Profiles）** | `Enter` | 激活选中配置（覆写合并 → `concord -t` 校验 → 热重载） |
| | `a` | 弹窗导入新订阅（URL 或本地路径） |
| | `u` | 更新当前选中订阅 |
| | `U` | 更新全部远端订阅 |
| | `v` | 仅执行 `concord -t` 校验并查看告警明细 |
| | `d` | 删除选中配置（需二次确认弹窗） |
| **4 连接（Connections）** | `x` | 断开当前选中连接 |
| | `X` | 断开全部活跃连接（需二次确认弹窗） |
| | `s` | 切换排序字段（开始时间 / 下载量 / 上传量 / 速率） |
| | `Space` | 暂停/恢复连接列表刷新（方便阅读与筛选） |
| **5 日志（Logs）** | `Space` | 暂停/恢复日志滚动 |
| | `f` | 循环切换最低日志级别（Debug / Info / Warning / Error） |
| | `c` | 清空当前屏幕日志缓存 |
| **6 设置（Settings）** | `Enter` / `Space` | 开关布尔项或弹窗编辑端口/文本配置 |
| | `g` | 更新 GeoIP / GeoSite 数据库 |
| | `f` | 清理 DNS & Fake-IP 缓存 |

---

## 四、命令面板内置指令（`Ctrl+P` / `:`）

支持拼音/英文子串模糊匹配：
- `mode rule` / `mode global` / `mode direct`：切换代理模式
- `tun on` / `tun off` / `tun toggle`：控制 TUN 模式
- `delay group`：测当前分组延迟
- `profile reload` / `profile update-all`：重载或更新订阅
- `cache flush-dns` / `cache flush-fakeip`：清空缓存
- `geo update`：更新地理数据库
- `connections close-all`：断开全部连接
- `quit`：退出 TUI

---

## 五、鼠标交互规范

| 鼠标动作 | 行为说明 |
| :--- | :--- |
| **左键单击顶栏 `Mode` / `TUN` 徽章** | 切换代理模式 / 切换 TUN 开关 |
| **左键单击 Tab 标签** | 切换至对应主页面 |
| **左键单击列表行** | 选中该行并切换焦点到该栏 |
| **左键双击节点/配置行**（300ms 内同坐标） | 直接执行 `Confirm`（切换节点 / 激活配置） |
| **左键单击弹窗按钮** | 执行确认 / 取消 / 关闭操作 |
| **左键单击弹窗外遮罩区域** | 关闭当前非强制弹窗（等价于 `Esc`） |
| **滚轮上/下（`ScrollUp` / `ScrollDown`）** | 根据鼠标当前所处的 `Rect` 滚动对应栏的列表（互不干扰），默认步长 3 行 |

### 命中优先级规则
`HitMap` 在每帧渲染时按绘制顺序追加 `(Rect, MouseTarget)`，命中检测时**倒序遍历**：
1. 弹窗/命令面板层（最顶层，包含全屏遮罩，防止点穿底层列表）；
2. 顶栏快捷按钮与 Tab 栏；
3. 主工作区左右栏与列表项；
4. 底栏提示区（支持点击 `? 帮助` 与 `Ctrl+P 命令面板`）。
