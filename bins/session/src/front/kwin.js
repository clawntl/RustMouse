// Tells Tidy3DMouse which window is in front, and its title. For KWin 5 and 6.
var shown = null;

function tell() {
    var pid = shown ? String(shown.pid) : "";
    var name = shown ? String(shown.resourceClass) : "";
    var title = shown ? String(shown.caption) : "";
    callDBus("OUR_NAME", "/front", "io.github.clawntl.Tidy3DMouse.Front", "Changed", pid, name, title);
}

function changed(window) {
    if (shown) {
        try {
            shown.captionChanged.disconnect(tell);
        } catch (e) {
            // It is closed.
        }
    }
    shown = window;
    if (shown) {
        shown.captionChanged.connect(tell);
    }
    tell();
}

if (workspace.windowActivated) {
    workspace.windowActivated.connect(changed);
    changed(workspace.activeWindow);
} else {
    workspace.clientActivated.connect(changed);
    changed(workspace.activeClient);
}
