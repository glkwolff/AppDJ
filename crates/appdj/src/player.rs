//! Reprodução em tempo real. Uma thread renderiza à frente num ring buffer sem locks (rtrb);
//! o callback de áudio do cpal só copia amostras, então não aloca nem bloqueia.

use anyhow::{Context, Result, anyhow};
use appdj_core::Project;
use appdj_engine::{Renderer, SampleBank};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;

pub struct Player {
    sample_rate: u32,
    device: cpal::Device,
    config: cpal::StreamConfig,
    session: Option<Session>,
}

struct Session {
    _stream: cpal::Stream,
    stop: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    played: Arc<AtomicU64>,
    start_beat: f64,
    bpm: f64,
    worker: Option<JoinHandle<()>>,
}

impl Player {
    /// Abre o dispositivo de saída padrão. Falha em máquinas sem áudio (servidores, containers).
    pub fn new() -> Result<Player> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or_else(|| anyhow!("nenhum dispositivo de saída de áudio encontrado"))?;
        let supported = device.default_output_config().context("não consegui ler a configuração do dispositivo")?;
        let config: cpal::StreamConfig = supported.into();
        Ok(Player { sample_rate: config.sample_rate, device, config, session: None })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn is_playing(&self) -> bool {
        self.session.as_ref().is_some_and(|s| !s.finished.load(Ordering::Relaxed))
    }

    /// Posição atual em compassos (para mostrar ao usuário).
    pub fn position_beats(&self) -> Option<f64> {
        let s = self.session.as_ref()?;
        let secs = s.played.load(Ordering::Relaxed) as f64 / self.sample_rate as f64;
        Some(s.start_beat + secs * s.bpm / 60.0)
    }

    /// Toca o projeto a partir de `start_beat`. `end_beat = None` toca até o fim.
    pub fn play(&mut self, project: &Project, bank: &SampleBank, start_beat: f64, end_beat: Option<f64>) -> Result<()> {
        self.stop();
        let channels = self.config.channels as usize;
        let mut renderer = Renderer::new(project, bank);
        renderer.seek(start_beat);
        let end_sample = match end_beat {
            Some(b) => renderer.beats_to_samples(b),
            None => renderer.end_sample() + self.sample_rate as u64 * 2,
        };
        let start_sample = renderer.beats_to_samples(start_beat);
        let total = end_sample.saturating_sub(start_sample);

        // ~0,5 s de folga estéreo
        let (mut producer, mut consumer) = rtrb::RingBuffer::<f32>::new(self.sample_rate as usize);
        let stop = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let played = Arc::new(AtomicU64::new(0));
        let rendered_all = Arc::new(AtomicBool::new(false));

        let worker = {
            let stop = stop.clone();
            let rendered_all = rendered_all.clone();
            std::thread::Builder::new()
                .name("appdj-render".into())
                .spawn(move || {
                    const BLOCK: usize = 512;
                    let mut l = vec![0.0f32; BLOCK];
                    let mut r = vec![0.0f32; BLOCK];
                    let mut done: u64 = 0;
                    while !stop.load(Ordering::Relaxed) && done < total {
                        if producer.slots() < BLOCK * 2 {
                            std::thread::sleep(std::time::Duration::from_millis(3));
                            continue;
                        }
                        let n = BLOCK.min((total - done) as usize);
                        renderer.render(&mut l[..n], &mut r[..n]);
                        for i in 0..n {
                            // slots já verificados
                            let _ = producer.push(l[i]);
                            let _ = producer.push(r[i]);
                        }
                        done += n as u64;
                    }
                    rendered_all.store(true, Ordering::Relaxed);
                })
                .context("não consegui criar a thread de render")?
        };

        let cb_played = played.clone();
        let cb_finished = finished.clone();
        let cb_rendered = rendered_all.clone();
        let stream = self
            .device
            .build_output_stream(
                self.config,
                move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    let mut frames = 0u64;
                    for frame in data.chunks_mut(channels) {
                        let (l, r) = match (consumer.pop(), consumer.pop()) {
                            (Ok(l), Ok(r)) => {
                                frames += 1;
                                (l, r)
                            }
                            _ => {
                                if cb_rendered.load(Ordering::Relaxed) {
                                    cb_finished.store(true, Ordering::Relaxed);
                                }
                                (0.0, 0.0)
                            }
                        };
                        match frame.len() {
                            1 => frame[0] = 0.5 * (l + r),
                            _ => {
                                frame[0] = l;
                                frame[1] = r;
                                for x in frame.iter_mut().skip(2) {
                                    *x = 0.0;
                                }
                            }
                        }
                    }
                    cb_played.fetch_add(frames, Ordering::Relaxed);
                },
                |err| eprintln!("[áudio] {err}"),
                None,
            )
            .context("não consegui abrir o stream de áudio (o dispositivo aceita f32?)")?;
        stream.play().context("não consegui iniciar a reprodução")?;
        self.session = Some(Session { _stream: stream, stop, finished, played, start_beat, bpm: project.bpm, worker: Some(worker) });
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut s) = self.session.take() {
            s.stop.store(true, Ordering::Relaxed);
            if let Some(w) = s.worker.take() {
                let _ = w.join();
            }
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}
