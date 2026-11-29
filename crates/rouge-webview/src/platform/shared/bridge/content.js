if (window !== window.top) return;

var rouge = {
    onmessage: null,
    post: function (message) {
        bridge.postMessage(String(message));
    }
};

function deliver(message) {
    if (typeof rouge.onmessage === 'function') rouge.onmessage(message);
}
