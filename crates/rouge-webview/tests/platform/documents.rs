pub(super) const ANNOUNCES: &str = "<script>parent.postMessage('loaded', '*')</script>";
pub(super) const ECHOES: &str = "<script>addEventListener('message', (event) => {\
                      if (!event.source) parent.postMessage('echo ' + event.data, '*');\
                      });parent.postMessage('ready', '*')</script>";
pub(super) const AWKWARD: &str = "she said \"</script>\" \\ and\nleft\u{2028}";

pub(super) fn echo() -> String {
    format!("echo {AWKWARD}")
}

pub(super) const SECRETIVE: &str = "<title>Secrets</title><script>window.secret = 'page';\
                                     addEventListener('load', () => setTimeout(() => parent.postMessage(\
                                     typeof window.__rougeScript + ' ' + \
                                     typeof window.webkit.messageHandlers.rougeScript, '*')))</script>";
pub(super) const NOTES: &str = "rouge.onmessage = (message) => rouge.post('heard ' + message);\
                                rouge.post('ready ' + document.title + ' ' + typeof window.secret);";

pub(super) fn assert_isolation(page_message: &str, script_messages: &[String]) {
    assert_eq!(
        page_message, "undefined undefined",
        "the page cannot reach the script bridge"
    );
    assert_eq!(
        script_messages,
        [
            "ready Secrets undefined".to_owned(),
            format!("heard {AWKWARD}")
        ]
    );
}
