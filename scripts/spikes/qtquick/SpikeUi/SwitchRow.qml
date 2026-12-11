import QtQuick
import QtQuick.Controls
import SpikeUi

// 开关行：直接用 Qt Quick Controls 的 Switch（样式由 QQuickStyle 决定，试用 FluentWinUI3）。
Item {
    id: root
    property string label: ""
    property alias checked: toggle.checked
    implicitHeight: 40

    Text {
        anchors.verticalCenter: parent.verticalCenter
        text: root.label
        color: Tokens.textPrimary
        font.pixelSize: Tokens.fontBody
        font.family: Tokens.fontFamily
    }
    Switch {
        id: toggle
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        Accessible.name: root.label
    }
}
