import QtQuick
import SpikeUi

// 胶囊分段控件：滑块用 SpringAnimation 跟随选中项（弹簧动画）。
Rectangle {
    id: root
    property var items: []
    property int currentIndex: 0
    property string label: "时间范围"
    signal activated(int index)

    implicitHeight: Tokens.controlHeight
    radius: height / 2
    color: Tokens.controlFill
    border.color: Tokens.hairline
    border.width: Tokens.hairlineWidth
    Accessible.role: Accessible.RadioButton
    Accessible.name: label

    readonly property real cellWidth: width / Math.max(1, items.length)

    Rectangle {
        id: thumb
        y: 2
        height: parent.height - 4
        width: root.cellWidth - 4
        radius: height / 2
        color: Tokens.segmentThumb
        x: root.currentIndex * root.cellWidth + 2
        // 只在位置变化时驱动弹簧；静止时动画自动结束，渲染循环随之停下。
        Behavior on x {
            SpringAnimation {
                spring: Tokens.springStiffness / 40
                damping: Tokens.springDamping
                epsilon: 0.25
            }
        }
    }

    Repeater {
        model: root.items
        delegate: Item {
            x: index * root.cellWidth
            width: root.cellWidth
            height: root.height
            Accessible.role: Accessible.Button
            Accessible.name: modelData
            Accessible.checked: index === root.currentIndex
            Accessible.onPressAction: root.activated(index)
            Text {
                anchors.centerIn: parent
                text: modelData
                font.pixelSize: Tokens.fontBody
                font.family: Tokens.fontFamily
                color: index === root.currentIndex ? Tokens.textPrimary : Tokens.textSecondary
            }
            MouseArea {
                anchors.fill: parent
                onClicked: root.activated(index)
            }
        }
    }
}
