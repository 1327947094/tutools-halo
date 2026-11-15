# F24 — 概览「控制中心」与播放器图标接线

- 状态：**完成**；三档 + 最小窗口截图见 `docs/ui/overview-new/`，真实播放器图标空态见 `docs/ui/icon-demo/`
- 影响范围：`crates/halo-app/src/ui/pages/overview.rs`（重写）、`ui/mod.rs`（概览不套 ScrollArea）、`ui/pages/lyrics.rs`（空态图标）、`ui/widgets.rs`（panel_fixed / spectrum_glyph / led_equalizer）、`artwork.rs`（cover_with_badge、矢量音符占位）、新增 `player_icons.rs`（纹理缓存与绘制）、`main.rs`（模块注册）
- 依赖：`halo-win::player_icons`（F23，从已安装播放器 exe 取图标）；不联网、不打包第三方 logo
- 用户要求（m01560/m01563）：概览照原版「控制中心」布局；歌词页选播放器、没有打开软件时显示播放器图标、没有图标显示默认样式；概览不显示滚动条，三张卡按窗口大小自适应

## 1. 布局

```
标题：控制中心 / 设备 · 播放器 · 歌词同步
┌───────────────────────────────┬──────────────────────┐
│ 正在播放（7/12）               │ Halo PixelBar（5/12） │
│ 封面 + 曲名/艺人/专辑/同步行    │ 均衡器 + 设备下拉      │
│ 时间/进度/上一首·播放·下一首    │ VID/PID、状态、按钮、同步│
├───────────────────────────────┴──────────────────────┤
│ 歌词预览（通栏，当前行 + 下一行）                       │
└──────────────────────────────────────────────────────┘
```

- 概览由 `ui/mod.rs` 直接渲染，**不进入**页面的 `ScrollArea`（其它六页仍可滚动）。
- 三张卡都是固定高度：`widgets::panel_fixed(ui, height)` 用 `allocate_exact_size` 先占位，再返回内边距后的子 `Ui`；内容只在卡片内绘制，不会把页面向下撑。
- 高度分配（`overview.rs::show`）：
  ```
  available = ui.max_rect().bottom() - cursor.y - 16（底部安全边距）
  lyrics   = clamp(available * 0.25, 132, 176)
  row      = available - lyrics - PAGE_SPACING
  ```
  1040×680 实测：卡片高约 306/306，歌词卡 132，页面底部仍留 16 px。

## 2. 自适应细节

| 位置 | 规则 |
| --- | --- |
| 播放器紧凑档 | 卡片内高 < 340 px 时启用：item_spacing 归零、全部显式 4 px 间距、控制按钮 44/36 px、封面按 `inner - 136` 反算（1040 档约 72–100 px） |
| 播放器常规档 | 固定栈 = 标题 24 + 间距 + 时间 17 + 进度 20 + 控制 56 + 控件间距，封面 `clamp(inner - stack - 26, 88, 216)` |
| 设备卡 | 均衡器吃掉剩余高度：紧凑档 reserve 203、常规档 246（含按钮/同步区下移 20 px 与行距放大），均衡器 `clamp(48, 240)`；信息行间距为均衡器→下拉 10、下拉→VID 8、VID→状态 6，按钮/同步区再空 20 px，底部不越卡 |
| 歌词卡 | 高 < 150 px 时当前行 18 / 下一行 13，否则 22 / 15；按剩余高度垂直居中 |
| 无曲目 | 封面位置换成 96–150 px 的播放器图标，下面「未检测到播放器」+ 操作提示，播放/进度/时间整段不画 |

## 3. 播放器图标与默认样式

- 图标来源：`halo_win::player_icons::player_icon(key)`（进程 → App Paths → 开始菜单/桌面 .lnk；见 F23），在后台线程取一次，纹理按 key 缓存在 `player_icons.rs` 的全局表里；UI 线程只读 `TextureHandle`。
- 有图时：封面左下角叠一枚 22–40 px 徽标（深底 + 1 px hairline）；无封面/无曲目时图标直接当封面主体，下面写播放器中文名。
- 没有图标（未安装、受保护进程、未知 key）时画**矢量音符**（圆头 + 符干 + 符尾），不使用 `♪` 字符——本机 msyh 字体缺 U+266A，字符会渲染成问号（本轮实测踩到并修掉）。
- 歌词页时间轴空态同样用这套图标：64 px 图标 + 名称 + 「还没在播放」+ 打开播放器/放入 .lrc 的提示；切换来源后图标随之变化。
- key → 名称：`player_icons::label`，与 `halo-players::registry::PLAYER_OPTIONS` 的 eight 项文案一致。

## 4. 证据

- 布局：`docs/ui/overview-new/overview-{1040,1100,1280,1440}.png`（QQ 音乐真机播放「松花」，1040 为最小窗口，物理 1300×850 @125%，其余 1375×875 / 1600×1025 / 1800×1125）。逐张目检：无横向裁切、无滚动条、三卡底边都在窗口内。
- 设备卡按钮/同步区在状态行下方再空 20 px（用户指定），`reserve` 同步加 20，1040 下底部仍不越卡；最新截图见 qq-playing/overview-{1040,1100}.png。
- 真实图标（网易云，App Paths 命中）：`docs/ui/icon-demo/lyrics-netease-empty-1100.png`、`overview-netease-empty-1100.png`
- 默认样式（未安装酷狗）：`docs/ui/icon-demo/lyrics-kugou-default-1100.png`，图标位置是矢量音符而不是问号
- QQ 音乐正在播放时的概览与 75 行时间轴：`docs/ui/qq-playing/overview-1100.png`、`overview-1040.png`、`lyrics-1100.png`（见 F25）
- 门禁：`cargo test -p halo-app --offline` = 70 passed；`cargo clippy -p halo-app --all-targets --offline -- -D warnings` 干净；`cargo test -p halo-win` = 26 + 16 passed，clippy 干净

## 5. 偏离与遗留

1. 封面徽标只在「有网络封面」时叠加；QQ/网易云当前都不给封面 URL（F07 记录），真实出图路径没有端到端素材，徽标叠图只有代码路径与空态实测。
2. 1040×680 下封面压到 72–100 px，文字仍完整；再小的尺寸不在设计范围内（窗口下限就是 1040×680）。
3. 概览底部安全边距写死 16 px，没有读取系统 DPI；125% 与 100% 已实测，150%/4K 未验证。
4. 拖动窗口实时重排未逐帧验证：截图用 `SetWindowPos` 精确设置客户区后渲染，效果等价，但没有录屏证明拖动过程中的中间帧。
5. 均衡器是装饰性动画（播放时 1.1 s 呼吸），不接真实频谱数据。
6. 图标提取失败会缓存成 `Failed`、不重试（避免每帧探测受保护进程）；用户装好播放器后需重启应用才会出现图标。
