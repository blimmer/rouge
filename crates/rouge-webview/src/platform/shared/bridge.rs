fn content_source(script: &str, bridge: &str, setup: &str) -> String {
    let runtime = include_str!("bridge/content.js");
    format!(
        "(function (bridge) {{\n{runtime}\n{setup}\n(function (rouge) {{\n{script}\n}})(rouge);\n}})({bridge});\n"
    )
}

#[cfg(target_os = "android")]
pub(crate) fn android_source(script: &str) -> String {
    content_source(
        script,
        "window.rougeScript",
        "bridge.onmessage = function (event) { deliver(event.data); };",
    )
}

#[cfg(not(target_os = "android"))]
pub(crate) mod webkit {
    pub(crate) const PAGE_HANDLER: &str = "rouge";
    pub(crate) const PAGE_SOURCE: &str = include_str!("bridge/webkit-page.js");
    pub(crate) const SCRIPT_HANDLER: &str = "rougeScript";
    pub(crate) const SCRIPT_WORLD: &str = "rouge";
    pub(crate) const DELIVER_PAGE: &str =
        "window.dispatchEvent(new MessageEvent('message', { data: message }));";
    pub(crate) const DELIVER_SCRIPT: &str =
        "if (window.__rougeScript) window.__rougeScript.deliver(message);";

    pub(crate) fn content_source(script: &str) -> String {
        super::content_source(
            script,
            "window.webkit.messageHandlers.rougeScript",
            "window.__rougeScript = { deliver: deliver };",
        )
    }
}
