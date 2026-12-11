import QtQuick
import SpikeUi

// 自绘标题栏按钮：圆角方形玻璃小按钮。
Rectangle {
    id: root
    property string glyph: ""
    property bool danger: false
    property string label: ""
    signal clicked

    width: 28
    height: 28
    radius: Tokens.controlRadius
    color: area.pressed ? Tokens.controlFillPressed
         : area.containsMouse ? (danger ? Tokens.dangerFill : Tokens.controlFillHover)
         : "transparent"
    Behavior on color { ColorAnimation { duration: Tokens.hoverMs } }

    Accessible.role: Accessible.Button
    Accessible.name: label
    Accessible.onPressAction: root.clicked()

    Text {
        anchors.centerIn: parent
        text: root.glyph
        color: Tokens.textPrimary
        font.pixelSize: Tokens.fontBody
        font.family: Tokens.fontFamily
    }
    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true
        onClicked: root.clicked()
    }
}
