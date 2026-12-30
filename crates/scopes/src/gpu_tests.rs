use crate::gpu::{GpuScopes, Sampling, ScopeSettings, ScopeTexture, SignalTexture};
use crate::{self as sc, Matrix, ParadeType, Params, ScopeKind, Signal, WaveformType};

/// The backends `WGPU_BACKEND` names, from its value as `std::env::var` reads it, or `None` when it
/// is not set. A value that is not Unicode, or that has a name wgpu does not know in its comma
/// list, is an error, so a typo does not skip the GPU scope tests.
fn selected_backends(var: Result<String, std::env::VarError>) -> Result<Option<wgpu::Backends>, String> {
    match var {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(v)) => Err(format!("WGPU_BACKEND is not Unicode: {v:?}")),
        Ok(s) => match s.split(',').find(|name| wgpu::Backends::from_comma_list(name).is_empty()) {
            Some(name) => Err(format!("WGPU_BACKEND names {name:?}, which is no backend wgpu knows: {s:?}")),
            None => Ok(Some(wgpu::Backends::from_comma_list(&s))),
        },
    }
}

/// [`selected_backends`] for this process's `WGPU_BACKEND`. A value it refuses fails the test.
fn selection() -> Option<wgpu::Backends> {
    match selected_backends(std::env::var("WGPU_BACKEND")) {
        Ok(b) => b,
        Err(e) => panic!("{e}"),
    }
}

/// The one wgpu instance of the test process for the selected backends other than OpenGL, made on
/// the first call. An instance per test loads and unloads every installed Vulkan driver, and on
/// Linux with Ubuntu's `mesa-vulkan-drivers` installed, instances made that way on parallel test
/// threads can crash the test binary with SIGSEGV while a lavapipe device is in use.
///
/// OpenGL is not in it: devices from one instance's OpenGL adapter share its EGL context, and
/// tests on parallel threads then fail with `BadAccess` when they make that context current.
/// [`device`] opens an OpenGL adapter from an instance of its own instead.
fn instance() -> wgpu::Instance {
    static SHARED: std::sync::OnceLock<wgpu::Instance> = std::sync::OnceLock::new();
    SHARED
        .get_or_init(|| {
            let backends = selection().unwrap_or(wgpu::Backends::all()).difference(wgpu::Backends::GL);
            wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() })
        })
        .clone()
}

/// A device from the shared instance or else from an OpenGL instance, or None (the test is then
/// skipped) when none opens. In each instance the adapter wgpu prefers is tried first, then every
/// other adapter. When `WGPU_BACKEND` is set, a backend it selects must open a device, and the test
/// fails instead of being skipped when none does.
fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let env = selection();
    let selected = env.unwrap_or(wgpu::Backends::all());
    let gl =
        || wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::GL, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let attempts: [(bool, &dyn Fn() -> wgpu::Instance); 2] =
        [(!selected.difference(wgpu::Backends::GL).is_empty(), &instance), (selected.contains(wgpu::Backends::GL), &gl)];
    let mut failures = Vec::new();
    for (_, make) in attempts.into_iter().filter(|(wanted, _)| *wanted) {
        let instance = make();
        // The adapter wgpu prefers first, then every adapter of the instance when it does not open.
        let preferred = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok();
        let rest = std::iter::once_with(|| pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()))).flatten();
        let mut any = false;
        for adapter in preferred.into_iter().chain(rest) {
            any = true;
            match pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) {
                Ok(d) => return Some(d),
                Err(e) => failures.push(format!("the graphics adapter {} did not open ({e})", adapter.get_info().name)),
            }
        }
        if !any {
            failures.push("no graphics adapter".to_owned());
        }
    }
    assert!(env.is_none(), "WGPU_BACKEND selects {selected:?}, and no device opened: {failures:?}");
    eprintln!("{}: the GPU scope test is skipped", failures.join(", "));
    None
}

#[test]
fn device_tests_share_one_wgpu_instance() {
    let first = instance();
    let again = std::thread::spawn(instance).join().unwrap();
    assert_eq!(first, again, "a call from another thread must return the same instance");
    assert_eq!(first, instance(), "a later call must return the same instance");
}

