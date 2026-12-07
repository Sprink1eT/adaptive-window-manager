# 隐私与数据最小化说明

> 更新日期：2026-12-07 · 对应任务：57（隐私——阅后即焚与数据最小化）

**一句话原则：数据不上传，截图用完即删，本机只留“应用标识 + 几何数字”。**

---

## 1. 全量数据审计表

以下审计覆盖当前代码库中产生、读取、缓存或写入磁盘的全部数据项：

| 数据项 | 用途 | 存哪（内存/磁盘） | 保留多久 | 是否含个人信息 | 删除方式 |
| --- | --- | --- | --- | --- | --- |
| 窗口截图帧（探测 / 视频黑边 / 多窗口分类 / 叠放悬停预览） | 读取留白、判定重排稳定、提取布局签名、悬停缩略图 | 仅内存（NumPy 数组 / `QImage`，`StackCaptures` 最多缓存 2 秒） | 阅后即焚：单次使用完立即丢弃；WGC 会话空闲 60 秒或切换窗口即释放 | 可能短暂包含屏幕内容（仅在内存中，隐私应用直接跳过不截） | 自动释放内存，不落盘 |
| VLM 请求输入与输出（降采样图 + 进程名 → `WindowTraits`） | 规则未命中时识别窗口角色、形态、交互与栏数 | 仅内存；默认仅发往本机 `localhost:11434`（Ollama） | 单次推理结束后立即释放；本地推理不离开本机 | 仅含窗口画面（不含标题）；隐私应用在编码前即拦截 | 随推理结束释放；默认零外连 |
| VLM 缓存（`vlm_cache` 表） | 避免 7 天内重复对同一布局截图推理 | 内存或可选 SQLite（`app_id`、`layout_sig`、`WindowTraits`、时间戳） | 7 天（`VLM_CACHE_TTL_SECONDS = 604800`） | 否（不存窗口标题与截图） | 过期失效；关闭连接或删除对应库文件 |
| VLM 云端调用审计（`cloud_log`） | 记录显式开启云端兜底后的调用时间与图像 SHA-256 摘要 | 仅内存（`list[tuple[float, str]]`） | 进程生命周期内 | 否（仅时间戳与不可逆哈希，不含标题与像素） | 进程退出自动清空 |
| 窗口标题（`WindowInfo.title`） | 仅在内存中匹配预置站点规则（如 B 站视频页）与界面气泡回退显示 | 仅内存（快照字段） | 单次操作结束后丢弃；不写数据库、不写日志 | 可能含网页标题或文档名 | 不持久化，随快照释放；日志改用进程名/类名与短哈希 |
| 进程名与窗口类名（`process_name`、`class_name`、`app_id`） | 识别应用、匹配缓存与隐私名单 | 内存 + 磁盘（`profiles.db`、`learn.db`、`awm.log`） | 跟随对应缓存/日志保留期 | 仅软件名（不包含文档路径或用户账号） | 删缓存条目、清空学习数据或删日志文件 |
| 尺寸缓存（`profiles` 表） | 按应用与显示器参数在 100 ms 内恢复记住的尺寸 | 磁盘 SQLite（`%LOCALAPPDATA%\AdaptiveWM\profiles.db`） | 长期保留，直到用户手动修改或删除 | 否（`title_rule` 仅存预置站点 ID，不存原标题） | 配置库逐条删除 / 危险区一键清除 |
| 尺寸包络（`envelopes` 表） | 记录各应用在不同宽度档位的舒适高度范围，供多窗口排布使用 | 磁盘 SQLite（`%LOCALAPPDATA%\AdaptiveWM\profiles.db`） | 长期保留，直到清除 | 否（仅应用标识与像素数值） | 危险区“清除学习与缓存”或“清除全部数据” |
| 日常摆放样本（`observations` 表） | 记录用户手动摆放/微调的归一化矩形与代价特征 | 磁盘 SQLite（`%LOCALAPPDATA%\AdaptiveWM\learn.db`） | 受 `learning_retention_days` 控制（默认 90 天；支持 30 / 90 / 永久；上限 2000 条） | 否（只存 `app_hash` 16 位哈希与归一化坐标，不存标题/URL/截图） | 启动时及运行期间自动清理过期记录 / 偏好学习清除 / 危险区清除 |
| 排布选择历史（`choices` 表） | 重放拟合个性化排布代价权重 | 磁盘 SQLite（`%LOCALAPPDATA%\AdaptiveWM\learn.db`） | 受 `learning_retention_days` 控制（默认 90 天；上限 500 条） | 否（只存纯数字分项代价与 `gain`） | 启动时及运行期间自动清理过期记录 / 权重重置 / 危险区清除 |
| 场景记忆（`scenes` 表） | 记住同一组应用与分辨率下的历史摆放比例 | 磁盘 SQLite（`%LOCALAPPDATA%\AdaptiveWM\learn.db`） | 受 `learning_retention_days` 控制（默认 90 天） | 否（`key` 为 SHA-1 哈希，值为归一化矩形） | 启动时及运行期间自动清理过期记录 / 危险区清除 |
| 侧边停靠先验（`sides` 表） | 记录应用偏向左/中/右停靠的衰减计数 | 磁盘 SQLite（`%LOCALAPPDATA%\AdaptiveWM\learn.db`） | 受 `learning_retention_days` 控制（默认 90 天，每日半衰） | 否（只存 `app_id`、侧边枚举与数字计数） | 启动时及运行期间自动清理过期记录 / 危险区清除 |
| 权重与前台状态（`weights`、`focus_state` 表） | 保存拟合权重、近 30 分钟停留占比与切换关联对 | 磁盘 SQLite（`%LOCALAPPDATA%\AdaptiveWM\learn.db`） | 随学习数据清理：`choices` 清空时重置权重，`focus_state` 超期清空 | 否（只存 `app_id` 与衰减数值） | 偏好学习清除 / 超期清理 / 危险区清除 |
| 问卷作答记录（`responses.jsonl`、`participant.txt`） | 仅在用户主动运行离线问卷工具时记录排序偏好用于调参 | 磁盘（`%LOCALAPPDATA%\AdaptiveWM\survey\`） | 仅用户手动参与时生成，长期保留供本地导入 | 否（`participant_id` 为随机 UUID，身份为自选职业标签） | 手动删除 `survey` 目录或危险区清除全部数据 |
| 用户设置（`settings.json`） | 保存快捷键、探测风格、保留期、调试截图开关与隐私名单 | 磁盘 JSON（`%LOCALAPPDATA%\AdaptiveWM\settings.json`） | 直到用户修改或恢复默认 | 否 | 设置页修改 / 危险区“恢复默认设置” |
| 运行日志（`awm.log`） | 排查 100 ms 恢复耗时、热键注册与异常 | 磁盘（`%LOCALAPPDATA%\AdaptiveWM\awm.log`） | 本地追加保存，可随时手动删除 | 否（日志辅助函数禁止写入 `win.title`，仅输出进程名/类名与短哈希） | 打开数据目录删除或危险区清除全部数据 |
| 卡死看门狗日志（`awm-hang.log`） | 主线程卡死超过 8 秒时记录 Python 线程调用栈 | 磁盘（`%LOCALAPPDATA%\AdaptiveWM\awm-hang.log`） | 仅发生卡死时写入，可随时删除 | 否（仅代码调用栈，不含窗口内容） | 删除文件或危险区清除全部数据 |
| 调试截图（`debug/*.png`） | 开发者显式排查裁剪或抓图问题（默认关闭） | 磁盘（`%LOCALAPPDATA%\AdaptiveWM\debug\*.png`） | 满 24 小时后由下次检查自动清理（启动时、常驻期间每 15 分钟检查） | 可能包含窗口截图 | 24 小时自动清理，或手动清空 `debug` 目录 |
| 内存运行态（`UndoStack`、`ProbeHistory`、`SingleInstanceGuard`） | 提供 `Ctrl+Alt+Z` 撤销、状态页最近 50 条探测记录、防双开互斥量 | 仅内存 / 系统内核命名对象 | 进程退出立即释放 | 仅友好应用名与矩形数值 | 退出程序自动销毁 |

---

## 2. GDPR 六原则落地

1. **数据最小化（Data Minimisation）**：只采集完成窗口自适应和排布必需的进程名、类名与像素几何，不采集、不持久化窗口标题、网页 URL 或按键内容。
   - 代码落地：`wm.app._log_window_id` 绝不输出 `win.title`；`wm.learn` / `wm.observe.store` 仅存归一化矩形与 `app_hash`；`wm.vlm.VlmLabeler.label` 不向模型与缓存传递窗口标题。
2. **用途限定（Purpose Limitation）**：截图帧仅用于单次布局评分、黑边检测或本地分类，不用于模型训练、遥测或任何与当前窗口操作无关的用途。
   - 代码落地：探测、视频适配与排布流程均直接消费内存中的 `np.ndarray` 并立即释放，不调用 `save_debug_image`。
3. **存储限制（Storage Limitation）**：截图用完即焚、调试图片超过 24 小时自动清理、学习样本默认 90 天过期清除，避免数据无限期堆积。
   - 代码落地：`wm._capture_image.cleanup_debug_images(max_age_s=86400.0)` 在启动时和常驻期间每 15 分钟自动删超期调试 PNG；同一轮检查调用 `wm.learn.Learner.prune_expired`，按当前 `Settings.learning_retention_days`（`30` / `90` / `0`）清理过期学习记录；保留期成功变更时也会立即检查。未运行时不做后台清理，下次启动补做。
4. **透明（Transparency）**：在设置页用简明中文直接告知用户数据留存位置、保留期限与“只读数据清单”，不隐藏收集项。
   - 代码落地：`wm.privacy` 提供统一的用户文案常量与只读统计函数 `inspect_stored_data()`，统计各数据项的数量与磁盘字节数，且不暴露任何窗口标题或敏感内容。
5. **用户控制（User Control：查看 / 删除）**：用户可随时查看本机保存的数据清单、调整学习数据保留期（30 天 / 90 天 / 永久）、删除单条配置或一键清空学习与全部本地数据。
   - 代码落地：`ProfileStore.delete` 支持逐条删除；`Learner.clear_all` 与任务 59 危险区后端提供彻底删除路径；`Settings.learning_retention_days` 控制自动清理周期。
6. **默认安全（Privacy by Default）**：开箱即处于最保守配置——调试落盘默认关闭、云端 VLM 默认关闭、日常学习默认有 90 天过期上限、微信等隐私应用与无法确认进程名的窗口一律禁止截图和上云。
   - 代码落地：`Settings.debug_capture_enabled = False`、`Settings.vlm_enabled = False`、`Settings.vlm_allow_cloud = False`、`Settings.learning_retention_days = 90`、`Settings.allows_window_capture` 与 `VlmLabeler.label` 前置隐私闸门。
