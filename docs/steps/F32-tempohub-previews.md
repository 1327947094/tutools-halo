# F32 — 读本机 TempoHub 预览（对齐原版「读取本机 TempoHub 预览」）

## 1. 需求

用户原话（m03700）：「改成和原版一样，你直接看原程序如何处理的。安装目录是由用户手动选择的」。

原版「像素屏」页的两颗按钮是：

- 「读取本机 TempoHub 预览」 → `_choose_scene_directory`（`qt_ui/main_window.py:2279`）
  1. 初始目录 = 已配置目录（`settings.appearance.scene_preview_directory`，`is_dir` 才用），否则用户主目录；
  2. `QFileDialog.getExistingDirectory(self, '选择 EDIFIER TempoHub 安装或缓存目录', initial)`；
  3. 用户取消就返回；否则 `_start_scene_import(Path(directory), explicit=True)`，后台线程读预览。
- 「清除预览缓存」 → `_reset_scene_directory`（同文件 :2374），只删解码缓存子目录。

我们这边之前只有「设置资源目录」（本地目录里自己放索引 + 资源），与用户要的行为不一致。

## 2. 做了什么

### 2.1 `halo-core/src/tempohub.rs`（新）

TempoHub 把下载过的东西存在缓存目录里，两份文件：

```text
<cache>/resources/resource_cache_record_file   每行一条 JSON：key / hash_key / length / bin_path
<cache>/resources/<hash_key>                   内容 = Python pickle(protocol 4) 包着原始字节
```

- `find_cache_root(selected)`：候选 `selected`、`selected/cache`、`selected/EDIFIER TempoHub/cache`
  （选的是 `resources` 时再加父目录），有效条件是 `<候选>/resources/resource_cache_record_file` 存在，
  对齐原版 `_tempo_cache_roots`；都不中且选的是 TempoHub 安装根（目录名 `EDIFIER TempoHub` 或旁边有 `EDIFIER TempoHub.exe`）时，再按原版 `_tempo_documents_roots` 去 `<文档>/EDIFIER TempoHub[/cache]` 找（含 OneDrive 重定向）。
- `read_records(cache_root)`：JSON Lines 解析，坏行跳过；`bin_path` 不存在时回退 `resources/<hash_key>`。
- `decode_cached_bytes(raw)`：pickle protocol 4 的 `BINBYTES`（`0x42`）、`BINBYTES8`（`0x8D`）、
  `SHORT_BINBYTES`（`0x43`），并支持 `FRAME`（`0x95` + u64 帧长）包在前面 —— 真机缓存实测就是
  `80 04 95 <u64> 42 <u32> <PNG…>` 这一种；不是 pickle 的文件原样返回。
- `import_previews(cache_root, index, out_dir)`：按索引 `preview_url` 找记录 → 解包 → **校验 sha256**
  → 写 `<out_dir>/<file_name>`；返回 `ImportReport { written, reused, missing, broken }`。
- `import_resources(cache_root, index, out_dir)`：同上，匹配 `resource_url`、校验 `resource_sha256`，
  写 `<out_dir>/<file_name>.bin`（索引里没有资源的场景直接跳过，不计缺失）。

### 2.2 索引与缓存位置

- 索引：内置资产 `crates/halo-app/assets/scene-preview-index-a160.json`（107 KB，189 条），
  `scene_library::BUNDLED_INDEX_JSON` + `bundled_index()` 在运行时解析；没有资源目录也能列出官方分类。
- 导入缓存：`<数据目录>/scene-preview-cache/v1/{previews,resources}`（对齐原版
  `app_data_dir()/scene-preview-cache/v1`）。
- `SceneLibrary` 改为多来源：`resource_dirs` / `preview_dirs` 两个候选列表，
  `load()`（本地目录）、`load_with_cache()`（本地目录 + 导入缓存）、`from_index()`（无资源目录，只用内置索引 + 缓存）。

### 2.3 UI（`crates/halo-app/src/ui/pages/screen.rs`）

- 场景卡右上角改成原版那两颗：主按钮「读取本机 TempoHub 预览」+ 次按钮「清除预览缓存」。
- 「读取本机 TempoHub 预览」走新的 `folder_picker::open_folder_dialog`（shell32 `SHBrowseForFolderW`，
  初始目录 = 当前资源目录，带 `BFFM_SETSELECTIONW` 定位），取消什么都不做。
