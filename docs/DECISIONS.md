# DECISIONS

> 一行一个决策；新决策追加，不改旧行。

| 时间 | 决策 | 理由 | 影响 |
|---|---|---|---|
| 2026-11-15 03:52 | 在 new app/tutools-halo 建 git 基线（7b5bb69） | 无版本控制无法回滚/看 diff | 每功能一 commit |
| 2026-11-15 04:00 | UI 重设计方向采用 Night Console（近黑+琥珀+LED 光谱） | ds-design 禁用紫蓝渐变/玻璃拟态；主题是灯带，颜色应来自设备 | U1–U4 |
| 2026-11-15 04:00 | UI 重设计排在功能之前 | 用户明确要求；后续页面直接长在新组件上，避免二次重排 | 批次顺序 |
| 2026-11-15 04:00 | 截图脚本加 DPI 感知 | 之前截图被 Windows DPI 虚拟化裁切，误判 UI 溢出 | scripts/capture-window.ps1 |
| 2026-11-15 04:02 | netease/qqmusic 真机验收；kuwo/kugou/soda 只做 fixture | 本机只有前两者运行；不伪造未验证结论 | P4 验收口径 |
| 2026-11-15 04:02 | 场景资源用本地导入目录，不联网下载 | 项目已定案去掉分发域名与 service-config | F13 |
| 2026-11-15 04:03 | 托盘用 Win32 Shell_NotifyIcon 独立线程，不引 tray-icon | 避免与 eframe/winit 事件循环耦合；halo-win 已有 Shell feature | F03 |
| 2026-11-15 04:38 | 调度规则：lead 只做接口定义/任务拆分/集成复核/提交与台账，编码与验收交给子代理 | 用户明确要求「你是我的代理人，主要工作是分配任务」；多子代理并行必须按文件/crate 分区避免冲突 | U1–P6 |
| 2026-11-15 05:55 | distribution.json 写 self_update=false / install_reporting=false（原版为 true） | 红线：不做联网更新与上报；如实反映能力，避免装载后伪装可用 | F19；Store 分支仅校验返回不支持 |
| 2026-11-15 05:55 | GSMTC 降级按 AUMID 过滤会话，而不是 GetCurrentSession | 实测 GetCurrentSession 会拿到 MSEdge 的 B 站会话；按 AUMID 才能命中 QQMusic.exe/cloudmusic | F14/F15 降级路径；通用 windows 适配器仍用当前会话 |
| 2026-11-15 05:55 | 真机验收拆成「本环境可验证」与「需桌面会话」两档 | 执行环境限制跨进程序内存/UIA（见 BLOCKERS B-ENV-1），不伪造结论 | F14 网易云内存读取需用户在桌面跑 --player-self-test |
| 2026-11-15 05:55 | 图标与 distribution.json 放 crates/halo-app/assets/，打包时复制到 exe 同级 assets/ | 与场景索引资产同一位置；halo-app 尚无资源根函数，接线由 F06 负责 | F19/F20；窗口/托盘图标待 F03/F06 接线 |
