# UI 基线审计（before）

> 证据：docs/ui/before-*.png（1600x1025 物理像素 = 1280x820 逻辑像素 @125% DPI，DPI-aware 截图）
> 审计口径：ds-design-audit（七项各 1–5 分，必须给可见证据）。时间：2026-11-15 04:00。

## 评分

| 维度 | 分 | 证据 |
|---|---|---|
| 层级 Hierarchy | 2 | 概览页 70% 面积的主卡片是空渐变；真正的状态（在线/音量/灯效）在标题栏 12px 与侧栏底部；3 秒内看不出「设备在不在」。 |
| 字体 Typography | 2 | 30px 标题与 12px 正文之间没有中间层；时间/音量没有等宽数字；歌词预览逐字竖排（见 before-overview.png 右列）。 |
| 颜色 Color | 2 | 紫蓝渐变 + 玻璃拟态铺满所有面板；同时用青/紫/粉/绿/琥珀 5 种强调色，没有唯一行动色；MUTED #7D91AE 在 #0D1B34 上约 4.2:1，小字偏弱。 |
| 间距 Spacing | 2 | 卡片内边距统一，但设置页复选框 18px 方块与标签分两行、行距 ~40px；概览卡内容溢出右边界（进度条/按钮被裁）。 |
| 状态 States | 1 | 看不到 hover/focus/disabled/empty/error 任何状态；歌词页空时间轴只有标题行；按钮无禁用视觉；无焦点环。 |
| 可访问性 Accessibility | 2 | 复选框点击区 18×18；窗口按钮不可见（布局 bug）；部分小字对比不足；键盘焦点不可见。 |
| 文案 Copy | 3 | 中文具体、无空话；但「示例歌曲/示例歌手」是占位；标题栏「等待连接/设备离线」与实际在线设备不符（B1）。 |

**命中 ds-design 禁用套路 4 条**：紫蓝渐变、玻璃拟态铺满、默认字体当展示字、低对比灰小字 + 占位文案。

## 四个真实缺陷（不是审美问题，先修）

| # | 现象 | 根因（代码） | 修法 |
|---|---|---|---|
| B1 | 启动后显示「等待连接 / 设备离线」，但设备在线 | settings 持久化 selection_id 是 serial:415035453737350A，当前枚举给出 path:...，device_worker.connect 精确匹配失败（controller.rs:91-101、device_worker.rs:374-390） | 连接时按 VID:PID 回退到唯一候选，成功后回写新 selection_id；单测覆盖 serial/path 两种格式 |
| B2 | 窗口右上角没有最小化/最大化/关闭按钮 | title_bar 先 horizontal_centered 画左侧，再 with_layout(right_to_left) 另起一行，按钮落在 68px 高度之外被裁（widgets.rs:12-35） | 用绝对 rect 定位按钮，或同一个 horizontal 里 allocate_right |
| B3 | 概览卡内容横向溢出、歌词逐字竖排 | glass_card 用 Frame::show 继承父级 horizontal 布局，卡片内容没有强制 vertical（widgets.rs:162-182；overview.rs:18-28） | 卡片内强制 ui.vertical + 约束 max_rect；歌词预览给最小宽度 |
| B4 | 复选框是方块在上、标签在下，行高失控 | checkbox 先 allocate 18×18 再 label，行内没有水平布局（widgets.rs:454-482） | 整行 24px 水平可点区域，方块+标签在同一行 |

## 结论

当前 UI 不是「再调一下间距」能解决的：布局继承错误、窗口控制缺失、强调色与层级都需重做。按 ds-design 的建议走完整重设计（保留功能与文案，不保留视觉身份）。
