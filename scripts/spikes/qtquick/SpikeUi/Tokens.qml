pragma Singleton
import QtQuick

// 设计令牌单例：其他 QML 只引用这里的名字，不写颜色/字号字面量。
// 将来对接 wm.ui.tokens 时，只需把这些属性改成由 Python 注入（setContextProperty / 单例类型）。
QtObject {
    // —— 灰阶（深色玻璃，alpha≈0.5，磨砂来自 DWM 材质）——
    readonly property color glassTint: Qt.rgba(0.07, 0.07, 0.09, 0.50)
    readonly property color hairline: Qt.rgba(1, 1, 1, 0.14)
    readonly property color textPrimary: Qt.rgba(1, 1, 1, 0.94)
    readonly property color textSecondary: Qt.rgba(1, 1, 1, 0.62)
    readonly property color textTertiary: Qt.rgba(1, 1, 1, 0.42)
    readonly property color controlFill: Qt.rgba(1, 1, 1, 0.07)
    readonly property color controlFillHover: Qt.rgba(1, 1, 1, 0.14)
    readonly property color controlFillPressed: Qt.rgba(1, 1, 1, 0.20)
    readonly property color segmentThumb: Qt.rgba(1, 1, 1, 0.16)
    readonly property color trackFill: Qt.rgba(1, 1, 1, 0.10)

    // —— 数据色：界面灰阶，只有数据带色 ——
    readonly property color dataGood: "#4cc38a"
    readonly property color dataWarn: "#f0b84a"
    readonly property color dataBad: "#ef6b6b"
    readonly property color dangerFill: Qt.rgba(0.94, 0.42, 0.42, 0.85)

    // —— 字号 / 字重 ——
    readonly property int fontHero: 56
    readonly property int fontTitle: 20
    readonly property int fontBody: 14
    readonly property int fontCaption: 11
    readonly property int weightHero: Font.DemiBold
    readonly property int weightBody: Font.Normal
    readonly property real captionSpacing: 1.6
    readonly property string fontFamily: "Segoe UI Variable"

    // —— 几何 ——
    readonly property int windowRadius: 12   // 与 DWM 圆角（Win11 约 8px）对齐前先取稍大值
    readonly property int cardRadius: 14
    readonly property int controlRadius: 8
    readonly property int hairlineWidth: 1
    readonly property int titleBarHeight: 40
    readonly property int pad: 20
    readonly property int controlHeight: 32
    readonly property int barHeight: 6

    // —— 舞台层（制图动画）：线稿灰阶，低透明 ——
    readonly property color stageGrid: Qt.rgba(1, 1, 1, 0.12)
    readonly property color stageRuler: Qt.rgba(1, 1, 1, 0.16)
    readonly property color stageInk: Qt.rgba(1, 1, 1, 0.92)
    readonly property color stageGhost: Qt.rgba(1, 1, 1, 0.09)

    // —— 动效 ——
    readonly property real springStiffness: 220
    readonly property real springDamping: 0.28
    readonly property int hoverMs: 120
}
