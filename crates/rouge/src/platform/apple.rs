use super::native::Handed;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_graphics::CGColor;
use objc2_foundation::{NSDictionary, NSNull, NSString, ns_string};
use objc2_quartz_core::{CAAction, CAMetalLayer, CATransaction, kCAGravityBottomLeft};
use rouge_render::{Color, Gpu, Handoff, Presenter, Presenting, TargetFrame};
use std::sync::mpsc::Sender;
use wgpu::hal::api::Metal;
use wgpu::{PollType, Surface};

pub(crate) struct TransactionPresenter {
    frames: Sender<Handed>,
    sync: bool,
    gutter: Option<Color>,
    transactional: bool,
    backdrop: Option<Color>,
}

impl TransactionPresenter {
    pub(crate) fn new(
        surface: &Surface<'static>,
        frames: Sender<Handed>,
        sync: bool,
        gutter: Option<Color>,
    ) -> Self {
        if let Some(layer) = metal_layer(surface) {
            let quiet = ProtocolObject::<dyn CAAction>::from_retained(NSNull::null());
            let keys = [
                ns_string!("bounds"),
                ns_string!("position"),
                ns_string!("contents"),
                ns_string!("backgroundColor"),
            ];
            let actions = NSDictionary::<NSString, _>::from_slices(&keys, &[&*quiet; 4]);
            layer.setActions(Some(&actions));
            #[allow(unsafe_code)]
            layer.setContentsGravity(unsafe { kCAGravityBottomLeft });
        }
        TransactionPresenter {
            frames,
            sync,
            gutter,
            transactional: false,
            backdrop: None,
        }
    }
}

impl Presenter for TransactionPresenter {
    fn acquiring(&mut self, surface: &Surface<'static>, frame: Presenting) {
        let transactional = self.sync && frame.geometry;
        let backdrop = Some(self.gutter.unwrap_or(frame.clear));
        if transactional == self.transactional && backdrop == self.backdrop {
            return;
        }
        let Some(layer) = metal_layer(surface) else {
            return;
        };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if transactional != self.transactional {
            layer.setPresentsWithTransaction(transactional);
        }
        if let Some(color) = backdrop.filter(|_| backdrop != self.backdrop) {
            let (red, green, blue) = (color.r.into(), color.g.into(), color.b.into());
            let color = CGColor::new_srgb(red, green, blue, color.a.into());
            layer.setBackgroundColor(Some(&color));
        }
        CATransaction::commit();
        (self.transactional, self.backdrop) = (transactional, backdrop);
    }

    fn present(&mut self, gpu: &Gpu, frame: TargetFrame, _presenting: Presenting) -> Handoff {
        if !self.transactional {
            frame.present(gpu);
            return Handoff::Shown;
        }
        let (size, gpu) = (frame.size(), gpu.clone());
        let apply = Box::new(move |in_transaction| apply(&gpu, frame, in_transaction));
        match self.frames.send((size, apply)) {
            Ok(()) => Handoff::Pending,
            Err(_) => Handoff::Shown,
        }
    }
}

#[allow(unsafe_code)]
fn metal_layer(surface: &Surface<'static>) -> Option<Retained<CAMetalLayer>> {
    let metal = unsafe { surface.as_hal::<Metal>() }?;
    let layer = metal.render_layer().lock().clone();
    Some(layer)
}

fn apply(gpu: &Gpu, frame: TargetFrame, in_transaction: bool) {
    let _ = gpu.device.poll(PollType::wait_indefinitely());
    if in_transaction {
        frame.present(gpu);
        return;
    }
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    frame.present(gpu);
    CATransaction::commit();
    CATransaction::flush();
}
