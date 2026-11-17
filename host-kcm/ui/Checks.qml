// Opt-in render checks for the actual KCM page. No settings are applied.
import QtQuick
import QtQuick.Window

Item {
    id: check
    property var page: null
    property var authentication: null
    property var passwordDialog: null
    property int scene: 0
    property int failures: 0
    property var issues: []
    function audit(item, parentVisible, reference) {
        reference = reference || check.page
        const visible = parentVisible && item.visible !== false && item.opacity !== 0
        if (!visible) return
        if (item.text !== undefined && item.cursorPosition === undefined && item.truncated !== undefined && item.text.length) {
            const point = item.mapToItem(reference, 0, 0)
            if (item.truncated || item.contentWidth > item.width + 2 || item.contentHeight > item.height + 2
                || point.x < -2 || point.x + item.width > reference.width + 2) {
                ++check.failures
                check.issues.push({text:item.text, width:item.width, height:item.height, x:point.x, contentWidth:item.contentWidth, contentHeight:item.contentHeight})
                console.error("LOCALIZATION_OVERFLOW", item.text, item.width, item.height, item.contentWidth, item.contentHeight)
            }
        }
        const children = item.children || []
        for (let index = 0; index < children.length; ++index) audit(children[index], visible, reference)
    }
    readonly property string output: {
        const match = Qt.application.arguments.join(" ").match(/fnrdp-l10n-out=([^ ]+)/)
        return match ? match[1] : ""
    }
    Timer {
        interval: 500
        running: check.page !== null && !check.page.busy && check.output.length > 0
        onTriggered: {
            if (qsTranslate("FNRDPUnrelatedModule", "Remote Desktop") !== "Remote Desktop") {
                ++check.failures
                check.issues.push({contextLeak:true})
                console.error("LOCALIZATION_CONTEXT_LEAK")
            }
            check.page.width = 520
            check.page.height = 760
            check.authentication.currentIndex = check.scene
            render.restart()
        }
    }
    Timer {
        id: render
        interval: 300
        onTriggered: check.page.grabToImage(function(result) {
            check.audit(check.page, true)
            if (!result.saveToFile(check.output + "/host-settings-" + ["tls", "nla", "legacy"][check.scene] + ".png")) ++check.failures
            if (++check.scene < 3) {
                check.authentication.currentIndex = check.scene
                render.restart()
            } else {
                check.passwordDialog.open()
                dialogRender.restart()
            }
        })
    }
    Timer {
        id: dialogRender
        interval: 300
        onTriggered: check.passwordDialog.contentItem.parent.grabToImage(function(result) {
            check.audit(check.passwordDialog.contentItem.parent, true, check.passwordDialog.contentItem.parent)
            if (!result.saveToFile(check.output + "/host-settings-password.png")) ++check.failures
            check.passwordDialog.close()
            kcm.renderCheckIo({op:"write", path:check.output + "/host-layout.json", text:JSON.stringify({failures:check.failures, issues:check.issues}, null, 2)})
            kcm.finishRenderCheck(check.failures ? 9 : 0)
        })
    }
}
