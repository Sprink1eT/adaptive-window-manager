use super::*;

impl View {
    pub(super) fn controls(self, mut visit: impl FnMut(Kind, i32, &str, [i32; 4])) {
        use key_page as key;
        use Kind::*;
        let d = self.cut;
        let center = self.empty_center();
        visit(Label, BRAND, "适窗", [55, 12, 100, 44]);
        visit(Button, HOME, "智能适配", [10, 84, 152, 48]);
        visit(Button, APPS, "应用管理", [10, 135, 152, 48]);
        visit(Button, key::OPEN, "快捷键", [10, 186, 152, 48]);
        visit(Button, groups::PAGE, "窗口编组", [10, 237, 152, 48]);
        visit(Label, BADGE, "正在读取", [16, 422 - d, 140, 34]);
        visit(Button, TOGGLE, "暂停适配", [10, 463 - d, 152, 40]);
        visit(Button, TRAY, "收起到托盘", [10, 523 - d, 152, 40]);
        visit(Button, EXIT, "退出", [10, 566 - d, 152, 40]);

        let mut visit =
            |kind, id, label, [x, y, w, h]: [i32; 4]| visit(kind, id, label, [x + SIDE, y, w, h]);
        visit(Label, 1, "智能适配", [24, 14, 350, 40]);
        visit(Label, HEADLINE, "自动调整新窗口", [44, 346 - d, 444, 34]);
        visit(Paragraph, INTRO, "", [44, 383 - d, 450, 46]);
        visit(Button, ALL, "开启智能适配…", [508, 353 - d, 200, 54]);
        visit(Paragraph, STATUS, "正在读取应用列表…", [26, 56, 696, 38]);
        visit(
            Paragraph,
            17,
            "把常用的窗口临时编成一组，点击窗边的标签就能切换。",
            [26, 56, 696, 38],
        );
        visit(
            Label,
            groups::STATUS_ID,
            groups::CLOSED,
            [44, 346 - d, 454, 34],
        );
        visit(
            Paragraph,
            19,
            "本次运行有效。暂停适配不影响编组，关闭编组将解散临时组。",
            [44, 383 - d, 450, 46],
        );
        visit(Button, groups::SWITCH, "开启编组", [508, 353 - d, 200, 54]);
        visit(Label, 20, "如何编组", [68, 454 - d, 280, 30]);
        visit(Paragraph,21,"切到第一个普通窗口，按 Ctrl + Alt + G。点击或用 Alt + Tab 切换到其他窗口。\r\n按 Enter 完成，按 Esc 取消。右键点击标签可移出窗口或解散编组。",[40,487-d,668,62]);
        visit(Label, COUNT, "", [126, 104, 144, 40]);
        visit(Button, ADD, "添加应用…", [574, 104, 138, 40]);
        visit(Label, 3, "单独授权", [40, 104, 76, 40]);
        visit(List, LIST, "", [36, 150, 676, 120 - d]);
        visit(
            Centered,
            EMPTY,
            "还没有添加应用",
            [136, center + 19, 476, 30],
        );
        visit(
            Centered,
            GUIDE,
            "为常用应用单独确认尺寸后，适窗会优先遵守这项设置。",
            [60, center + 49, 628, 24],
        );
        visit(Button, USE_TRIAL, "用这次试调…", [36, 277 - d, 144, 38]);
        visit(Label, SELECTED_APP, "", [192, 277 - d, 312, 38]);
        visit(Button, ITEM, "停用所选", [516, 277 - d, 108, 38]);
        visit(Button, REMOVE, "移除", [632, 277 - d, 80, 38]);
        visit(Label, TRIAL_HINT, "", [40, 316 - d, 668, 24]);
        visit(Check, LESS_RESIZE, "试调时少改宽高", [32, 366 - d, 264, 36]);
        visit(
            Check,
            CHECK_MINIMUM,
            "缩小前向应用核对尺寸下限",
            [322, 366 - d, 390, 36],
        );
        visit(
            Label,
            SCOPE,
            "仅影响本次试调与单独授权。两项都选时，试调可重算。智能适配其他应用时，缩小前始终核对。",
            [40, 403 - d, 668, 24],
        );
        visit(Label, 5, "最近自动开窗", [68, 454 - d, 110, 30]);
        visit(Label, RECENT_APP, "", [186, 454 - d, 522, 30]);
        visit(Label, RECENT_RESULT, "", [40, 484 - d, 668, 26]);
        visit(Paragraph, COMPARISON, "", [40, 511 - d, 668, 46]);
        visit(Paragraph, key::SUMMARY, "", [24, 573 - d, 502, 40]);

        visit(Label, 300, "快捷键", [24, 14, 260, 40]);
        visit(Button, key::BACK, "返回", [566, 14, 162, 40]);
        visit(
            Label,
            301,
            "选择一套预设，或直接编辑组合名称。保存后立即生效。",
            [26, 55, 696, 24],
        );
        visit(Label, 306, "选择预设", [40, 91, 260, 32]);
        visit(
            Button,
            key::NUMBERS,
            "数字行    Ctrl + Alt + 7 / 8 / 9",
            [36, 126, 332, 80 - d / 4],
        );
        visit(
            Button,
            key::LETTERS,
            "字母区    Ctrl + Alt + Shift + J / K / L",
            [380, 126, 332, 80 - d / 4],
        );
        visit(Label, 307, "自定义组合", [40, 242 - d / 4, 260, 32]);
        for (i, id) in key::FIELDS.into_iter().enumerate() {
            let [_, y, _, h] = self.field(i as i32);
            visit(Label, 302 + i as i32, ACTIONS[i], [44, y, 150, h]);
            visit(Edit, id, "", self.edit(i as i32));
        }
        visit(
            Paragraph,
            305,
            concat!(
                "键入组合名称，如 Ctrl+Alt+7。至少用两个修饰键，数字取键盘上方一排。\r\n",
                "保存时检查全局占用。若与应用内快捷键或 AltGr 输入冲突，请换一套组合。"
            ),
            [40, 488 - d * 3 / 4, 668, 46],
        );
        visit(Paragraph, key::STATUS, "", [24, 561 - d * 3 / 4, 524, 42]);
        visit(
            Button,
            key::SAVE,
            "保存并启用",
            [562, 556 - d * 3 / 4, 166, 44],
        );
    }
}