- 导入成功后状态栏写一行：「已读取 102/189 个预览（新增 102，复用 0，缺 87）；场景资源 0 个。」
- 说明行文案对齐原版：「已读取 X / Y 个预览。缺少的预览请在 TempoHub 打开对应分类后重新读取。」
- 「本地资源目录」收成说明行下面的小链接（下划线 + 说明 tooltip），展开才是原来的目录输入框；
  不点开时页面与原版一致。

## 3. 证据（本机真机缓存，2026-11-17）

- TempoHub 安装目录 `D:\EDIFIER TempoHub`；缓存 `C:\Users\raozehui\Documents\EDIFIER TempoHub\cache`
  （记录表 35054 B / 119 条，`resources/` 里 119 个无扩展名文件）。
- 一次导入：`previews = { written: 102, reused: 0, missing: 87, broken: 0 }`，
  `resources = { written: 0, reused: 0, missing: 173, broken: 0 }`（这台机器的 `resource/pixel` 只有 `1_1.bin`）。
- 界面显示与**原版截图逐项一致**：`已读取 102 / 189`；时钟 11/11、游戏 19/19、工作 35/35、阅读 0/16、
  猫 17/18、狗 0/13、梗图 0/57、赛博 16/16、频谱 4/4。
- 截图：`docs/ui/screen-page.png`（有预览）、`docs/ui/screen-page-empty.png`（未读取）。

## 4. 边界

- 只读 TempoHub 缓存，不写入、不联网；摘要不符（`broken`）的条目不落地，界面照旧显示缺图。
- TempoHub 没下载过的分类（读书 / 狗 / 梗图）就是 0，这是缓存现状，不是解析问题。
- 资源（`.bin`）同样只从缓存里拿；缓存里没有的场景按钮显示「缺文件」，不能下发 —— 与原版「缺资源时不显示」的
  区别是：我们把「为什么不能点」写在了卡片上。
- 选目录对话框是 shell32 老式「浏览文件夹」，没有 `QFileDialog` 的新式边栏；功能等价。


## 5. 后续调整（2026-11-17 16:30 / 16:50 / 17:10）

- 卡底那条下发条整条删掉；「下发到设备」搬到卡顶说明行，排在「读取本机 TempoHub 预览」左边。
  二次确认就地完成：点一下按钮变红「确认写入」，旁边多出「取消」，再点才真正写设备。
- 网格只列「有预览或有本地资源」的场景；缺资源的卡片挂中性 chip「需下载」，
  索引里没有 resource_url 的挂红色 chip「无资源」。计数行是「显示 N / M 个场景」。
- 下发时本地没有资源就先下载（原版 download_scene_resource 的行为）：WinHTTP、8 MiB 上限、
  按 resource_sha256 校验，落到 <数据目录>/scene-preview-cache/v1/resources/<file_name>.bin，再照常下发。
- 诊断命令：--fetch-scene <file_name> 单独跑这条下载链路（不连设备），成功会打印缓存路径与字节数。
- 诊断命令：--import-previews <目录> 跑一遍「读取本机 TempoHub 预览」（同一套 `tempohub` 函数，
  只是不弹目录框、不连设备），把预览与资源导进 `<数据目录>/scene-preview-cache/v1`。
  截图、回归都靠它准备缓存；本机实测 `预览 新增 102 / 复用 0 / 缺 87 / 坏 0`。
- 索引里没有 resource_url 的场景（时钟 11 张、频谱 4 张）是设备内置画面：原版
  `_select_scene` 在这种情况下走 `controller.set_preset(category, resource_id)`，不带文件。
  我们也照做 —— `preset_for(entry)` 判定后发 `SelectPreset`，卡片 chip 显示「内置」，
  下发判定把它算作可下发（此前一律显示「无资源」并禁用，用户点「场景 01」时看着像坏了）。
  确认这一步仍然保留：选中卡片 → 卡顶「下发到设备」→「确认写入」，因为写设备有风险，原版是点卡片即发。

截图：docs/ui/screen-page.png（6 个场景可下发时）、docs/ui/screen-page-empty.png（一个都没读到预览时）。
