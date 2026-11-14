# PROGRESS

> 每完成一个功能由调度代理更新；状态：done / doing / pending / blocked / skipped。
> 最近更新：2026-11-15 05:45（F14-F18 真机/fixture 完成待提交；U1 页面已可编译，等 ui-settings/b1）

| 批次 | 编号 | 内容 | 状态 | 提交 | 备注 |
|---|---|---|---|---|---|
| P0 | — | git 基线 + 7 页截图 + UI 审计 + 方向 | done | 7b5bb69 | 截图 docs/ui/before-*.png |
| U1 | U1 | 设计系统/外壳/组件/概览 + 修 B2/B3/B4 | doing | — | 组件/外壳/6 页已落地；settings 由 ui-settings 子代理重写，待编译与截图 |
| U2 | U2 | 音频/歌词/屏幕/灯光重排 | pending | — | |
| U3 | U3 | 设置/日志重排 + 状态规范 | pending | — | |
| U4 | U4 | ds-design-audit 二轮 | pending | — | |
| P1 | F00 | 自动连接身份兼容（B1） | doing | — | b1-window 子代理：前缀/序列号回退 + 回写 selection_id |
| P1 | F01 | 单实例 | pending | — | |
| P1 | F02 | 开机自启 | pending | — | |
| P1 | F03 | 托盘/关闭到托盘 | pending | — | |
| P1 | F04 | 字体注册与选择 | pending | — | |
| P1 | F05 | 日志贯通 | pending | — | |
| P1 | F06 | 设置页补全 | pending | — | |
| P2 | F07 | 封面管线 | pending | — | |
| P2 | F08 | 手选 LRC/目录 | pending | — | |
| P2 | F09 | GB18030 | done | 88d9405 | CP54936 解码；UTF-8 优先保留原版歧义（「女鞋」字节合法 UTF-8），9 单测 |
| P3 | F10 | 场景索引 | done | 88d9405 | 189 场景/41312/官方 603；13 单测；资产在 crates/halo-app/assets/ |
| P3 | F11 | 场景网格 | pending | — | |
| P3 | F12 | CM_ED03 下发接线 | pending | — | |
| P3 | F13 | 场景资源导入 | pending | — | |
| P4 | F14 | netease（真机） | done | 见下一次提交 | GSMTC-AUMID 降级与文案分离；原生内存读取受环境限制未验证（B-ENV-1） |
| P4 | F15 | qqmusic（真机） | done | 见下一次提交 | 真机取证：女鞋 (Live)/黄子弘凡/24.8s，来源 GSMTC-AUMID |
| P4 | F16 | kuwo | done | 见下一次提交 | fixture 8 测；真机未验证（本机未安装） |
| P4 | F17 | kugou | done | 见下一次提交 | fixture 6 测；真机未验证；未移植 UIA/快时间轴 |
| P4 | F18 | soda | done | 见下一次提交 | fixture 9 测；真机未验证；LMDB B 树遍历未接 |
| P5 | F19 | assets/版本/distribution | doing | — | packaging：distribution.json + 图标 + 版本一致脚本 |
| P5 | F20 | Inno Setup 脚本 | doing | — | packaging：无 iscc，脚本 + 静态校验 + 手工步骤 |
| P6 | F21 | 全量验收 | pending | — | |
| P6 | F22 | FINAL_SUMMARY | pending | — | |
