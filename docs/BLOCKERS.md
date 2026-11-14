# BLOCKERS

> 跳过或卡住的项。格式：编号 / 现象 / 已尝试 / 当前处理 / 需要你做什么。

| 编号 | 现象 | 已尝试 | 当前处理 | 需要你做什么 |
|---|---|---|---|---|
| B-ENV-1 | F14/F15 真机取证受本机执行环境限制：Toolhelp 只看到 42/420 进程、OpenProcess 跨进程被拒、QQ 窗口 UIA descendants=0；GSMTC 可读（会话仅 MSEdge 与 QQMusic.exe） | 已用 PowerShell 证明进程存在；danger-full-access 重跑结果不变；改用 GSMTC 按 AUMID 取证 QQ | players-fix 已接手：AUMID 过滤 + 窗口优先；网易云原生内存读取标注未验证 | 在桌面会话（非本执行环境）让网易云播放歌曲后运行 `target\release\halo.exe --player-self-test`，把输出贴给我 |
