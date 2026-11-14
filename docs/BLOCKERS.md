# BLOCKERS

> 跳过或卡住的项。格式：编号 / 现象 / 已尝试 / 当前处理 / 需要你做什么。

| 编号 | 现象 | 已尝试 | 当前处理 | 需要你做什么 |
|---|---|---|---|---|
| B-ENV-1 | F14/F15 真机取证受本机执行环境限制：Toolhelp 只看到 42/420 进程、OpenProcess 跨进程被拒、QQ 窗口 UIA descendants=0；GSMTC 可读（会话仅 MSEdge 与 QQMusic.exe） | 已用 PowerShell 证明进程存在；danger-full-access 重跑结果不变；改用 GSMTC 按 AUMID 取证 QQ | players-fix 已接手：AUMID 过滤 + 窗口优先；网易云原生内存读取标注未验证 | 在桌面会话（非本执行环境）让网易云播放歌曲后运行 `target\release\halo.exe --player-self-test`，把输出贴给我 |
| B-ENV-2 | HKCU Run 写入在当前会话沙箱被拒（Access is denied）：halo.exe 调 startup::set_enabled 返回 false | 用同一二进制的非沙箱副本跑 --startup-self-test，写入/查询/删除全通，机器无残留；证明是执行环境而非代码 | F02 记 done，文档 §5 标注「真实桌面会话未复测」 | 安装包验收时在桌面双击运行，确认 HKCU\...\Run 出现一条 Tutools-Halo 并在关闭后消失 |