#[test]
fn a_backend_selection_that_names_no_backend_is_an_error() {
    assert_eq!(selected_backends(Err(std::env::VarError::NotPresent)), Ok(None));
    assert_eq!(selected_backends(Ok("vulkan".into())), Ok(Some(wgpu::Backends::VULKAN)));
    assert_eq!(selected_backends(Ok("vulkan,gl".into())), Ok(Some(wgpu::Backends::VULKAN | wgpu::Backends::GL)));
    assert_eq!(selected_backends(Ok("vulcan".into())), Err("WGPU_BACKEND names \"vulcan\", which is no backend wgpu knows: \"vulcan\"".into()));
    assert_eq!(
        selected_backends(Ok("vulkan,vulcan".into())),
        Err("WGPU_BACKEND names \"vulcan\", which is no backend wgpu knows: \"vulkan,vulcan\"".into())
    );
    assert_eq!(selected_backends(Ok(String::new())), Err("WGPU_BACKEND names \"\", which is no backend wgpu knows: \"\"".into()));
    let not_unicode = std::env::VarError::NotUnicode(std::ffi::OsString::new());
    assert!(selected_backends(Err(not_unicode)).is_err_and(|e| e.starts_with("WGPU_BACKEND is not Unicode")));
}

fn pixels(device: &wgpu::Device, queue: &wgpu::Queue, output: &ScopeTexture) -> Vec<u8> {
    let t = &output.texture;
    let (width, height) = (t.width(), t.height());
    let pitch = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scope test readback"),
        size: u64::from(pitch) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        t.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pitch), rows_per_image: None },
        },
        t.size(),
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).expect("GPU readback completed");
    buffer
        .slice(..)
        .get_mapped_range()
        .expect("scope pixels")
        .chunks_exact(pitch as usize)
        .flat_map(|row| row[..width as usize * 4].iter().copied())
        .collect()
}

const R: [f32; 3] = [1.0, 0.16, 0.16];
const G: [f32; 3] = [0.16, 1.0, 0.16];
const B: [f32; 3] = [0.3, 0.38, 1.0];

fn cpu_image(signal: &Signal, settings: ScopeSettings) -> Vec<u8> {
    let mapped;
    let signal = if settings.sdr_to_pq && !matches!(settings.kind, ScopeKind::VectorscopeYuv | ScopeKind::VectorscopeHls) {
        mapped = signal.map(|rgb| rgb.map(sc::sdr_to_pq));
        &mapped
    } else {
        signal
    };
    let p = &settings.params;
    let gain = settings.gain;
    match settings.kind {
        ScopeKind::VectorscopeYuv | ScopeKind::VectorscopeHls => {
            let v = if settings.kind == ScopeKind::VectorscopeYuv { sc::vectorscope_yuv(signal, p) } else { sc::vectorscope_hls(signal, p) };
            sc::paint::vectorscope(&v, [0.85; 3], gain, true).2
        }
        ScopeKind::Histogram => {
            let h = sc::histogram(signal, p);
            let max = h.r.iter().chain(&h.g).chain(&h.b).copied().max().unwrap().max(1) as f32;
            let mut out = Vec::new();
            for row in (0..256).rev() {
                for x in 0..256 {
                    let mut rgb = [0f32; 3];
                    for (count, color) in [(h.r[row], R), (h.g[row], G), (h.b[row], B)] {
                        if x < ((count as f32 / max).sqrt() * 256.).round() as usize {
                            for k in 0..3 {
                                rgb[k] += color[k];
                            }
                        }
                    }
                    let rgb = rgb.map(|c| ((c * 0.75 * gain).min(1.) * 255.) as u8);
                    out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], *rgb.iter().max().unwrap()]);
                }
            }
            out
        }
        ScopeKind::Waveform | ScopeKind::Parade => {
            let w = if settings.kind == ScopeKind::Waveform { sc::waveform(signal, p.waveform, p) } else { sc::parade(signal, p.parade, p) };
            let reference = sc::paint::waveform_reference(w.per_column);
            let layers: Vec<_> = w
                .traces
                .iter()
                .map(|g| {
                    let color = match g.name {
                        "R" => R,
                        "G" => G,
                        "B" | "Cb" | "C" => B,
                        "Cr" => [1., 0.45, 0.45],
                        "Y" if settings.kind == ScopeKind::Waveform && p.waveform != WaveformType::Luma => [0.55, 1., 0.7],
                        _ => [0.85; 3],
                    };
                    (g, color)
                })
                .collect();
            if settings.kind == ScopeKind::Waveform {
                return sc::paint::grids(&layers, reference, gain).2;
            }
            let gap = (signal.w / 24).max(2);
            let width = signal.w * layers.len() + gap * (layers.len() - 1);
            let mut out = vec![0; width * p.rows * 4];
            for (i, layer) in layers.iter().enumerate() {
                let (_, _, image) = sc::paint::grids(std::slice::from_ref(layer), reference, gain);
                for (row, src) in image.chunks_exact(signal.w * 4).enumerate() {
                    let offset = (row * width + i * (signal.w + gap)) * 4;
                    out[offset..offset + src.len()].copy_from_slice(src);
                }
            }
            out
        }
    }
}

