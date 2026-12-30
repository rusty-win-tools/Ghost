use super::super::{PULSE, Shot};
use anyhow::{Result, anyhow, bail};
use pulse_ui::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::{sync::mpsc, thread, time::Duration};

type Stamp = (u64, usize, u32);

struct Worker {
    requests: mpsc::Sender<(Stamp, Shot)>,
    results: mpsc::Receiver<(Stamp, ColorImage)>,
    pending: bool,
}

impl Worker {
    fn start(ctx: &Context) -> Result<Self> {
        let (requests, incoming) = mpsc::channel::<(Stamp, Shot)>();
        let (send, results) = mpsc::channel();
        let ctx = ctx.clone();
        thread::Builder::new()
            .name("Ghost preview".into())
            .spawn(move || {
                while let Ok((stamp, shot)) = incoming.recv() {
                    let pixels = shot.render(stamp.2, true);
                    let size = [pixels.width() as usize, pixels.height() as usize];
                    let image = ColorImage::from_rgba_premultiplied(size, pixels.data());
                    if send.send((stamp, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            requests,
            results,
            pending: false,
        })
    }
}

#[derive(Default)]
pub(super) struct Preview {
    worker: Option<Worker>,
    displayed: Option<(Stamp, TextureHandle)>,
    revision: u64,
}

impl Preview {
    pub(super) fn invalidate(&mut self) {
        self.revision += 1;
        self.displayed = None;
    }

    // At most one render in flight; slow machines skip intermediate frames
    // instead of queueing images. A changed attachment invalidates late results.
    pub(super) fn texture(
        &mut self,
        ctx: &Context,
        shot: Shot,
        local: u32,
    ) -> Result<Option<&TextureHandle>> {
        let frame = local.min(shot.timing.arrival() + PULSE);
        let wanted = (self.revision, shot.index, frame);
        if self.worker.is_none() {
            self.worker = Some(Worker::start(ctx)?);
        }
        let worker = self.worker.as_mut().unwrap();
        if worker.pending {
            match worker.results.try_recv() {
                Ok((stamp, image)) => {
                    worker.pending = false;
                    if stamp.0 == self.revision {
                        if let Some((previous, texture)) = &mut self.displayed {
                            texture.set(image, TextureOptions::LINEAR);
                            *previous = stamp;
                        } else {
                            self.displayed = Some((
                                stamp,
                                ctx.load_texture("Demo", image, TextureOptions::LINEAR),
                            ));
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    bail!("Preview stopped. Reopen Demo video.")
                }
            }
        }
        if !worker.pending
            && self
                .displayed
                .as_ref()
                .is_none_or(|(stamp, _)| *stamp != wanted)
        {
            worker
                .requests
                .send((wanted, shot))
                .map_err(|_| anyhow!("Preview stopped. Reopen Demo video."))?;
            worker.pending = true;
        }
        if worker.pending {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        Ok(self
            .displayed
            .as_ref()
            .filter(|(stamp, _)| stamp.1 == wanted.1)
            .map(|(_, texture)| texture))
    }
}
