//! Gravação pelo microfone (cpal): contagem com clique na saída e captura na entrada.
//! Os cálculos de alinhamento e corte ficam em `recording.rs` (testados sem placa de som).

use crate::recording::{self, RecArgs, TAIL_SECS};
use anyhow::{Context, Result, anyhow, bail};
use appdj_engine::AudioData;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// (instante do 1º callback em s desde a referência, latência em s)
type FirstCallback = Arc<OnceLock<(f64, f64)>>;

/// Grava `args.bars` compassos depois da contagem. Bloqueia até terminar.
pub fn record(args: &RecArgs, bpm: f64, beats_per_bar: u32) -> Result<AudioData> {
    let host = cpal::default_host();
    let input = host.default_input_device().ok_or_else(|| anyhow!("nenhum microfone (dispositivo de entrada) encontrado"))?;
    let in_cfg = input.default_input_config().context("não consegui ler a configuração do microfone")?;
    let in_format = in_cfg.sample_format();
    let in_config: cpal::StreamConfig = in_cfg.into();
    let (in_sr, in_ch) = (in_config.sample_rate, in_config.channels);

    let spb = 60.0 / bpm;
    let count_in_secs = args.count_in_bars as f64 * beats_per_bar as f64 * spb;
    let take_secs = args.bars as f64 * beats_per_bar as f64 * spb;
    let total_secs = count_in_secs + take_secs + TAIL_SECS + 0.5;

    let t0 = Instant::now();
    let captured: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::with_capacity((total_secs * in_sr as f64 * in_ch as f64) as usize + 1)));
    let in_first: FirstCallback = Arc::default();
    let in_stream = match in_format {
        SampleFormat::F32 => input_stream::<f32>(&input, in_config, captured.clone(), in_first.clone(), t0),
        SampleFormat::I16 => input_stream::<i16>(&input, in_config, captured.clone(), in_first.clone(), t0),
        SampleFormat::I32 => input_stream::<i32>(&input, in_config, captured.clone(), in_first.clone(), t0),
        SampleFormat::U16 => input_stream::<u16>(&input, in_config, captured.clone(), in_first.clone(), t0),
        other => bail!("formato de microfone não suportado: {other}"),
    }?;
    in_stream.play().context("não consegui iniciar a gravação")?;
    // espera o microfone começar a entregar áudio (alguns drivers demoram)
    let waited = Instant::now();
    while in_first.get().is_none() {
        if waited.elapsed() > Duration::from_secs(3) {
            bail!("o microfone não entregou áudio em 3 s (permissão do sistema? dispositivo ocupado?)");
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    // clique na saída (se houver); sem saída, a contagem é só visual
    let out_first: FirstCallback = Arc::default();
    let out_stream = match click_stream(args, bpm, beats_per_bar, total_secs, out_first.clone(), t0) {
        Ok(s) => Some(s),
        Err(e) => {
            println!("(sem clique: {e:#}; siga a contagem na tela)");
            None
        }
    };
    let visual_start = t0.elapsed().as_secs_f64();
    let out_wait = Instant::now();
    if out_stream.is_some() {
        while out_first.get().is_none() && out_wait.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let (out_cb, out_latency) = out_first.get().copied().unwrap_or((visual_start, 0.0));

    // contagem visual, sincronizada com o clique que se ouve
    let start_heard = out_cb + out_latency;
    let beats_total = (args.count_in_bars + args.bars) * beats_per_bar;
    for b in 0..beats_total {
        let at = start_heard + b as f64 * spb;
        sleep_until(t0, at);
        let in_bar = b % beats_per_bar + 1;
        if b < args.count_in_bars * beats_per_bar {
            print!("{in_bar}… ");
        } else if b == args.count_in_bars * beats_per_bar {
            print!("\n● gravando: 1 ");
        } else if in_bar == 1 {
            print!("| 1 ");
        } else {
            print!("{in_bar} ");
        }
        let _ = std::io::stdout().flush();
    }
    sleep_until(t0, start_heard + count_in_secs + take_secs + TAIL_SECS + 0.1);
    println!("■");
    drop(out_stream);
    drop(in_stream);

    let (in_cb, in_latency) = in_first.get().copied().expect("verificado acima");
    let samples = std::mem::take(&mut *captured.lock().unwrap_or_else(|e| e.into_inner()));
    let downbeat = recording::downbeat_in_take(out_cb, out_latency, in_cb, in_latency, count_in_secs);
    Ok(recording::cut_take(&samples, in_ch, in_sr, downbeat, take_secs))
}

fn sleep_until(t0: Instant, secs: f64) {
    let now = t0.elapsed().as_secs_f64();
    if secs > now {
        std::thread::sleep(Duration::from_secs_f64(secs - now));
    }
}

fn input_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    out: Arc<Mutex<Vec<f32>>>,
    first: FirstCallback,
    t0: Instant,
) -> Result<cpal::Stream>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    device
        .build_input_stream(
            config,
            move |data: &[T], info: &cpal::InputCallbackInfo| {
                let ts = info.timestamp();
                let latency = ts.callback.checked_duration_since(ts.capture).unwrap_or_default().as_secs_f64();
                let _ = first.set((t0.elapsed().as_secs_f64(), latency));
                // o lock só disputa com a leitura final, depois de parar o stream
                if let Ok(mut v) = out.lock() {
                    v.extend(data.iter().map(|s| s.to_sample::<f32>()));
                }
            },
            |err| eprintln!("[microfone] {err}"),
            None,
        )
        .context("não consegui abrir o microfone")
}

fn click_stream(args: &RecArgs, bpm: f64, beats_per_bar: u32, total_secs: f64, first: FirstCallback, t0: Instant) -> Result<cpal::Stream> {
    let device = cpal::default_host().default_output_device().ok_or_else(|| anyhow!("nenhuma saída de áudio"))?;
    let config: cpal::StreamConfig = device.default_output_config().context("configuração da saída")?.into();
    let channels = config.channels as usize;
    let track = recording::click_track(config.sample_rate, bpm, beats_per_bar, args.count_in_bars, args.bars, args.metronome, total_secs);
    let pos = AtomicU64::new(0);
    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                let ts = info.timestamp();
                let latency = ts.playback.checked_duration_since(ts.callback).unwrap_or_default().as_secs_f64();
                let _ = first.set((t0.elapsed().as_secs_f64(), latency));
                let mut p = pos.load(Ordering::Relaxed) as usize;
                for frame in data.chunks_mut(channels) {
                    let v = track.get(p).copied().unwrap_or(0.0);
                    frame.fill(v);
                    p += 1;
                }
                pos.store(p as u64, Ordering::Relaxed);
            },
            |err| eprintln!("[áudio] {err}"),
            None,
        )
        .context("não consegui abrir a saída para o clique (o dispositivo aceita f32?)")?;
    stream.play().context("não consegui tocar o clique")?;
    Ok(stream)
}
