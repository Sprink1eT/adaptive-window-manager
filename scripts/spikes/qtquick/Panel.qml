import QtQuick
import QtQuick.Window
import SpikeUi

// 界面层样例一屏：无边框 + 透明清屏色，材质由 Python 侧的 DWM 调用提供。
Window {
    id: win
    width: 420
    height: 580
    visible: true
    title: "QtQuick Spike"
    color: "transparent"
    flags: Qt.Window | Qt.FramelessWindowHint

    // 与 Python 侧 SpikeBridge 的属性/槽对应（QObject 暴露给 QML）。
    property int segment: bridge.segment
    property bool springDemo: bridge.springDemo
    property int speed: 1
    readonly property var styles: ["关闭", "简洁网格", "制图拟物"]
    readonly property var speeds: ["快速", "适中", "华丽"]

    Rectangle {
        id: card
        anchors.fill: parent
        color: Tokens.glassTint
        radius: Tokens.windowRadius
        border.color: Tokens.hairline
        border.width: Tokens.hairlineWidth
        Accessible.role: Accessible.Pane
        Accessible.name: "设置面板"

        // 标题栏：拖动区 + 自绘按钮。startSystemMove 交给系统，拖动手感与原生窗口一致。
        Item {
            id: titleBar
            width: parent.width
            height: Tokens.titleBarHeight
            DragHandler {
                target: null
                onActiveChanged: if (active) win.startSystemMove()
            }
            Text {
                x: Tokens.pad
                anchors.verticalCenter: parent.verticalCenter
                text: "设置"
                color: Tokens.textSecondary
                font.pixelSize: Tokens.fontBody
                font.family: Tokens.fontFamily
            }
            Row {
                anchors.right: parent.right
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                spacing: 8
                TitleButton { glyph: "–"; label: "最小化"; onClicked: win.showMinimized() }
                TitleButton { glyph: "✕"; label: "关闭"; danger: true; onClicked: win.close() }
            }
        }

        // 界面层样例：设置页“排布动画”分区（文案参照 docs/tasks/60-motion-styles.md）
        Column {
            x: Tokens.pad
            y: Tokens.titleBarHeight
            width: parent.width - 2 * Tokens.pad
            spacing: 10

            Text {
                text: "排布动画"
                color: Tokens.textPrimary
                font.pixelSize: Tokens.fontTitle
                font.weight: Tokens.weightHero
                font.family: Tokens.fontFamily
                Accessible.role: Accessible.Heading
                Accessible.name: "排布动画"
            }
            Text {
                text: "执行排布时，在屏幕上播放的过渡动画。"
                color: Tokens.textSecondary
                font.pixelSize: Tokens.fontBody
                font.family: Tokens.fontFamily
            }
            Text {
                text: "动画风格"
                topPadding: 8
                color: Tokens.textTertiary
                font.pixelSize: Tokens.fontCaption
                font.family: Tokens.fontFamily
                font.letterSpacing: Tokens.captionSpacing
            }
            SegmentedControl {
                width: parent.width
                label: "动画风格"
                items: win.styles
                currentIndex: win.segment
                onActivated: (i) => bridge.setSegment(i)
            }
            Text {
                text: "速度"
                topPadding: 8
                color: Tokens.textTertiary
                font.pixelSize: Tokens.fontCaption
                font.family: Tokens.fontFamily
                font.letterSpacing: Tokens.captionSpacing
            }
            SegmentedControl {
                width: parent.width
                label: "速度"
                items: win.speeds
                currentIndex: win.speed
                onActivated: (i) => win.speed = i
            }
            SwitchRow { width: parent.width; label: "跟随系统动画开关"; checked: true }
            SwitchRow { width: parent.width; label: "性能不足时自动降档"; checked: true }
            SwitchRow { width: parent.width; label: "排布完成后显示提示" }
        }

        // Python 往返：按钮 → bridge.write(value) → Python 属性更新 → 数字回显。
        Rectangle {
            id: writeBtn
            x: Tokens.pad
            y: parent.height - Tokens.pad - Tokens.controlHeight
            width: 132
            height: Tokens.controlHeight
            radius: Tokens.controlRadius
            color: writeArea.pressed ? Tokens.controlFillPressed
                 : writeArea.containsMouse ? Tokens.controlFillHover : Tokens.controlFill
            border.color: Tokens.hairline
            border.width: Tokens.hairlineWidth
            Accessible.role: Accessible.Button
            Accessible.name: "写入 Python"
            Accessible.onPressAction: bridge.write(bridge.counter + 1)
            Text {
                anchors.centerIn: parent
                text: "写入 Python"
                color: Tokens.textPrimary
                font.pixelSize: Tokens.fontBody
                font.family: Tokens.fontFamily
            }
            MouseArea {
                id: writeArea
                anchors.fill: parent
                hoverEnabled: true
                onClicked: bridge.write(bridge.counter + 1)
            }
        }
        Text {
            anchors.left: writeBtn.right
            anchors.leftMargin: 12
            anchors.verticalCenter: writeBtn.verticalCenter
            text: "Python 计数 " + bridge.counter
            color: Tokens.textSecondary
            font.pixelSize: Tokens.fontBody
            font.family: Tokens.fontFamily
            Accessible.role: Accessible.StaticText
            Accessible.name: "Python 计数 " + bridge.counter
        }

        // 持续弹簧场景：仅测量脚本打开 springDemo 时才存在动画，平时不占渲染循环。
        Rectangle {
            id: dot
            visible: win.springDemo
            y: writeBtn.y - 24
            width: 12
            height: 12
            radius: 6
            color: Tokens.textPrimary
            property bool atRight: false
            x: atRight ? card.width - Tokens.pad - width : Tokens.pad
            Behavior on x { SpringAnimation { spring: 4; damping: 0.05; epsilon: 0.1 } }
            Timer {
                interval: 700
                repeat: true
                running: win.springDemo
                onTriggered: dot.atRight = !dot.atRight
            }
        }
    }
}
