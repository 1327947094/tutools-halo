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
