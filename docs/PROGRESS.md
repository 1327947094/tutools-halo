# PROGRESS

> 每完成一个功能由调度代理更新；状态：done / doing / pending / blocked / skipped。
> 最近更新：2026-11-17 21:55（屏幕页：无 resource_url 的场景（时钟/频谱）改走设备内置预设，卡片挂「内置」chip、可下发；新增 `--import-previews` 诊断命令；截图 docs/ui/screen-page.png） |

| 批次 | 编号 | 内容 | 状态 | 提交 | 备注 |
|---|---|---|---|---|---|
| P0 | — | git 基线 + 7 页截图 + UI 审计 + 方向 | done | 7b5bb69 | 截图 docs/ui/before-*.png |
| U1 | U1 | 设计系统/外壳/组件/概览 + 修 B2/B3/B4 | done | c235c15 | tokens/widgets/外壳/概览；B2/B3/B4 三条布局单测 |
| U2 | U2 | 音频/歌词/屏幕/灯光重排 | done | c235c15 | 四页用新组件重排；三档截图见 U4 |
| U3 | U3 | 设置/日志重排 + 状态规范 | done | c235c15 | 设置四组 44px 行 + 三档截图；日志筛选/跟随 |
| U4 | U4 | ds-design-audit 二轮 | done | bcd8c13 | 七项 26/35（before 14/35），禁用套路 0；21 张三档截图；修网格列宽溢出与日志中文豆腐块 |
| P1 | F00 | 自动连接身份兼容（B1） | done | a99f917 | 四分支回退链 + 回写；真机两轮取证；1040×680 下限 |
| P1 | F01 | 单实例 | done | e7e5e0c | 双进程唤醒 exit=0、进程数 1→1；非窗口模式不抢互斥量 |
| P1 | F02 | 开机自启 | done | e7e5e0c | HKCU Run 单值 Tutools-Halo；沙箱内写被拒，工作区外副本取证并清理（B-ENV-2） |
| P1 | F03 | 托盘/关闭到托盘 | done | e7e5e0c | 独立 Win32 线程 + Shell_NotifyIconW；closed→隐藏、托盘退出→只 Disconnect；菜单点击未自动化 |
| P1 | F04 | 字体注册与选择 | done | e7e5e0c | 自写 name 表解析 + HKLM 族查找 + FR_PRIVATE；halo-display 已写；缩放不应用 |
| P1 | F05 | 日志贯通 | done | e7e5e0c | facade→RollingFile 2MB×3+LogRing；--self-test 五行贯通 |
| P1 | F06 | 设置页补全 | done | 849180c | 启动/外观/诊断组补全；6 单测；卸载入口按安装器存在性显示 |
| P2 | F07 | 封面管线 | done | cdc083b | WinHTTP+EXIF+16项/12MB LRU；11-16 修订：GSMTC 缩略图直读，QQ 播放有封面 |
| P2 | F08 | 手选 LRC/目录 | done | 60ff41e | GetOpenFileNameW 原生对话框 + manual 优先级最高；父目录去重入 settings；9 单测 |
| P2 | F09 | GB18030 | done | 88d9405 | CP54936 解码；UTF-8 优先保留原版歧义（「女鞋」字节合法 UTF-8），9 单测 |
| P3 | F10 | 场景索引 | done | 88d9405 | 189 场景/41312/官方 603；13 单测；资产在 crates/halo-app/assets/ |
| P3 | F11 | 场景网格 | done | 978562e | 3 列自适应、分类+搜索、预览缓存；选中态暂存 memory（F12 接入） |
| P3 | F12 | CM_ED03 下发接线 | done | 9e5e0a0 | ApplyScene + 四守卫 + 行内二次确认；协议无槽位（保留号/8MiB 上限代替）；真机下发未执行 |
| P3 | F13 | 场景资源导入 | done | 978562e | 本地目录约定 + 189 场景校验；不改索引不联网；8 单测 |
| P4 | F14 | netease（真机） | done | 2b55a2d | GSMTC-AUMID 降级与文案分离；原生内存读取受环境限制未验证（B-ENV-1） |
| P4 | F15 | qqmusic（真机） | done | 2b55a2d | 真机取证：女鞋 (Live)/黄子弘凡/24.8s；本地 QRC 接入见 F25 |
| P4 | F16 | kuwo | done | 2b55a2d | fixture 8 测；真机未验证（本机未安装） |
| P4 | F17 | kugou | done | 2b55a2d | fixture 6 测；真机未验证；未移植 UIA/快时间轴 |
| P4 | F18 | soda | done | 2b55a2d | fixture 9 测；真机未验证；LMDB B 树遍历未接 |
| P5 | F19 | assets/版本/distribution | done | 96a9e31 | distribution.json(自更新/上报 false) + ico/256png + check-packaging.ps1=ok 0.1.0 |
| P5 | F20 | Inno Setup 脚本 | done | 96a9e31 | installer/tutools-halo.iss 74 行（未编译）+ check-installer.ps1；无 iscc |
| P6 | F21 | 全量验收 | done | 766a3f2 | 423 passed/8 ignored（补修后）；clippy 绿；release 七页三档 smoke；真机只读自检音量 0；打包/安装器静态校验过 |
| P6 | F22 | FINAL_SUMMARY | done | 766a3f2 | docs/FINAL_SUMMARY.md：22 篇步骤文档索引、偏差、B-ENV-1/2/3 待办 |
| P7 | F23 | 播放器图标提取 | done | 61a71fd | halo-win 672 行 + 7 单测；真机 QQ/网易云 256×256；UI 接线完成 |
| P7 | F24 | 概览「控制中心」重做 | done | 61a71fd | 三卡自适应 + 无滚动 + 图标空态；1040/1100/1280/1440 截图 |
| P7 | F25 | QQ 本地 QRC 歌词 | done | b61948d | 11B 魔数 + 128B 循环 XOR；首部元数据过滤已于 2026-11-16 取消（与原版一致，松花 98 行全保留）；真机 1100 截图 |
| P8 | F26 | 托盘退出/暂停回时钟/进度跟随 | done | 8b519e6 | quit_requested 绕过 close_to_tray；暂停 2s 发 LeaveLyricMode；seek 后拖>750ms/前拖≥1s 采信上报；451 passed/16 ignored |
| P9 | F27 | 音量/音效写入延迟 | done | b3db195 | 界面改乐观写入不等待回读；工作线程合并连续 SetVolume 只写最后值；真机单写 633ms、回读 275ms；453 passed/16 ignored |
| P10 | F28 | 隐藏托盘退出 / 原生文字回时钟 | done | 99ca110 | 托盘唤醒先原生 ShowWindow；LeaveLyricMode 改 restore_lyric_display（文字+场景+时钟）；隐藏退出/Toggle 真机脚本过；454 passed/16 ignored；QQ 暂停界面待用户复测 |
| P11 | F29 | 歌词下发延迟 | done | c9d930d | 按批写帧 + 30ms 排空一次；IO 读按请求超时；tick 250→50；真机单次 0.9s→约 0.04s；454 passed/16 ignored；QQ UI 端到端待复测 |
| P12 | F30 | 长歌词分页 | done | 25f1d2e | 真机探针：A106 文字缓冲 48 字节，超长整屏黑；一页 32 半列、按行时长均分（1.2–3.5 s，上限见 4687df6）、翻到最后一页停住不循环；468 passed/16 ignored；真实播放待复测 |
| P12 | F32 | 读本机 TempoHub 预览 | done | (本条) | 原版按钮语义：选 TempoHub 安装/缓存目录 → 后台读缓存；halo-core 新增 tempohub（JSONL 记录表 + pickle FRAME/BINBYTES 解包 + sha256 校验）；内置 A160 索引；本机实测 102/189，与原版逐项一致；截断/缺资源行为见 F32 文档 |
| P12 | F31 | 歌词通道时序 + 网易云歌词 + 颜色撤控件 | done | bfba668/3f5105e/(本轮) | lane 改为 enable→layout→文本（原版顺序）；原生补滚动方向帧；QRC 未命中每 1.5 s 重查 8 次；网易云歌词走公开 API（后台线程、重试 ×8）；原生通道统一 32 半列（滚动同样只装 48 字节）；文字颜色控件撤掉（三种模式实测不变色）；docs/steps/F31-netease-lyrics.md | lane 改为 enable→layout→文本（原版顺序）；原生滚动补 build_custom_scroll_report；QRC 缓存未命中每 1.5 s 重查 8 次；469 passed/16 ignored；release 23:28 已重编，待用户复测 |