fn assert_matches_cpu(actual: &[u8], signal: &Signal, settings: ScopeSettings) {
    let expected = cpu_image(signal, settings);
    assert_eq!(actual.len(), expected.len(), "{settings:?}");
    let worst = actual.iter().zip(&expected).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(worst <= 1, "{settings:?}, maximum channel difference {worst}");
}

#[test]
fn live_scope_textures_match_the_cpu_traces_when_frames_and_settings_change() {
    let Some((device, queue)) = device() else {
        return;
    };
    let mut stage = GpuScopes::new(&device).expect("compute capable adapter");
    let mut upload = SignalTexture::default();
    let mut output = None;
    // Unequal dimensions, mixed levels, and out-of-range code values exercise orientation,
    // unclamped traces, histogram bar lengths, HDR mapping and clearing the previous frame.
    let colors = [[0.17, 0.71, 0.24], [0.04, 0.12, 0.81], [1.08, 0.58, 0.02], [-0.07, 0.34, 0.64]];
    for shifted in [false, true] {
        let signal = Signal::from_fn(49, 17, |x, y| colors[((x / 6) + y / 5 + usize::from(shifted)) % 4]);
        let view =
            if shifted { upload.upload_rgb(&device, &queue, signal.w, signal.h, &signal.rgb) } else { upload.upload(&device, &queue, &signal) }
                .unwrap();
        let params =
            Params { matrix: if shifted { Matrix::Bt601 } else { Matrix::Bt709 }, clamp: !shifted, rows: 96, vector_size: 129, ..Params::default() };
        let settings =
            ScopeSettings { kind: ScopeKind::Waveform, params, gain: if shifted { 0.55 } else { 1.0 }, sdr_to_pq: shifted, sampling: Sampling::AsIs };
        let cases = WaveformType::ALL
            .map(|waveform| ScopeSettings { params: Params { waveform, ..params }, ..settings })
            .into_iter()
            .chain(ParadeType::ALL.map(|parade| ScopeSettings { kind: ScopeKind::Parade, params: Params { parade, ..params }, ..settings }))
            .chain([ScopeKind::Histogram, ScopeKind::VectorscopeYuv, ScopeKind::VectorscopeHls].map(|kind| ScopeSettings { kind, ..settings }));
        for s in cases {
            assert!(stage.render(&device, &queue, view, (49, 17), s, &mut output));
            assert_matches_cpu(&pixels(&device, &queue, output.as_ref().unwrap()), &signal, s);
        }
    }
}

#[test]
fn scope_traces_match_for_float_values_outside_the_sdr_range() {
    let Some((device, queue)) = device() else {
        return;
    };
    let mut stage = GpuScopes::new(&device).expect("compute capable adapter");
    let mut upload = SignalTexture::default();
    let mut output = None;
    // Include valid extended-range levels, levels outside the plot, and invalid individual
    // channels beside valid siblings. Leaving PQ off reaches the unclamped SDR bins.
    let samples = [[-0.08, 0.54, 1.07], [-0.26, 0.21, 1.24], [f32::NAN, 0.53, 0.53], [f32::INFINITY, 0.28, f32::NEG_INFINITY], [0.19, 0.62, 0.83]];
    let signal = Signal::from_fn(samples.len(), 3, |x, y| samples[(x + y) % samples.len()]);
    let size = (signal.w as u32, signal.h as u32);
    let view = upload.upload(&device, &queue, &signal).unwrap();
    for (clamp, sdr_to_pq) in [(false, false), (true, false), (false, true)] {
        let params = Params { clamp, rows: 96, vector_size: 129, parade: ParadeType::RgbWhite, ..Params::default() };
        let waveform = ScopeSettings { gain: 0.85, sdr_to_pq, sampling: Sampling::AsIs, ..ScopeSettings::new(ScopeKind::Waveform, params) };
        let luma = ScopeSettings { params: Params { waveform: WaveformType::Luma, ..params }, ..waveform };
        let other = [ScopeKind::Parade, ScopeKind::Histogram, ScopeKind::VectorscopeYuv, ScopeKind::VectorscopeHls]
            .map(|kind| ScopeSettings { kind, ..waveform });
        for settings in [waveform, luma].into_iter().chain(other) {
            assert!(stage.render(&device, &queue, view, size, settings, &mut output));
            assert_matches_cpu(&pixels(&device, &queue, output.as_ref().unwrap()), &signal, settings);
        }
    }
}

