use super::*;

impl View {
    pub(super) fn controls(self, mut visit: impl FnMut(Kind, i32, &str, [i32; 4])) {
        use key_page as key;
        use Kind::*;
        let d = self.cut;
        let center = self.empty_center();
        visit(Label, BRAND, "适窗", [62, 18, 98, 44]);
        visit(Button, HOME, "智能适配", [10, 88, 152, 48]);
        visit(Button, APPS, "应用管理", [10, 140, 152, 48]);
        visit(Button, key::OPEN, "快捷键", [10, 192, 152, 48]);
        visit(Button, groups::PAGE, "窗口编组", [10, 244, 152, 48]);
        visit(Label, BADGE, "正在读取", [10, 414 - d, 152, 40]);
        visit(Button, TOGGLE, "暂停适配", [10, 456 - d, 152, 40]);
        visit(Button, TRAY, "收起到托盘", [10, 516 - d, 152, 40]);
        visit(Button, EXIT, "退出", [10, 560 - d, 152, 40]);

        // 三个页面共用页首基线、左对齐线，以及容纳两行回执的空间。
        let mut visit =
            |kind, id, label, [x, y, w, h]: [i32; 4]| visit(kind, id, label, [x + SIDE, y, w, h]);
        visit(Label, 1, "智能适配", [32, 20, 400, 40]);
        visit(Paragraph, STATUS, "正在读取应用列表…", [32, 64, 684, 42]);
        let headline = [32, 156 - d / 2, 336, 44];
        let intro = [32, 212 - d / 2, 324, 56];
        let action = [29, 280 - d / 2, 178, 48];
        visit(Label, HEADLINE, "自动调整新窗口", headline);
        visit(Paragraph, INTRO, "", intro);
        visit(Button, ALL, "开启智能适配…", action);
        visit(
            Button,
            EXCEPTIONS,
            "跳过或恢复…",
            [215, action[1], 142, action[3]],
        );
        visit(
            Paragraph,
            17,
            "把常用窗口编成一组，点窗边标签即可切换。",
            [32, 64, 684, 42],
        );
        visit(Paragraph, groups::STATUS_ID, groups::CLOSED, headline);
        visit(
            Paragraph,
            19,
            "暂停适配不影响编组。\r\n关闭编组或退出时会解散临时组。",
            intro,
        );
        visit(Button, groups::SWITCH, "开启编组", action);
        visit(Label, 20, "如何编组", [60, 432 - d, 280, 30]);
        visit(
            Paragraph,
            21,
            concat!(
                "切到第一个普通窗口，按 Ctrl + Alt + G 开始选窗。点击或用 Alt + Tab 加选。\r\n\r\n",
                "按 Enter 完成，按 Esc 取消。右键点击标签可移出窗口或解散编组。"
            ),
            [32, 476 - d, 684, 116],
        );

        visit(Label, COUNT, "", [120, 106, 144, 40]);
        visit(Button, ADD, "添加应用…", [575, 106, 144, 40]);
        visit(Label, 3, "单独授权", [32, 106, 80, 40]);
        visit(List, LIST, "", [32, 148, 684, 120 - d]);
        visit(
            Centered,
            EMPTY,
            "还没有添加应用",
            [136, center + 16, 476, 30],
        );
        visit(
            Centered,
            GUIDE,
            "为常用应用单独确认尺寸后，适窗会优先遵守这项设置。",
            [60, center + 48, 628, 24],
        );
        visit(Button, USE_TRIAL, "用这次试调…", [29, 272 - d, 144, 38]);
        visit(Label, SELECTED_APP, "", [184, 272 - d, 320, 38]);
        visit(Button, ITEM, "停用所选", [519, 272 - d, 108, 38]);
        visit(Button, REMOVE, "移除", [639, 272 - d, 80, 38]);
        visit(Label, TRIAL_HINT, "", [32, 310 - d, 684, 24]);

        visit(Check, LESS_RESIZE, "试调时少改宽高", [22, 344 - d, 304, 36]);
        visit(
            Check,
            CHECK_MINIMUM,
            "缩小前向应用核对尺寸下限",
            [370, 344 - d, 348, 36],
        );
        visit(
            Label,
            SCOPE,
            "这两项只影响试调与单独授权。都选时，试调可重算。其他应用缩小前始终核对。",
            [32, 382 - d, 684, 24],
        );

        visit(Label, 5, "最近自动开窗", [60, 432 - d, 120, 30]);
        visit(Label, RECENT_APP, "", [192, 432 - d, 524, 30]);
        visit(Label, RECENT_RESULT, "", [32, 466 - d, 684, 28]);
        visit(Paragraph, COMPARISON, "", [32, 498 - d, 684, 46]);
        visit(Paragraph, key::SUMMARY, "", [32, 560 - d, 684, 48]);

        visit(Label, 300, "快捷键", [32, 20, 260, 40]);
        visit(Button, key::BACK, "返回", [607, 20, 112, 40]);
        visit(
            Label,
            301,
            "选择一套预设，或直接编辑组合名称。保存后立即生效。",
            [32, 64, 684, 24],
        );
        visit(Label, 306, "选择预设", [32, 94, 260, 32]);
        visit(
            Button,
            key::NUMBERS,
            "数字行    Ctrl + Alt + 7 / 8 / 9",
            [29, 128, 340, 80 - d / 4],
        );
        visit(
            Button,
            key::LETTERS,
            "字母区    Ctrl + Alt + Shift + J / K / L",
            [379, 128, 340, 80 - d / 4],
        );
        visit(Label, 307, "自定义组合", [32, 232 - d / 4, 260, 32]);
        visit(
            Check,
            key::DISABLE,
            "停用试调当前窗快捷键",
            [328, 232 - d / 4, 378, 32],
        );
        for (i, id) in key::FIELDS.into_iter().enumerate() {
            let [_, y, _, h] = self.field(i as i32);
            visit(Label, 302 + i as i32, ACTIONS[i], [32, y, 150, h]);
            visit(Edit, id, "", self.edit(i as i32));
        }
        visit(
            Paragraph,
            305,
            concat!(
                "键入组合名称，如 Ctrl+Alt+7。至少用两个修饰键，数字取键盘上方一排。\r\n",
                "保存时检查全局占用。若与应用内快捷键或 AltGr 输入冲突，请换一套组合。"
            ),
            [32, 474 - d * 3 / 4, 684, 48],
        );
        visit(Paragraph, key::STATUS, "", [32, 558 - d * 3 / 4, 510, 42]);
        visit(
            Button,
            key::SAVE,
            "保存并启用",
            [553, 548 - d * 3 / 4, 166, 48],
        );
    }
}
