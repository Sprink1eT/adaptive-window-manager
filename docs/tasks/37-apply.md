# 任务 37：`wm.arrange.apply` 批量应用、回读校验与整组撤销

- **分支：** `feat/37-apply`　**依赖：** #15
- **允许修改：** `src/wm/arrange/apply.py`、`tests/test_arrange_apply.py`；只读使用 `wm.winapi`

## 目标

把 `apply_plan(candidate, request, backend=..., re_solver=..., max_rounds=2)` 从空实现做完整。保持现有签名与 `ApplyResult` 字段。

## 行为

1. 先把所有受影响窗口一次性压入 `UndoStack`（整组一次撤销）；`unplaced` 的窗口不动。
2. 最大化窗口先还原；先缩小后放大，避免短暂重叠或越界。
3. 默认后端 `Win32Backend`：`BeginDeferWindowPos / DeferWindowPos / EndDeferWindowPos`（`SWP_NOZORDER | SWP_NOACTIVATE`），某窗口失败时单独 `winapi.set_window_rect`；矩形一律是可见边框、物理像素，沿用 `winapi.set_window_rect` 对阴影边的补偿。
4. 叠放格：同一矩形的多个窗口，最近使用的在上，不最小化。
5. **回读校验：** 等窗口稳定后读可见边框；与目标相差 >4 px 视为窗口有自己的最小尺寸，把实测尺寸写入请求里该窗口的 `min_size`，调用 `re_solver` 重解，最多 `max_rounds`（2）轮。
6. 移动被拒（`WindowAccessDenied`，提权窗口）：记入 `failed_hwnds`，把它当障碍物重解。
7. 任何异常都不得留下半成品：失败时整组撤销，`undo_group_id` 为 `None`。

## 测试（必须，用假 `WindowBackend`，Linux 可跑）

- [ ] 正常应用：全部到位，`rounds == 1`
- [ ] 某窗口有最小尺寸：触发重解，第 2 轮到位
- [ ] 提权窗口拒绝：进入 `failed_hwnds`，其余窗口仍应用，障碍物重解
- [ ] 先缩后放的顺序（记录假后端的调用顺序）
- [ ] 异常中途失败：整组还原
- [ ] 手动（设备）：对 4 个真实窗口应用并整组撤销一次；M12 ≥ 95%

## 验收

- [ ] 公共签名不变；ruff/mypy/pytest 通过
