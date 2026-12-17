# #266 自动适配提示验收夹具

先在隔离的联合构建工作树记录本例、[#258 前端](https://github.com/Sprink1eT/adaptive-window-manager/pull/258)和 [#264 原生端](https://github.com/Sprink1eT/adaptive-window-manager/pull/264)的 SHA。合入两端后，从 `app/` 执行 `npm ci` 和 `npm run build`，再从 `app/src-tauri/` 执行 `cargo build --locked --example auto_fit_toast_check --features tauri/custom-protocol`。不启动开发服务器。编译与离线检查无需桌面。纯测试为 `cargo test --locked --test toast_receipt_rules`。

现场须另行明确开始并有人在场。每次只选一项，直接为构建出的示例传下面的单个参数。准备好记录环境、主屏 DPI 与缩放，避免其他程序或键鼠活动。夹具获取 `G:\Temp\awm-spike-measure.lock` 后才能启动。被占用按项目 `.wait` 流程排队。超过两分钟、提前退出或缺失证据均记失败或未验。确认自建窗和 WebView2 均已退出后再处理本轮遗留锁和 `%TEMP%/AdaptiveWM-auto-fit-toast-check-*` 下对应的隔离根。通过锁文件内的 owner、PID 与隔离目录末段核实归属，只处理经核实属于本轮的资源。默认只到控制台输出脱敏观察，禁止截图和注入输入。

| 显式参数 | 现场操作与证据 |
| --- | --- |
| `--start-single-card` | 先点击空白对照窗上部建立前台基线，然后等待提示。看到预期区域后在单卡正上方点按一次。仅同一自建对照窗在预期物理区域收到按下及抬起、前台保持、同一提示仍显示且物理矩形一致才有回执。 |
| `--start-undo` | 按上述步骤建立基线，等本场提示后按另行授权点真实的「撤销」按钮。核对同轮提示消费、撤销服务空闲且无失败、靶窗原矩形及 showCmd 恢复。动作授权与效果各自登记。实际按钮点按由现场操作者执行并记录，示例只观察其结果，不采集按钮输入。 |
| `--start-legacy` | 保留原三阶段诊断。它直接调用运行时验证绑定撤销和打开主窗路径。真实点击这些按钮另需现场的独立证据。 |

单卡两个场景分别记录结果。125% 和 150% 各需另行现场执行。双卡卡缝与退场腾空区、常驻失败与真实打开动作、首报迟到和唤醒、滚动限高、集成 #262 后的复测仍需现场安排。结果及未验项回填 [#258](https://github.com/Sprink1eT/adaptive-window-manager/pull/258)。本夹具在 #266 准备阶段只接受静态、编译及独立纯替身检查。

输入基线只比较系统最后输入时刻，不保存任何输入内容。触发与等待间隔轮询窗口身份和前台，采样间隙需要现场人员监督。仅各行指定的基线建立及点按时间允许操作。发现失焦、超时或异常立即停止并记录未验。