#[test]
fn signal_upload_rejects_dimensions_larger_than_the_device_limit() {
    let Some((device, queue)) = device() else {
        return;
    };
    let mut upload = SignalTexture::default();
    upload.upload_rgb(&device, &queue, 1, 1, &[[0.0; 3]]).unwrap();
    let oversized = device.limits().max_texture_dimension_2d as usize + 1;
    let samples = vec![[0.0; 3]; oversized];
    assert!(upload.upload_rgb(&device, &queue, oversized, 1, &samples).is_none());
    assert!(upload.upload_rgb(&device, &queue, 1, oversized, &samples).is_none());
    assert_eq!((upload.view().unwrap().texture().width(), upload.view().unwrap().texture().height()), (1, 1));
}

#[test]
fn waveform_and_parade_sample_decimated_rgba8_display_textures() {
    let Some((device, queue)) = device() else {
        return;
    };
    let mut stage = GpuScopes::new(&device).expect("compute capable adapter");
    let mut output = None;
    let params = Params { rows: 96, parade: ParadeType::RgbWhite, ..Params::default() };
    let colors = [[43u8, 181, 61, 255], [10, 31, 206, 255], [220, 148, 5, 255], [108, 28, 143, 255]];
    // The first frame has partial decimation blocks at both edges. The second needs
    // different horizontal and vertical steps.
    for (w, h) in [(1000u32, 700u32), (1920, 1200)] {
        let frame: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                colors[((x / 7 + y / 5 + x % 3) % 4) as usize]
            })
            .collect();
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("video scope test frame"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            &frame,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: None },
            size,
        );
        let view = texture.create_view(&Default::default());
        let signal = Signal::from_rgba8(w as usize, h as usize, &frame);
        for kind in [ScopeKind::Waveform, ScopeKind::Parade] {
            let settings = ScopeSettings { kind, params, gain: 1.0, sdr_to_pq: false, sampling: Sampling::Decimate };
            assert!(stage.render(&device, &queue, &view, (w, h), settings, &mut output));
            let out = output.as_ref().unwrap();
            let width = if kind == ScopeKind::Parade { 4 * signal.w + 3 * (signal.w / 24).max(2) } else { signal.w };
            assert_eq!((out.texture.width() as usize, out.texture.height() as usize), (width, params.rows), "{w}×{h} {kind:?}");
            assert_matches_cpu(&pixels(&device, &queue, out), &signal, settings);
        }
    }
}

#[test]
fn uploaded_signals_wider_than_the_display_limit_keep_their_columns() {
    let Some((device, queue)) = device() else {
        return;
    };
    let mut stage = GpuScopes::new(&device).expect("compute capable adapter");
    let mut upload = SignalTexture::default();
    let mut output = None;
    let colors = [[0.17, 0.71, 0.24], [0.04, 0.12, 0.81], [1.08, 0.58, 0.02], [0.52, 0.34, 0.64]];
    // 960 columns is twice the display limit; a signal can hold up to 1920 columns.
    let signal = Signal::from_fn(960, 40, |x, y| colors[(x / 5 + y / 7) % 4]);
    assert!(signal.w > sc::MAX_W);
    let view = upload.upload(&device, &queue, &signal).unwrap();
    let params = Params { rows: 96, parade: ParadeType::RgbWhite, ..Params::default() };
    for kind in [ScopeKind::Waveform, ScopeKind::Parade, ScopeKind::Histogram, ScopeKind::VectorscopeYuv, ScopeKind::VectorscopeHls] {
        let settings = ScopeSettings { kind, params, gain: 1.0, sdr_to_pq: false, sampling: Sampling::AsIs };
        assert!(stage.render(&device, &queue, view, (960, 40), settings, &mut output));
        let out = output.as_ref().unwrap();
        match kind {
            ScopeKind::Waveform => assert_eq!((out.texture.width() as usize, out.texture.height() as usize), (signal.w, params.rows)),
            ScopeKind::Parade => {
                let width = 4 * signal.w + 3 * (signal.w / 24).max(2);
                assert_eq!((out.texture.width() as usize, out.texture.height() as usize), (width, params.rows));
            }
            _ => {}
        }
        assert_matches_cpu(&pixels(&device, &queue, out), &signal, settings);
    }
}
