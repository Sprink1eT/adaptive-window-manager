import QtQuick
import QtQuick.Window
import QtQuick.Particles
import SpikeUi

// 舞台层（Qt Quick 版）：全屏透明、置顶、鼠标穿透。所有元素由同一个时间 t 绑定驱动。
// 时间轴常量与 stage_common.py 保持一致。
Window {
    id: win
    flags: Qt.Tool | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint
         | Qt.WindowTransparentForInput | Qt.WindowDoesNotAcceptFocus | Qt.NoDropShadowWindowHint
    color: "transparent"
    visible: false

    property real t: 0
    property bool finished: false
    readonly property real animEnd: 6.0
    readonly property int cell: 80
    readonly property real tx: 80
    readonly property real ty: 80
    readonly property real tw: width / 3 - 120
    readonly property real th: height - 160

    function p(start, dur) { return Math.max(0, Math.min(1, (t - start) / dur)) }
    function easeOut(v) { return 1 - Math.pow(1 - v, 3) }
    function easeIn(v) { return v * v * v }

    function start() { clock.start() }
    NumberAnimation {
        id: clock
        target: win
        property: "t"
        from: 0
        to: win.animEnd
        duration: win.animEnd * 1000
        onFinished: win.finished = true
    }

    Item {
        anchors.fill: parent
        opacity: 1 - win.p(5.2, 0.8)

        Repeater {
            model: Math.ceil(win.width / win.cell) + 1
            Rectangle {
                x: index * win.cell
                width: 1
                height: win.height * win.easeOut(win.p(index * 0.6 / 33, 0.5))
                color: Tokens.stageGrid
            }
        }
        Repeater {
            model: Math.ceil(win.height / win.cell) + 1
            Rectangle {
                y: index * win.cell
                height: 1
                width: win.width * win.easeOut(win.p(index * 0.6 / 19, 0.5))
                color: Tokens.stageGrid
            }
        }

        // 丁字尺：从上边缘滑入对齐目标上沿，最后撤出
        Rectangle {
            width: win.width
            height: 28
            color: Tokens.stageRuler
            y: -40 + (win.ty - 28 + 40) * win.easeOut(win.p(0.6, 0.8))
               - (win.ty + 40) * win.easeIn(win.p(4.4, 0.8))
        }

        // 铅笔：上 → 右 → 下 → 左，逐边描出，带轻微抖动
        Rectangle { // 上
            x: win.tx; y: win.ty; height: 2; width: win.tw * win.p(1.4, 0.55)
            color: Tokens.stageInk; rotation: Math.sin(win.t * 37) * 0.12
        }
        Rectangle { // 右
            x: win.tx + win.tw - 2; y: win.ty; width: 2; height: win.th * win.p(1.95, 0.55)
            color: Tokens.stageInk; rotation: Math.sin(win.t * 41) * 0.12
        }
        Rectangle { // 下
            width: win.tw * win.p(2.5, 0.55); height: 2
            x: win.tx + win.tw - width; y: win.ty + win.th - 2
            color: Tokens.stageInk; rotation: Math.sin(win.t * 43) * 0.12
        }
        Rectangle { // 左
            width: 2; height: win.th * win.p(3.05, 0.55)
            x: win.tx; y: win.ty + win.th - height
            color: Tokens.stageInk; rotation: Math.sin(win.t * 47) * 0.12
        }

        // 窗口幻影落入框内
        Rectangle {
            x: win.tx; width: win.tw; height: win.th
            y: win.ty - 30 * (1 - win.easeOut(win.p(3.6, 0.5)))
            color: Tokens.stageGhost
            opacity: win.p(3.6, 0.5)
        }

        // 字符海：GPU 粒子 + 精灵图集
        ParticleSystem { id: ps; running: win.visible && !win.finished }
        Emitter {
            system: ps
            enabled: win.t > 1.0 && win.t < 1.6
            emitRate: particleCount / 0.6
            maximumEmitted: particleCount  // 否则按 emitRate×寿命预估，超过 16383 会被拒绝
            lifeSpan: 4200
            width: win.width
            height: win.height
            velocity: AngleDirection { angleVariation: 360; magnitude: 30; magnitudeVariation: 25 }
        }
        ImageParticle {
            system: ps
            entryEffect: ImageParticle.Fade
            sprites: Sprite {
                name: "glyph"
                source: glyphAtlas
                frameCount: 23
                frameWidth: 16
                frameHeight: 16
                frameDuration: 180        // 字符持续轮换，像字符海里闪烁的字
                frameDurationVariation: 120
                randomStart: true
            }
        }
    }
}
