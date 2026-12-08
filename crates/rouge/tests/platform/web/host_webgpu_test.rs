#![cfg(target_arch = "wasm32")]

mod support;

use js_sys::{Function, Object, Reflect, global};
use rouge::core::{Styled, div, window_handle};
use rouge::reactive::signal;
use rouge::{App, WindowOptions};
use support::{click, container, document, drawn, next_frame, until};
use wasm_bindgen::JsValue;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};
use web_sys::{Event, HtmlCanvasElement};

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen_test]
async fn an_out_of_memory_error_is_reported_without_stopping_the_app() -> Result<(), JsValue> {
    spy_on_webgpu()?;
    let document = document()?;
    let container = container(&document, "memory-host")?;
    mount("memory-host", "memory")?;
    let canvas = drawn(&document, &container, "memory").await?;
    script(
        "const error = new GPUOutOfMemoryError('simulated');
        const event = new GPUUncapturedErrorEvent('uncapturederror', { error });
        rougeLatest().device.dispatchEvent(event);",
    )?;
    click(&canvas)?;
    until("the click after the error", || {
        document.title() == "memory 1"
    })
    .await
}

#[wasm_bindgen_test]
async fn a_lost_device_is_replaced_for_every_canvas_once_the_page_is_visible() -> Result<(), JsValue>
{
    spy_on_webgpu()?;
    let document = document()?;
    let first = container(&document, "first-host")?;
    mount("first-host", "first")?;
    let first = drawn(&document, &first, "first").await?;
    let second = container(&document, "second-host")?;
    mount("second-host", "second")?;
    let second = drawn(&document, &second, "second").await?;
    let lost = latest()?;
    assert!(Object::is(&configured(&first)?, &lost));
    assert!(Object::is(&configured(&second)?, &lost));
    let requested = requests()?;
    script("Object.defineProperty(document, 'hidden', { configurable: true, get: () => true });")?;
    script(
        "const spied = rougeLatest();
        spied.lose({ reason: 'unknown', message: 'simulated' });
        spied.device.destroy();",
    )?;
    for _ in 0..20 {
        next_frame().await?;
    }
    assert_eq!(requests()?, requested);
    script("delete document.hidden;")?;
    document.dispatch_event(&Event::new("visibilitychange")?)?;
    until("one replacement device for both canvases", || {
        let replaced = |canvas: &HtmlCanvasElement| {
            let (device, latest) = (configured(canvas), latest());
            device.is_ok_and(|device| latest.is_ok_and(|latest| Object::is(&device, &latest)))
        };
        requests().is_ok_and(|count| count == requested + 1.0)
            && replaced(&first)
            && replaced(&second)
    })
    .await?;
    click(&second)?;
    until("the click after recovery", || {
        document.title() == "second 1"
    })
    .await
}

fn mount(canvas: &str, title: &'static str) -> Result<(), JsValue> {
    App::new()
        .window(
            WindowOptions::default().title(title).canvas(canvas),
            move || {
                let clicks = signal(0u32);
                div().size_full().on_click(move |_| {
                    clicks.update(|count| *count += 1);
                    window_handle().set_title(format!("{title} {}", clicks.get()));
                })
            },
        )
        .run()
        .map_err(|error| JsValue::from_str(&error.to_string()))
}

fn spy_on_webgpu() -> Result<(), JsValue> {
    script(
        "if (!globalThis.GPUAdapter) throw new Error('WebGPU is unavailable');
        if (globalThis.rougeDevices) return;
        globalThis.rougeDevices = [];
        globalThis.rougeRequests = 0;
        globalThis.rougeLatest = () => {
            const spied = globalThis.rougeDevices.at(-1);
            if (!spied) throw new Error('no WebGPU device was created');
            return spied;
        };
        const requestDevice = GPUAdapter.prototype.requestDevice;
        GPUAdapter.prototype.requestDevice = async function (descriptor) {
            globalThis.rougeRequests += 1;
            const device = await requestDevice.call(this, descriptor);
            let lose;
            const lost = new Promise((resolve) => { lose = resolve; });
            device.lost.then(lose);
            Object.defineProperty(device, 'lost', { value: lost });
            globalThis.rougeDevices.push({ device, lose });
            return device;
        };
        const configure = GPUCanvasContext.prototype.configure;
        GPUCanvasContext.prototype.configure = function (configuration) {
            this.canvas.rougeDevice = configuration.device;
            return configure.call(this, configuration);
        };",
    )
    .map(drop)
}

fn script(source: &str) -> Result<JsValue, JsValue> {
    Function::new_no_args(source).call0(&JsValue::NULL)
}

fn requests() -> Result<f64, JsValue> {
    Reflect::get(&global(), &"rougeRequests".into())?
        .as_f64()
        .ok_or_else(|| "no request count".into())
}

fn latest() -> Result<JsValue, JsValue> {
    script("return rougeLatest().device;")
}

fn configured(canvas: &HtmlCanvasElement) -> Result<JsValue, JsValue> {
    Reflect::get(canvas, &"rougeDevice".into())
}
