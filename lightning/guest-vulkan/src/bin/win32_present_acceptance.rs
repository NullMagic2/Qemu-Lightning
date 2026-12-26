//! Module: lightning.guest_vulkan.win32_present_acceptance
//! Purpose: Require actual native Lightning Vulkan HWND swapchain presentation.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `win32_present_acceptance.cpp`. Loads the Khronos
//! loader and exclusive private ICD, validates DXGI hardware LUID identity, creates an HWND
//! swapchain with `VK_KHR_swapchain_maintenance1` presentation fences, verifies desktop pixels,
//! and supports benchmark mode + slirp host phase channel (`10.0.2.2`).

#![allow(non_snake_case)]

use lightning_guest_vulkan::acceptance_common::{
    self as ac, cstr_to_string, env_flag, exact_module, parse_luid_hex, private_file_env,
    qpc_ticks_to_us, rgb_colorref, summarize_samples, sys, to_wide, verify_dxgi_hardware_luid,
    MetricSummary, ATOM, CW_USEDEFAULT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, HINSTANCE,
    HMODULE, HWND, HWND_TOPMOST, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
    PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE,
    VK_ACCESS_TRANSFER_WRITE_BIT, VK_API_VERSION_1_1, VK_COLOR_SPACE_SRGB_NONLINEAR_KHR,
    VK_COMMAND_BUFFER_LEVEL_PRIMARY, VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
    VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT, VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR,
    VK_DIRECT_DRIVER_LOADING_MODE_EXCLUSIVE_LUNARG, VK_ERROR_DEVICE_LOST,
    VK_ERROR_INITIALIZATION_FAILED, VK_FORMAT_B8G8R8A8_UNORM, VK_FORMAT_UNDEFINED,
    VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
    VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_UNDEFINED,
    VK_IMAGE_USAGE_TRANSFER_DST_BIT, VK_KHR_GET_SURFACE_CAPABILITIES_2_EXTENSION_NAME,
    VK_KHR_SURFACE_EXTENSION_NAME, VK_KHR_SURFACE_MAINTENANCE_1_EXTENSION_NAME,
    VK_KHR_SWAPCHAIN_EXTENSION_NAME, VK_KHR_SWAPCHAIN_MAINTENANCE_1_EXTENSION_NAME,
    VK_KHR_WIN32_SURFACE_EXTENSION_NAME, VK_LUNARG_DIRECT_DRIVER_LOADING_EXTENSION_NAME,
    VK_NOT_READY, VK_NULL_HANDLE_PTR, VK_NULL_HANDLE_U64, VK_PHYSICAL_DEVICE_TYPE_CPU,
    VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,
    VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PRESENT_MODE_FIFO_KHR,
    VK_QUEUE_FAMILY_IGNORED, VK_QUEUE_GRAPHICS_BIT, VK_SHARING_MODE_EXCLUSIVE,
    VK_STRUCTURE_TYPE_APPLICATION_INFO, VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
    VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO, VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
    VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
    VK_STRUCTURE_TYPE_DEVICE_QUEUE_INFO_2, VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_INFO_LUNARG,
    VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_LIST_LUNARG, VK_STRUCTURE_TYPE_FENCE_CREATE_INFO,
    VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER, VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
    VK_STRUCTURE_TYPE_PRESENT_INFO_KHR, VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO,
    VK_STRUCTURE_TYPE_SUBMIT_INFO, VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR,
    VK_STRUCTURE_TYPE_SWAPCHAIN_PRESENT_FENCE_INFO_KHR,
    VK_STRUCTURE_TYPE_WIN32_SURFACE_CREATE_INFO_KHR, VK_SUCCESS, VK_TRUE, WM_QUIT,
    WS_OVERLAPPEDWINDOW,
};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::ptr::{null, null_mut};
use std::time::Duration;

const MAX_DEVICES: usize = 16;
const MAX_QUEUE_FAMILIES: usize = 32;
const MAX_SWAPCHAIN_IMAGES: usize = 8;
const MAX_SURFACE_FORMATS: usize = 32;
const WINDOW_WIDTH: u32 = 320;
const WINDOW_HEIGHT: u32 = 240;
const MINIMUM_OBSERVABLE_EXTENT: u32 = 3;
const FRAME_COUNT: u32 = 6;
const BENCHMARK_FRAME_COUNT: u32 = 150;
const MAX_BENCHMARK_FRAME_COUNT: u32 = 600;
const BENCHMARK_PROGRESS_INTERVAL: u32 = 10;
const BENCHMARK_WIDTH: u32 = 640;
const BENCHMARK_HEIGHT: u32 = 480;
const BENCHMARK_REFRESH_HZ: i64 = 60;
const MOVEMENT_PERIOD_FRAMES: u32 = 60;
const MOVEMENT_SPAN_PIXELS: i32 = 480;
const MAX_QPC_FREQUENCY: i64 = 1_000_000_000_000;
const FPS_MILLI_SCALE: i64 = 1000;
const STATIC_PIXEL_PROBE_COUNT: u32 = 10;
const OBSERVATION_INTERVAL_MS: u32 = 10;
const OBSERVATION_TIMEOUT_MS: u64 = 2000;
const GPU_TIMEOUT_NS: u64 = 5_000_000_000;
const FRAME_RGB: [[u8; 3]; 2] = [[17, 85, 204], [204, 17, 85]];
const DEVICE_PREFIX: &str = "QEMU Lightning";
const WINDOW_CLASS: &str = "QemuLightningVulkanPresentAcceptance";

const METRIC_COUNT: usize = 11;
const METRIC_NAMES: [&str; METRIC_COUNT] = [
    "frame_completion_interval",
    "complete_frame",
    "cpu_move_and_messages",
    "cpu_acquire",
    "cpu_record_clear_commands",
    "cpu_submit",
    "cpu_present_call",
    "cpu_wait_render_fence",
    "cpu_wait_present_fence",
    "cpu_queue_idle",
    "cpu_pixel_observation",
];
const M_INTERVAL: usize = 0;
const M_COMPLETE: usize = 1;
const M_MOVE_AND_MSG: usize = 2;
const M_ACQUIRE: usize = 3;
const M_RECORD: usize = 4;
const M_SUBMIT: usize = 5;
const M_PRESENT: usize = 6;
const M_WAIT_RENDER: usize = 7;
const M_WAIT_PRESENT: usize = 8;
const M_QUEUE_IDLE: usize = 9;
const M_PIXEL_OBS: usize = 10;

const OBS_COUNT: usize = 5;
const OBS_NAMES: [&str; OBS_COUNT] = [
    "get_dc",
    "client_to_screen",
    "get_pixel",
    "release_dc",
    "retry_sleep",
];

#[derive(Default)]
struct ObservationTiming {
    ticks: [i64; OBS_COUNT],
    attempts: u32,
    pixel_calls: u32,
    successful_observations: u32,
}

#[derive(Default)]
struct BenchmarkPhaseChannel {
    enabled: bool,
    started: bool,
    port: u16,
    nonce: String,
    stream: Option<TcpStream>,
}

impl BenchmarkPhaseChannel {
    fn configure(&mut self, benchmark: bool) -> bool {
        let host = std::env::var("QLG_TEST_BENCHMARK_HOST").ok();
        let port = std::env::var("QLG_TEST_BENCHMARK_PORT").ok();
        let nonce = std::env::var("QLG_TEST_BENCHMARK_NONCE").ok();
        self.enabled = host.is_some() || port.is_some() || nonce.is_some();
        if !self.enabled {
            return true;
        }
        if !benchmark {
            return false;
        }
        let (Some(h), Some(p), Some(n)) = (host, port, nonce) else {
            return false;
        };
        if h != "10.0.2.2" || n.len() != 32 || !n.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        let Ok(parsed_port) = p.parse::<u16>() else {
            return false;
        };
        if parsed_port == 0 {
            return false;
        }
        self.port = parsed_port;
        self.nonce = n;
        true
    }

    fn exchange(&mut self, phase: &str) -> bool {
        let Some(ref mut stream) = self.stream else {
            return false;
        };
        let line = format!("{} {phase}\n", self.nonce);
        if stream.write_all(line.as_bytes()).is_err() {
            return false;
        }
        let mut ack = [0u8; 3];
        stream.read_exact(&mut ack).is_ok() && &ack == b"OK\n"
    }

    fn begin(&mut self) -> bool {
        if !self.enabled {
            return true;
        }
        let addr: SocketAddr = ([10, 0, 2, 2], self.port).into();
        let timeout = Duration::from_secs(5);
        let Ok(stream) = TcpStream::connect_timeout(&addr, timeout) else {
            return false;
        };
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));
        self.stream = Some(stream);
        if !self.exchange("BEGIN") {
            self.close();
            return false;
        }
        self.started = true;
        true
    }

    fn end(&mut self) -> bool {
        if !self.started {
            return !self.enabled;
        }
        let ok = self.exchange("END");
        self.started = false;
        self.close();
        ok
    }

    fn close(&mut self) {
        self.stream = None;
    }
}

fn vk_ok(result: ac::VkResult, op: &str) -> bool {
    if result == VK_SUCCESS {
        return true;
    }
    println!("FAIL: {op} returned VkResult {result}");
    false
}

fn qpc_now() -> Option<i64> {
    let mut val = 0i64;
    if unsafe { sys::QueryPerformanceCounter(&mut val) } == 0 || val <= 0 {
        None
    } else {
        Some(val)
    }
}

fn elapsed_qpc(prev: &mut i64) -> Option<i64> {
    let now = qpc_now()?;
    if now < *prev {
        return None;
    }
    let d = now - *prev;
    *prev = now;
    Some(d)
}

fn pump_messages() -> bool {
    let mut msg = ac::MSG::default();
    unsafe {
        while sys::PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_QUIT {
                return false;
            }
            let _ = sys::TranslateMessage(&msg);
            let _ = sys::DispatchMessageW(&msg);
        }
    }
    true
}

unsafe fn load_inst<T>(
    gipa: ac::PfnVkGetInstanceProcAddr,
    inst: ac::VkInstance,
    name: &[u8],
) -> Option<T> {
    let f = gipa(inst, name.as_ptr())?;
    Some(core::mem::transmute_copy(&f))
}

unsafe fn load_dev<T>(
    gdpa: ac::PfnVkGetDeviceProcAddr,
    dev: ac::VkDevice,
    name: &[u8],
) -> Option<T> {
    let f = gdpa(dev, name.as_ptr())?;
    Some(core::mem::transmute_copy(&f))
}

struct Presentation {
    phase_channel: BenchmarkPhaseChannel,
    loader: HMODULE,
    icd: HMODULE,
    application: HINSTANCE,
    window: HWND,
    window_class: ATOM,
    gipa: Option<ac::PfnVkGetInstanceProcAddr>,
    gdpa: Option<ac::PfnVkGetDeviceProcAddr>,
    instance: ac::VkInstance,
    physical: ac::VkPhysicalDevice,
    surface: ac::VkSurfaceKHR,
    device: ac::VkDevice,
    queue: ac::VkQueue,
    swapchain: ac::VkSwapchainKHR,
    images: [ac::VkImage; MAX_SWAPCHAIN_IMAGES],
    presented: [ac::VkSemaphore; MAX_SWAPCHAIN_IMAGES],
    initialized: [bool; MAX_SWAPCHAIN_IMAGES],
    acquired: ac::VkSemaphore,
    fence: ac::VkFence,
    present_fence: ac::VkFence,
    acquired_wait_pending: bool,
    present_fence_pending: bool,
    pool: ac::VkCommandPool,
    command: ac::VkCommandBuffer,
    extent: ac::VkExtent2D,
    image_count: u32,
    family: u32,
    observed_frames: u32,
    completed_frames: u32,
    benchmark: bool,
    move_window: bool,
    steady: bool,
    skip_queue_idle: bool,
    static_pixel_probe: bool,
    observation_timing: ObservationTiming,
    static_observation_timing: ObservationTiming,
    target_samples: u32,
    width: u32,
    height: u32,
    timings: Vec<[i64; METRIC_COUNT]>,
    metrics: [MetricSummary; METRIC_COUNT],
    samples: u32,
    missed_deadlines: u32,
    frequency: i64,
    benchmark_started: i64,
    previous_completion: i64,
    benchmark_elapsed: i64,
}

impl Default for Presentation {
    fn default() -> Self {
        Self {
            phase_channel: BenchmarkPhaseChannel::default(),
            loader: null_mut(),
            icd: null_mut(),
            application: unsafe { sys::GetModuleHandleW(null()) },
            window: null_mut(),
            window_class: 0,
            gipa: None,
            gdpa: None,
            instance: VK_NULL_HANDLE_PTR,
            physical: VK_NULL_HANDLE_PTR,
            surface: VK_NULL_HANDLE_U64,
            device: VK_NULL_HANDLE_PTR,
            queue: VK_NULL_HANDLE_PTR,
            swapchain: VK_NULL_HANDLE_U64,
            images: [0; MAX_SWAPCHAIN_IMAGES],
            presented: [0; MAX_SWAPCHAIN_IMAGES],
            initialized: [false; MAX_SWAPCHAIN_IMAGES],
            acquired: 0,
            fence: 0,
            present_fence: 0,
            acquired_wait_pending: false,
            present_fence_pending: false,
            pool: 0,
            command: VK_NULL_HANDLE_PTR,
            extent: ac::VkExtent2D::default(),
            image_count: 0,
            family: 0,
            observed_frames: 0,
            completed_frames: 0,
            benchmark: false,
            move_window: false,
            steady: false,
            skip_queue_idle: false,
            static_pixel_probe: false,
            observation_timing: ObservationTiming::default(),
            static_observation_timing: ObservationTiming::default(),
            target_samples: BENCHMARK_FRAME_COUNT,
            width: WINDOW_WIDTH,
            height: WINDOW_HEIGHT,
            timings: Vec::new(),
            metrics: [MetricSummary::default(); METRIC_COUNT],
            samples: 0,
            missed_deadlines: 0,
            frequency: 0,
            benchmark_started: 0,
            previous_completion: 0,
            benchmark_elapsed: 0,
        }
    }
}

impl Presentation {
    fn configure(&mut self) -> bool {
        let flags = (
            env_flag("QLG_TEST_PRESENT_BENCHMARK"),
            env_flag("QLG_TEST_PRESENT_MOVE_WINDOW"),
            env_flag("QLG_TEST_PRESENT_STEADY"),
            env_flag("QLG_TEST_PRESENT_SKIP_QUEUE_IDLE"),
            env_flag("QLG_TEST_PRESENT_STATIC_PIXEL_PROBE"),
        );
        let (Ok(b), Ok(mv), Ok(st), Ok(sqi), Ok(spp)) = flags else {
            println!("FAIL: benchmark flags require 0 or 1; workload flags require benchmark");
            return false;
        };
        if (mv || st || sqi || spp) && !b {
            println!("FAIL: benchmark flags require 0 or 1; workload flags require benchmark");
            return false;
        }
        self.benchmark = b;
        self.move_window = mv;
        self.steady = st;
        self.skip_queue_idle = sqi;
        self.static_pixel_probe = spp;

        if !self.phase_channel.configure(self.benchmark) {
            println!("FAIL: benchmark phase channel configuration");
            return false;
        }
        if let Ok(raw) = std::env::var("QLG_TEST_PRESENT_SAMPLES") {
            let Ok(v) = raw.parse::<u32>() else {
                return false;
            };
            if !self.benchmark || v == 0 || v > MAX_BENCHMARK_FRAME_COUNT {
                return false;
            }
            self.target_samples = v;
        }
        if self.benchmark {
            self.width = BENCHMARK_WIDTH;
            self.height = BENCHMARK_HEIGHT;
            let mut freq = 0i64;
            if unsafe { sys::QueryPerformanceFrequency(&mut freq) } == 0
                || freq <= 0
                || freq > MAX_QPC_FREQUENCY
            {
                return false;
            }
            self.frequency = freq;
        }
        true
    }

    fn begin_benchmark(&mut self) -> bool {
        self.timings = vec![[0i64; METRIC_COUNT]; self.target_samples as usize];
        let Some(now) = qpc_now() else {
            return false;
        };
        self.benchmark_started = now;
        self.previous_completion = now;
        true
    }

    fn summarize_benchmark(&mut self) {
        if self.samples == 0 {
            return;
        }
        self.benchmark_elapsed = self.previous_completion - self.benchmark_started;
        let n = self.samples as usize;
        for m in 0..METRIC_COUNT {
            let col: Vec<i64> = self.timings[..n].iter().map(|row| row[m]).collect();
            self.metrics[m] = summarize_samples(&col);
        }
    }

    fn print_progress(&mut self) {
        if self.samples == 0 || self.samples % BENCHMARK_PROGRESS_INTERVAL != 0 {
            return;
        }
        self.summarize_benchmark();
        let mut stages = String::new();
        for idx in M_MOVE_AND_MSG..METRIC_COUNT {
            if idx != M_MOVE_AND_MSG {
                stages.push(',');
            }
            stages.push_str(&format!(
                "\"{}\":{}",
                METRIC_NAMES[idx],
                qpc_ticks_to_us(self.metrics[idx].mean, self.frequency)
            ));
        }
        println!(
            "BENCHMARK_PROGRESS {{\"completed_samples\":{},\"elapsed_us\":{},\"frame_interval_p50_us\":{},\"frame_interval_p95_us\":{},\"missed_deadlines\":{},\"cpu_stage_mean_us\":{{{stages}}}}}",
            self.samples,
            qpc_ticks_to_us(self.benchmark_elapsed, self.frequency),
            qpc_ticks_to_us(self.metrics[M_INTERVAL].p50, self.frequency),
            qpc_ticks_to_us(self.metrics[M_INTERVAL].p95, self.frequency),
            self.missed_deadlines,
        );
    }

    fn format_observation(&self, profile: &ObservationTiming) -> String {
        let mut cpu = String::new();
        for i in 0..OBS_COUNT {
            if i != 0 {
                cpu.push(',');
            }
            cpu.push_str(&format!(
                "\"{}\":{}",
                OBS_NAMES[i],
                qpc_ticks_to_us(profile.ticks[i], self.frequency)
            ));
        }
        format!(
            "{{\"attempts\":{},\"pixel_calls\":{},\"successful_observations\":{},\"cpu_total_us\":{{{cpu}}}}}",
            profile.attempts, profile.pixel_calls, profile.successful_observations
        )
    }

    fn format_benchmark_json(&self) -> String {
        if !self.benchmark {
            return String::new();
        }
        let throughput = if self.benchmark_elapsed > 0 {
            (self.samples as i128 * self.frequency as i128 * FPS_MILLI_SCALE as i128
                / self.benchmark_elapsed as i128) as i64
        } else {
            0
        };
        let mut metrics_str = String::new();
        for i in 0..METRIC_COUNT {
            if i != 0 {
                metrics_str.push(',');
            }
            let s = self.metrics[i];
            metrics_str.push_str(&format!(
                "\"{}\":{{\"p50\":{},\"p95\":{},\"max\":{},\"mean\":{}}}",
                METRIC_NAMES[i],
                qpc_ticks_to_us(s.p50, self.frequency),
                qpc_ticks_to_us(s.p95, self.frequency),
                qpc_ticks_to_us(s.max, self.frequency),
                qpc_ticks_to_us(s.mean, self.frequency),
            ));
        }
        let policy = if self.steady {
            "six warmup frames and final measured frame have three exact desktop pixel checks"
        } else {
            "every completed frame has three exact desktop pixel checks"
        };
        format!(
            ",\"benchmark\":{{\"width\":{},\"height\":{},\"window_movement\":{},\"phase_channel\":{},\"warmup_frames\":{},\"target_samples\":{},\"verification_policy\":\"{policy}\",\"per_frame_queue_idle\":{},\"completed_samples\":{},\"qpc_frequency\":{},\"elapsed_qpc_ticks\":{},\"elapsed_us\":{},\"observed_throughput_fps_milli\":{},\"deadline_hz\":{},\"missed_deadlines\":{},\"measurement\":\"QPC CPU end-to-end; serialized real render/present fences; desktop checks follow explicit verification policy; no GPU timestamp inference\",\"metrics_us\":{{{metrics_str}}},\"measured_pixel_observation\":{},\"static_pixel_probe\":{}}}",
            self.width,
            self.height,
            self.move_window,
            self.phase_channel.enabled,
            FRAME_COUNT,
            self.target_samples,
            !self.skip_queue_idle,
            self.samples,
            self.frequency,
            self.benchmark_elapsed,
            qpc_ticks_to_us(self.benchmark_elapsed, self.frequency),
            throughput,
            BENCHMARK_REFRESH_HZ,
            self.missed_deadlines,
            self.format_observation(&self.observation_timing),
            self.format_observation(&self.static_observation_timing),
        )
    }

    fn move_benchmark_window(&self) -> bool {
        if !self.move_window {
            return true;
        }
        let mut available = ac::RECT::default();
        let mut outer = ac::RECT::default();
        unsafe {
            if sys::SystemParametersInfoW(
                ac::SPI_GETWORKAREA,
                0,
                (&mut available as *mut ac::RECT).cast(),
                0,
            ) == 0
                || sys::GetWindowRect(self.window, &mut outer) == 0
            {
                return false;
            }
            let avail_x = available.right - available.left - (outer.right - outer.left);
            let avail_y = available.bottom - available.top - (outer.bottom - outer.top);
            if avail_x < 0 || avail_y < 0 {
                return false;
            }
            let mut phase = self.samples % MOVEMENT_PERIOD_FRAMES;
            let half = MOVEMENT_PERIOD_FRAMES / 2;
            if phase > half {
                phase = MOVEMENT_PERIOD_FRAMES - phase;
            }
            let span = avail_x.min(MOVEMENT_SPAN_PIXELS);
            let x = available.left + span * phase as i32 / half as i32;
            let y = available.top + avail_y / 2;
            sys::SetWindowPos(self.window, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE)
                != 0
        }
    }

    fn observe(&mut self, frame: u32, count_frame: bool, use_static_profile: bool, record_profile: bool) -> bool {
        let rgb = FRAME_RGB[(frame as usize) % FRAME_RGB.len()];
        let expected = rgb_colorref(rgb[0], rgb[1], rgb[2]);
        let points = [
            ac::POINT { x: 1, y: 1 },
            ac::POINT { x: (self.extent.width / 2) as i32, y: (self.extent.height / 2) as i32 },
            ac::POINT { x: (self.extent.width - 2) as i32, y: (self.extent.height - 2) as i32 },
        ];
        let started = unsafe { sys::GetTickCount64() };
        loop {
            if !pump_messages()
                || unsafe { sys::IsWindow(self.window) == 0 || sys::IsIconic(self.window) != 0 }
            {
                return false;
            }
            let mut prev = 0i64;
            if record_profile {
                let prof = if use_static_profile {
                    &mut self.static_observation_timing
                } else {
                    &mut self.observation_timing
                };
                prof.attempts += 1;
                let Some(now) = qpc_now() else { return false };
                prev = now;
            }
            let dc = unsafe { sys::GetDC(null_mut()) };
            let mut matched = !dc.is_null();
            if record_profile {
                let Some(d) = elapsed_qpc(&mut prev) else {
                    if !dc.is_null() {
                        unsafe { let _ = sys::ReleaseDC(null_mut(), dc); }
                    }
                    return false;
                };
                let prof = if use_static_profile {
                    &mut self.static_observation_timing
                } else {
                    &mut self.observation_timing
                };
                prof.ticks[0] += d;
            }
            let mut measured = true;
            if !dc.is_null() {
                for pt in points {
                    if !matched {
                        break;
                    }
                    let mut vis = pt;
                    matched = unsafe { sys::ClientToScreen(self.window, &mut vis) != 0 };
                    if record_profile {
                        let Some(d) = elapsed_qpc(&mut prev) else {
                            measured = false;
                            break;
                        };
                        let prof = if use_static_profile {
                            &mut self.static_observation_timing
                        } else {
                            &mut self.observation_timing
                        };
                        prof.ticks[1] += d;
                    }
                    if matched {
                        matched = unsafe { sys::GetPixel(dc, vis.x, vis.y) == expected };
                        if record_profile {
                            let prof = if use_static_profile {
                                &mut self.static_observation_timing
                            } else {
                                &mut self.observation_timing
                            };
                            prof.pixel_calls += 1;
                            let Some(d) = elapsed_qpc(&mut prev) else {
                                measured = false;
                                break;
                            };
                            prof.ticks[2] += d;
                        }
                    }
                }
                unsafe { let _ = sys::ReleaseDC(null_mut(), dc); }
                if record_profile && measured {
                    if let Some(d) = elapsed_qpc(&mut prev) {
                        let prof = if use_static_profile {
                            &mut self.static_observation_timing
                        } else {
                            &mut self.observation_timing
                        };
                        prof.ticks[3] += d;
                    } else {
                        measured = false;
                    }
                }
            }
            if !measured {
                return false;
            }
            if matched {
                if count_frame {
                    self.observed_frames += 1;
                }
                if record_profile {
                    let prof = if use_static_profile {
                        &mut self.static_observation_timing
                    } else {
                        &mut self.observation_timing
                    };
                    prof.successful_observations += 1;
                }
                return true;
            }
            unsafe { sys::Sleep(OBSERVATION_INTERVAL_MS); }
            if record_profile {
                let Some(d) = elapsed_qpc(&mut prev) else { return false };
                let prof = if use_static_profile {
                    &mut self.static_observation_timing
                } else {
                    &mut self.observation_timing
                };
                prof.ticks[4] += d;
            }
            if unsafe { sys::GetTickCount64() }.saturating_sub(started) >= OBSERVATION_TIMEOUT_MS {
                println!("FAIL: queue present did not produce the expected visible client pixels");
                return false;
            }
        }
    }

    fn static_probe(&mut self) -> bool {
        if !self.static_pixel_probe {
            return true;
        }
        println!("BENCHMARK_STAGE static_pixel_probe");
        for _ in 0..STATIC_PIXEL_PROBE_COUNT {
            if !self.observe(FRAME_COUNT - 1, false, true, true) {
                return false;
            }
        }
        true
    }

    fn initialize(&mut self) -> bool {
        let Some(luid) =
            std::env::var("QLG_TEST_ADAPTER_LUID").ok().and_then(|s| parse_luid_hex(&s))
        else {
            println!("FAIL: QLG_TEST_ADAPTER_LUID must contain the selected hardware LUID as 16 hexadecimal digits");
            return false;
        };
        let (Ok(Some(loader_path)), Ok(Some(icd_path))) = (
            private_file_env("QLG_TEST_LOADER_PATH"),
            private_file_env("QLG_TEST_ICD_PATH"),
        ) else {
            println!("FAIL: exact private native loader and ICD paths are required");
            return false;
        };

        unsafe {
            let lw = to_wide(&loader_path.to_string_lossy());
            let iw = to_wide(&icd_path.to_string_lossy());
            self.loader = sys::LoadLibraryExW(
                lw.as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            self.icd = sys::LoadLibraryExW(
                iw.as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if self.loader.is_null()
                || self.icd.is_null()
                || !exact_module(self.loader, &loader_path)
                || !exact_module(self.icd, &icd_path)
            {
                println!("FAIL: selected native loader/ICD modules could not be loaded exactly");
                return false;
            }
            let gipa_p = sys::GetProcAddress(self.loader, b"vkGetInstanceProcAddr\0".as_ptr());
            let direct_p = sys::GetProcAddress(self.icd, b"vk_icdGetInstanceProcAddr\0".as_ptr());
            if gipa_p.is_null() || direct_p.is_null() {
                return false;
            }
            let gipa: ac::PfnVkGetInstanceProcAddr = core::mem::transmute(gipa_p);
            let direct: ac::PfnVkGetInstanceProcAddr = core::mem::transmute(direct_p);
            self.gipa = Some(gipa);

            let Some(create_inst) = load_inst::<
                unsafe extern "system" fn(
                    *const ac::VkInstanceCreateInfo,
                    *const c_void,
                    *mut ac::VkInstance,
                ) -> ac::VkResult,
            >(gipa, VK_NULL_HANDLE_PTR, b"vkCreateInstance\0") else {
                return false;
            };
            let app = ac::VkApplicationInfo {
                sType: VK_STRUCTURE_TYPE_APPLICATION_INFO,
                pNext: null(),
                pApplicationName: b"QEMU Lightning native window Vulkan acceptance\0".as_ptr(),
                applicationVersion: 0,
                pEngineName: null(),
                engineVersion: 0,
                apiVersion: VK_API_VERSION_1_1,
            };
            let drv = ac::VkDirectDriverLoadingInfoLUNARG {
                sType: VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_INFO_LUNARG,
                pNext: null_mut(),
                flags: 0,
                pfnGetInstanceProcAddr: Some(direct),
            };
            let drvs = ac::VkDirectDriverLoadingListLUNARG {
                sType: VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_LIST_LUNARG,
                pNext: null(),
                mode: VK_DIRECT_DRIVER_LOADING_MODE_EXCLUSIVE_LUNARG,
                driverCount: 1,
                pDrivers: &drv,
            };
            let exts = [
                VK_LUNARG_DIRECT_DRIVER_LOADING_EXTENSION_NAME.as_ptr(),
                VK_KHR_SURFACE_EXTENSION_NAME.as_ptr(),
                VK_KHR_WIN32_SURFACE_EXTENSION_NAME.as_ptr(),
                VK_KHR_GET_SURFACE_CAPABILITIES_2_EXTENSION_NAME.as_ptr(),
                VK_KHR_SURFACE_MAINTENANCE_1_EXTENSION_NAME.as_ptr(),
            ];
            let req = ac::VkInstanceCreateInfo {
                sType: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
                pNext: (&drvs as *const ac::VkDirectDriverLoadingListLUNARG).cast(),
                flags: 0,
                pApplicationInfo: &app,
                enabledLayerCount: 0,
                ppEnabledLayerNames: null(),
                enabledExtensionCount: exts.len() as u32,
                ppEnabledExtensionNames: exts.as_ptr(),
            };
            if !vk_ok(create_inst(&req, null(), &mut self.instance), "vkCreateInstance") {
                return false;
            }
            let Some(enum_phys) = load_inst::<
                unsafe extern "system" fn(ac::VkInstance, *mut u32, *mut ac::VkPhysicalDevice) -> ac::VkResult,
            >(gipa, self.instance, b"vkEnumeratePhysicalDevices\0") else { return false };
            let Some(get_props2) = load_inst::<
                unsafe extern "system" fn(ac::VkPhysicalDevice, *mut ac::VkPhysicalDeviceProperties2),
            >(gipa, self.instance, b"vkGetPhysicalDeviceProperties2\0") else { return false };

            let mut count = 0u32;
            if !vk_ok(enum_phys(self.instance, &mut count, null_mut()), "vkEnumeratePhysicalDevices")
                || count as usize > MAX_DEVICES
            {
                return false;
            }
            let mut devs = [VK_NULL_HANDLE_PTR; MAX_DEVICES];
            if count != 0
                && !vk_ok(
                    enum_phys(self.instance, &mut count, devs.as_mut_ptr()),
                    "vkEnumeratePhysicalDevices",
                )
            {
                return false;
            }
            for dev in &devs[..count as usize] {
                let mut id = ac::VkPhysicalDeviceIDProperties::default();
                let mut p2 = ac::VkPhysicalDeviceProperties2::default();
                p2.pNext = (&mut id as *mut ac::VkPhysicalDeviceIDProperties).cast();
                get_props2(*dev, &mut p2);
                let name = cstr_to_string(&p2.properties.deviceName);
                let paired = id.deviceLUIDValid != 0
                    && id.deviceNodeMask != 0
                    && p2.properties.deviceType != VK_PHYSICAL_DEVICE_TYPE_CPU
                    && p2.properties.apiVersion >= VK_API_VERSION_1_1
                    && id.deviceLUID == luid
                    && name.starts_with(DEVICE_PREFIX);
                if paired {
                    if !self.physical.is_null() {
                        println!("FAIL: ambiguous matching Vulkan adapters");
                        return false;
                    }
                    self.physical = *dev;
                }
            }
            if self.physical.is_null() {
                println!("FAIL: no Vulkan GPU matches the selected Lightning hardware LUID");
                return false;
            }
            if !verify_dxgi_hardware_luid(&luid) {
                println!("FAIL: selected Vulkan LUID is not a unique native Lightning DXGI hardware adapter");
                return false;
            }
        }
        self.create_window_and_device() && self.create_swapchain()
    }

    fn create_window_and_device(&mut self) -> bool {
        unsafe {
            let Some(gipa) = self.gipa else { return false };
            let cls_w = to_wide(WINDOW_CLASS);
            let title_w = to_wide("Lightning Vulkan presentation acceptance");
            let wc = ac::WNDCLASSEXW {
                cbSize: core::mem::size_of::<ac::WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(sys::DefWindowProcW),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: self.application,
                hIcon: null_mut(),
                hCursor: null_mut(),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: cls_w.as_ptr(),
                hIconSm: null_mut(),
            };
            self.window_class = sys::RegisterClassExW(&wc);
            if self.window_class == 0 {
                return false;
            }
            let mut outer = ac::RECT {
                left: 0,
                top: 0,
                right: self.width as i32,
                bottom: self.height as i32,
            };
            if sys::AdjustWindowRectEx(&mut outer, WS_OVERLAPPEDWINDOW, 0, 0) == 0 {
                return false;
            }
            self.window = sys::CreateWindowExW(
                0,
                cls_w.as_ptr(),
                title_w.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                outer.right - outer.left,
                outer.bottom - outer.top,
                null_mut(),
                null_mut(),
                self.application,
                null_mut(),
            );
            if self.window.is_null() {
                return false;
            }
            let Some(create_surface) = load_inst::<
                unsafe extern "system" fn(
                    ac::VkInstance,
                    *const ac::VkWin32SurfaceCreateInfoKHR,
                    *const c_void,
                    *mut ac::VkSurfaceKHR,
                ) -> ac::VkResult,
            >(gipa, self.instance, b"vkCreateWin32SurfaceKHR\0") else { return false };
            let surf_req = ac::VkWin32SurfaceCreateInfoKHR {
                sType: VK_STRUCTURE_TYPE_WIN32_SURFACE_CREATE_INFO_KHR,
                pNext: null(),
                flags: 0,
                hinstance: self.application,
                hwnd: self.window,
            };
            if !vk_ok(
                create_surface(self.instance, &surf_req, null(), &mut self.surface),
                "vkCreateWin32SurfaceKHR",
            ) {
                return false;
            }

            let Some(get_queues) = load_inst::<
                unsafe extern "system" fn(
                    ac::VkPhysicalDevice,
                    *mut u32,
                    *mut ac::VkQueueFamilyProperties,
                ),
            >(gipa, self.instance, b"vkGetPhysicalDeviceQueueFamilyProperties\0") else { return false };
            let Some(get_surf_sup) = load_inst::<
                unsafe extern "system" fn(
                    ac::VkPhysicalDevice,
                    u32,
                    ac::VkSurfaceKHR,
                    *mut ac::VkBool32,
                ) -> ac::VkResult,
            >(gipa, self.instance, b"vkGetPhysicalDeviceSurfaceSupportKHR\0") else { return false };
            let Some(get_win32_pres) = load_inst::<
                unsafe extern "system" fn(ac::VkPhysicalDevice, u32) -> ac::VkBool32,
            >(gipa, self.instance, b"vkGetPhysicalDeviceWin32PresentationSupportKHR\0") else { return false };
            let Some(get_feat2) = load_inst::<
                unsafe extern "system" fn(ac::VkPhysicalDevice, *mut ac::VkPhysicalDeviceFeatures2),
            >(gipa, self.instance, b"vkGetPhysicalDeviceFeatures2\0") else { return false };
            let Some(create_dev) = load_inst::<
                unsafe extern "system" fn(
                    ac::VkPhysicalDevice,
                    *const ac::VkDeviceCreateInfo,
                    *const c_void,
                    *mut ac::VkDevice,
                ) -> ac::VkResult,
            >(gipa, self.instance, b"vkCreateDevice\0") else { return false };
            let Some(gdpa) = load_inst::<ac::PfnVkGetDeviceProcAddr>(
                gipa,
                self.instance,
                b"vkGetDeviceProcAddr\0",
            ) else { return false };
            self.gdpa = Some(gdpa);

            let mut count = 0u32;
            get_queues(self.physical, &mut count, null_mut());
            if count == 0 || count as usize > MAX_QUEUE_FAMILIES {
                return false;
            }
            let mut families = [ac::VkQueueFamilyProperties::default(); MAX_QUEUE_FAMILIES];
            get_queues(self.physical, &mut count, families.as_mut_ptr());
            let mut found = false;
            for i in 0..count {
                let mut supported = 0u32;
                if !vk_ok(
                    get_surf_sup(self.physical, i, self.surface, &mut supported),
                    "vkGetPhysicalDeviceSurfaceSupportKHR",
                ) {
                    return false;
                }
                if families[i as usize].queueCount != 0
                    && (families[i as usize].queueFlags & VK_QUEUE_GRAPHICS_BIT) != 0
                    && supported != 0
                    && get_win32_pres(self.physical, i) != 0
                {
                    self.family = i;
                    found = true;
                    break;
                }
            }
            if !found {
                println!("FAIL: no graphics queue supports this real Win32 surface");
                return false;
            }

            let mut maint = ac::VkPhysicalDeviceSwapchainMaintenance1FeaturesKHR::default();
            let mut feat2 = ac::VkPhysicalDeviceFeatures2::default();
            feat2.pNext = (&mut maint as *mut ac::VkPhysicalDeviceSwapchainMaintenance1FeaturesKHR).cast();
            get_feat2(self.physical, &mut feat2);
            if maint.swapchainMaintenance1 == 0 {
                println!("FAIL: actual swapchain maintenance feature is required for safe presentation-fence ownership");
                return false;
            }
            let priority = 1.0f32;
            let qreq = ac::VkDeviceQueueCreateInfo {
                sType: VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
                pNext: null(),
                flags: 0,
                queueFamilyIndex: self.family,
                queueCount: 1,
                pQueuePriorities: &priority,
            };
            let dexts = [
                VK_KHR_SWAPCHAIN_EXTENSION_NAME.as_ptr(),
                VK_KHR_SWAPCHAIN_MAINTENANCE_1_EXTENSION_NAME.as_ptr(),
            ];
            let dreq = ac::VkDeviceCreateInfo {
                sType: VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
                pNext: (&maint as *const ac::VkPhysicalDeviceSwapchainMaintenance1FeaturesKHR).cast(),
                flags: 0,
                queueCreateInfoCount: 1,
                pQueueCreateInfos: &qreq,
                enabledLayerCount: 0,
                ppEnabledLayerNames: null(),
                enabledExtensionCount: dexts.len() as u32,
                ppEnabledExtensionNames: dexts.as_ptr(),
                pEnabledFeatures: null(),
            };
            if !vk_ok(create_dev(self.physical, &dreq, null(), &mut self.device), "vkCreateDevice") {
                return false;
            }
            let Some(get_q2) = load_dev::<
                unsafe extern "system" fn(
                    ac::VkDevice,
                    *const ac::VkDeviceQueueInfo2,
                    *mut ac::VkQueue,
                ),
            >(gdpa, self.device, b"vkGetDeviceQueue2\0") else { return false };
            let qi2 = ac::VkDeviceQueueInfo2 {
                sType: VK_STRUCTURE_TYPE_DEVICE_QUEUE_INFO_2,
                pNext: null(),
                flags: 0,
                queueFamilyIndex: self.family,
                queueIndex: 0,
            };
            get_q2(self.device, &qi2, &mut self.queue);
            if self.queue.is_null() {
                return false;
            }
            let _ = sys::ShowWindow(self.window, SW_SHOWNOACTIVATE);
            if sys::SetWindowPos(
                self.window,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            ) == 0
            {
                return false;
            }
            pump_messages()
        }
    }

    fn create_swapchain(&mut self) -> bool {
        unsafe {
            let (Some(gipa), Some(gdpa)) = (self.gipa, self.gdpa) else { return false };
            let Some(get_caps) = load_inst::<
                unsafe extern "system" fn(
                    ac::VkPhysicalDevice,
                    ac::VkSurfaceKHR,
                    *mut ac::VkSurfaceCapabilitiesKHR,
                ) -> ac::VkResult,
            >(gipa, self.instance, b"vkGetPhysicalDeviceSurfaceCapabilitiesKHR\0") else { return false };
            let Some(get_fmts) = load_inst::<
                unsafe extern "system" fn(
                    ac::VkPhysicalDevice,
                    ac::VkSurfaceKHR,
                    *mut u32,
                    *mut ac::VkSurfaceFormatKHR,
                ) -> ac::VkResult,
            >(gipa, self.instance, b"vkGetPhysicalDeviceSurfaceFormatsKHR\0") else { return false };

            let mut caps = ac::VkSurfaceCapabilitiesKHR::default();
            if !vk_ok(
                get_caps(self.physical, self.surface, &mut caps),
                "vkGetPhysicalDeviceSurfaceCapabilitiesKHR",
            ) {
                return false;
            }
            if (caps.supportedUsageFlags & VK_IMAGE_USAGE_TRANSFER_DST_BIT) == 0
                || (caps.supportedCompositeAlpha & VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR) == 0
                || caps.minImageCount == 0
                || caps.minImageCount as usize > MAX_SWAPCHAIN_IMAGES
            {
                return false;
            }
            let mut count = 0u32;
            if !vk_ok(
                get_fmts(self.physical, self.surface, &mut count, null_mut()),
                "vkGetPhysicalDeviceSurfaceFormatsKHR",
            ) || count == 0
                || count as usize > MAX_SURFACE_FORMATS
            {
                return false;
            }
            let mut fmts = [ac::VkSurfaceFormatKHR::default(); MAX_SURFACE_FORMATS];
            if !vk_ok(
                get_fmts(self.physical, self.surface, &mut count, fmts.as_mut_ptr()),
                "vkGetPhysicalDeviceSurfaceFormatsKHR",
            ) {
                return false;
            }
            let Some(fmt) = fmts[..count as usize].iter().find(|f| {
                (f.format == VK_FORMAT_B8G8R8A8_UNORM || f.format == VK_FORMAT_UNDEFINED)
                    && f.colorSpace == VK_COLOR_SPACE_SRGB_NONLINEAR_KHR
            }) else {
                println!("FAIL: BGRA8 UNORM surface required for exact observed pixel checks");
                return false;
            };
            self.extent = caps.currentExtent;
            if self.extent.width == u32::MAX {
                self.extent = ac::VkExtent2D {
                    width: self.width.clamp(caps.minImageExtent.width, caps.maxImageExtent.width),
                    height: self.height.clamp(caps.minImageExtent.height, caps.maxImageExtent.height),
                };
            }
            if self.extent.width < MINIMUM_OBSERVABLE_EXTENT
                || self.extent.height < MINIMUM_OBSERVABLE_EXTENT
                || self.extent.width > self.width
                || self.extent.height > self.height
            {
                return false;
            }
            let mut min_images = if (caps.minImageCount as usize) < MAX_SWAPCHAIN_IMAGES {
                caps.minImageCount + 1
            } else {
                caps.minImageCount
            };
            if caps.maxImageCount != 0 && min_images > caps.maxImageCount {
                min_images = caps.maxImageCount;
            }

            let Some(create_sc) = load_dev::<
                unsafe extern "system" fn(
                    ac::VkDevice,
                    *const ac::VkSwapchainCreateInfoKHR,
                    *const c_void,
                    *mut ac::VkSwapchainKHR,
                ) -> ac::VkResult,
            >(gdpa, self.device, b"vkCreateSwapchainKHR\0") else { return false };
            let Some(get_sc_imgs) = load_dev::<
                unsafe extern "system" fn(
                    ac::VkDevice,
                    ac::VkSwapchainKHR,
                    *mut u32,
                    *mut ac::VkImage,
                ) -> ac::VkResult,
            >(gdpa, self.device, b"vkGetSwapchainImagesKHR\0") else { return false };
            let Some(create_sem) = load_dev::<
                unsafe extern "system" fn(
                    ac::VkDevice,
                    *const ac::VkSemaphoreCreateInfo,
                    *const c_void,
                    *mut ac::VkSemaphore,
                ) -> ac::VkResult,
            >(gdpa, self.device, b"vkCreateSemaphore\0") else { return false };
            let Some(create_fence) = load_dev::<
                unsafe extern "system" fn(
                    ac::VkDevice,
                    *const ac::VkFenceCreateInfo,
                    *const c_void,
                    *mut ac::VkFence,
                ) -> ac::VkResult,
            >(gdpa, self.device, b"vkCreateFence\0") else { return false };
            let Some(create_pool) = load_dev::<
                unsafe extern "system" fn(
                    ac::VkDevice,
                    *const ac::VkCommandPoolCreateInfo,
                    *const c_void,
                    *mut ac::VkCommandPool,
                ) -> ac::VkResult,
            >(gdpa, self.device, b"vkCreateCommandPool\0") else { return false };
            let Some(alloc_cmds) = load_dev::<
                unsafe extern "system" fn(
                    ac::VkDevice,
                    *const ac::VkCommandBufferAllocateInfo,
                    *mut ac::VkCommandBuffer,
                ) -> ac::VkResult,
            >(gdpa, self.device, b"vkAllocateCommandBuffers\0") else { return false };

            let sc_req = ac::VkSwapchainCreateInfoKHR {
                sType: VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR,
                pNext: null(),
                flags: 0,
                surface: self.surface,
                minImageCount: min_images,
                imageFormat: VK_FORMAT_B8G8R8A8_UNORM,
                imageColorSpace: fmt.colorSpace,
                imageExtent: self.extent,
                imageArrayLayers: 1,
                imageUsage: VK_IMAGE_USAGE_TRANSFER_DST_BIT,
                imageSharingMode: VK_SHARING_MODE_EXCLUSIVE,
                queueFamilyIndexCount: 0,
                pQueueFamilyIndices: null(),
                preTransform: caps.currentTransform,
                compositeAlpha: VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR,
                presentMode: VK_PRESENT_MODE_FIFO_KHR,
                clipped: VK_TRUE,
                oldSwapchain: 0,
            };
            if !vk_ok(create_sc(self.device, &sc_req, null(), &mut self.swapchain), "vkCreateSwapchainKHR") {
                return false;
            }
            if !vk_ok(
                get_sc_imgs(self.device, self.swapchain, &mut self.image_count, null_mut()),
                "vkGetSwapchainImagesKHR",
            ) || self.image_count == 0
                || self.image_count as usize > MAX_SWAPCHAIN_IMAGES
            {
                return false;
            }
            if !vk_ok(
                get_sc_imgs(self.device, self.swapchain, &mut self.image_count, self.images.as_mut_ptr()),
                "vkGetSwapchainImagesKHR",
            ) {
                return false;
            }
            let sem_ci = ac::VkSemaphoreCreateInfo {
                sType: VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO,
                pNext: null(),
                flags: 0,
            };
            if !vk_ok(create_sem(self.device, &sem_ci, null(), &mut self.acquired), "vkCreateSemaphore acquire") {
                return false;
            }
            for i in 0..self.image_count as usize {
                if !vk_ok(
                    create_sem(self.device, &sem_ci, null(), &mut self.presented[i]),
                    "vkCreateSemaphore present",
                ) {
                    return false;
                }
            }
            let fence_ci = ac::VkFenceCreateInfo {
                sType: VK_STRUCTURE_TYPE_FENCE_CREATE_INFO,
                pNext: null(),
                flags: 0,
            };
            if !vk_ok(create_fence(self.device, &fence_ci, null(), &mut self.fence), "vkCreateFence")
                || !vk_ok(
                    create_fence(self.device, &fence_ci, null(), &mut self.present_fence),
                    "vkCreateFence present",
                )
            {
                return false;
            }
            let pool_ci = ac::VkCommandPoolCreateInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
                pNext: null(),
                flags: VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT,
                queueFamilyIndex: self.family,
            };
            if !vk_ok(create_pool(self.device, &pool_ci, null(), &mut self.pool), "vkCreateCommandPool") {
                return false;
            }
            let alloc = ac::VkCommandBufferAllocateInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                pNext: null(),
                commandPool: self.pool,
                level: VK_COMMAND_BUFFER_LEVEL_PRIMARY,
                commandBufferCount: 1,
            };
            vk_ok(alloc_cmds(self.device, &alloc, &mut self.command), "vkAllocateCommandBuffers")
        }
    }

    fn frame(&mut self, number: u32) -> bool {
        let timing_idx = if !self.timings.is_empty() && self.samples < self.target_samples {
            Some(self.samples as usize)
        } else {
            None
        };
        let mut started = 0i64;
        if timing_idx.is_some() {
            let Some(now) = qpc_now() else { return false };
            started = now;
        }
        let mut prev = started;

        if !pump_messages() || (timing_idx.is_some() && !self.move_benchmark_window()) {
            return false;
        }
        if let Some(ti) = timing_idx {
            let Some(d) = elapsed_qpc(&mut prev) else { return false };
            self.timings[ti][M_MOVE_AND_MSG] = d;
        }

        unsafe {
            let Some(gdpa) = self.gdpa else { return false };
            macro_rules! dfn {
                ($name:literal, $ty:ty) => {
                    match load_dev::<$ty>(gdpa, self.device, $name) {
                        Some(f) => f,
                        None => return false,
                    }
                };
            }
            let acquire = dfn!(b"vkAcquireNextImageKHR\0", unsafe extern "system" fn(ac::VkDevice, ac::VkSwapchainKHR, u64, ac::VkSemaphore, ac::VkFence, *mut u32) -> ac::VkResult);
            let reset_fences = dfn!(b"vkResetFences\0", unsafe extern "system" fn(ac::VkDevice, u32, *const ac::VkFence) -> ac::VkResult);
            let reset_cmd = dfn!(b"vkResetCommandBuffer\0", unsafe extern "system" fn(ac::VkCommandBuffer, ac::VkFlags) -> ac::VkResult);
            let begin_cmd = dfn!(b"vkBeginCommandBuffer\0", unsafe extern "system" fn(ac::VkCommandBuffer, *const ac::VkCommandBufferBeginInfo) -> ac::VkResult);
            let end_cmd = dfn!(b"vkEndCommandBuffer\0", unsafe extern "system" fn(ac::VkCommandBuffer) -> ac::VkResult);
            let cmd_barrier = dfn!(b"vkCmdPipelineBarrier\0", unsafe extern "system" fn(ac::VkCommandBuffer, ac::VkFlags, ac::VkFlags, ac::VkFlags, u32, *const c_void, u32, *const ac::VkBufferMemoryBarrier, u32, *const ac::VkImageMemoryBarrier));
            let cmd_clear = dfn!(b"vkCmdClearColorImage\0", unsafe extern "system" fn(ac::VkCommandBuffer, ac::VkImage, u32, *const ac::VkClearColorValue, u32, *const ac::VkImageSubresourceRange));
            let queue_submit = dfn!(b"vkQueueSubmit\0", unsafe extern "system" fn(ac::VkQueue, u32, *const ac::VkSubmitInfo, ac::VkFence) -> ac::VkResult);
            let queue_present = dfn!(b"vkQueuePresentKHR\0", unsafe extern "system" fn(ac::VkQueue, *const ac::VkPresentInfoKHR) -> ac::VkResult);
            let wait_fences = dfn!(b"vkWaitForFences\0", unsafe extern "system" fn(ac::VkDevice, u32, *const ac::VkFence, ac::VkBool32, u64) -> ac::VkResult);
            let queue_idle = dfn!(b"vkQueueWaitIdle\0", unsafe extern "system" fn(ac::VkQueue) -> ac::VkResult);

            let mut image = 0u32;
            if !vk_ok(
                acquire(self.device, self.swapchain, GPU_TIMEOUT_NS, self.acquired, 0, &mut image),
                "vkAcquireNextImageKHR",
            ) || image >= self.image_count
            {
                return false;
            }
            self.acquired_wait_pending = true;
            if let Some(ti) = timing_idx {
                let Some(d) = elapsed_qpc(&mut prev) else { return false };
                self.timings[ti][M_ACQUIRE] = d;
            }
            if !vk_ok(reset_fences(self.device, 1, &self.fence), "vkResetFences")
                || !vk_ok(reset_fences(self.device, 1, &self.present_fence), "vkResetFences present")
                || !vk_ok(reset_cmd(self.command, 0), "vkResetCommandBuffer")
            {
                return false;
            }
            let begin = ac::VkCommandBufferBeginInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                pNext: null(),
                flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
                pInheritanceInfo: null(),
            };
            if !vk_ok(begin_cmd(self.command, &begin), "vkBeginCommandBuffer") {
                return false;
            }
            let range = ac::VkImageSubresourceRange {
                aspectMask: VK_IMAGE_ASPECT_COLOR_BIT,
                baseMipLevel: 0,
                levelCount: 1,
                baseArrayLayer: 0,
                layerCount: 1,
            };
            let mut barrier = ac::VkImageMemoryBarrier {
                sType: VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
                pNext: null(),
                srcAccessMask: 0,
                dstAccessMask: VK_ACCESS_TRANSFER_WRITE_BIT,
                oldLayout: if self.initialized[image as usize] {
                    VK_IMAGE_LAYOUT_PRESENT_SRC_KHR
                } else {
                    VK_IMAGE_LAYOUT_UNDEFINED
                },
                newLayout: VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                srcQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
                dstQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
                image: self.images[image as usize],
                subresourceRange: range,
            };
            cmd_barrier(
                self.command,
                VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,
                VK_PIPELINE_STAGE_TRANSFER_BIT,
                0,
                0,
                null(),
                0,
                null(),
                1,
                &barrier,
            );
            let rgb = FRAME_RGB[(number as usize) % FRAME_RGB.len()];
            let color = ac::VkClearColorValue {
                float32: [rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0, 1.0],
            };
            cmd_clear(
                self.command,
                self.images[image as usize],
                VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                &color,
                1,
                &range,
            );
            barrier.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
            barrier.newLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
            barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
            barrier.dstAccessMask = 0;
            cmd_barrier(
                self.command,
                VK_PIPELINE_STAGE_TRANSFER_BIT,
                VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,
                0,
                0,
                null(),
                0,
                null(),
                1,
                &barrier,
            );
            if !vk_ok(end_cmd(self.command), "vkEndCommandBuffer") {
                return false;
            }
            let wait_stage = VK_PIPELINE_STAGE_TRANSFER_BIT;
            let submit = ac::VkSubmitInfo {
                sType: VK_STRUCTURE_TYPE_SUBMIT_INFO,
                pNext: null(),
                waitSemaphoreCount: 1,
                pWaitSemaphores: &self.acquired,
                pWaitDstStageMask: &wait_stage,
                commandBufferCount: 1,
                pCommandBuffers: &self.command,
                signalSemaphoreCount: 1,
                pSignalSemaphores: &self.presented[image as usize],
            };
            if let Some(ti) = timing_idx {
                let Some(d) = elapsed_qpc(&mut prev) else { return false };
                self.timings[ti][M_RECORD] = d;
            }
            if !vk_ok(queue_submit(self.queue, 1, &submit, self.fence), "vkQueueSubmit") {
                return false;
            }
            self.acquired_wait_pending = false;
            if let Some(ti) = timing_idx {
                let Some(d) = elapsed_qpc(&mut prev) else { return false };
                self.timings[ti][M_SUBMIT] = d;
            }
            self.initialized[image as usize] = true;
            let pres_fence_info = ac::VkSwapchainPresentFenceInfoKHR {
                sType: VK_STRUCTURE_TYPE_SWAPCHAIN_PRESENT_FENCE_INFO_KHR,
                pNext: null(),
                swapchainCount: 1,
                pFences: &self.present_fence,
            };
            let mut per_sc = VK_NOT_READY;
            let pres_info = ac::VkPresentInfoKHR {
                sType: VK_STRUCTURE_TYPE_PRESENT_INFO_KHR,
                pNext: (&pres_fence_info as *const ac::VkSwapchainPresentFenceInfoKHR).cast(),
                waitSemaphoreCount: 1,
                pWaitSemaphores: &self.presented[image as usize],
                swapchainCount: 1,
                pSwapchains: &self.swapchain,
                pImageIndices: &image,
                pResults: &mut per_sc,
            };
            self.present_fence_pending = true;
            if !vk_ok(queue_present(self.queue, &pres_info), "vkQueuePresentKHR")
                || !vk_ok(per_sc, "per-swapchain presentation")
            {
                return false;
            }
            if let Some(ti) = timing_idx {
                let Some(d) = elapsed_qpc(&mut prev) else { return false };
                self.timings[ti][M_PRESENT] = d;
            }
            if !vk_ok(wait_fences(self.device, 1, &self.fence, VK_TRUE, GPU_TIMEOUT_NS), "vkWaitForFences") {
                return false;
            }
            if let Some(ti) = timing_idx {
                let Some(d) = elapsed_qpc(&mut prev) else { return false };
                self.timings[ti][M_WAIT_RENDER] = d;
            }
            if !vk_ok(
                wait_fences(self.device, 1, &self.present_fence, VK_TRUE, GPU_TIMEOUT_NS),
                "vkWaitForFences present",
            ) {
                return false;
            }
            self.present_fence_pending = false;
            if let Some(ti) = timing_idx {
                let Some(d) = elapsed_qpc(&mut prev) else { return false };
                self.timings[ti][M_WAIT_PRESENT] = d;
            }
            if (timing_idx.is_none() || !self.skip_queue_idle)
                && !vk_ok(queue_idle(self.queue), "vkQueueWaitIdle")
            {
                return false;
            }
            if let Some(ti) = timing_idx {
                let Some(d) = elapsed_qpc(&mut prev) else { return false };
                self.timings[ti][M_QUEUE_IDLE] = d;
            }
        }

        if (timing_idx.is_none() || !self.steady || self.samples + 1 == self.target_samples)
            && !self.observe(number, true, false, timing_idx.is_some())
        {
            return false;
        }
        self.completed_frames += 1;
        if let Some(ti) = timing_idx {
            let Some(d) = elapsed_qpc(&mut prev) else { return false };
            self.timings[ti][M_PIXEL_OBS] = d;
            self.timings[ti][M_COMPLETE] = prev - started;
            self.timings[ti][M_INTERVAL] = prev - self.previous_completion;
            if self.timings[ti][M_INTERVAL] > self.frequency / BENCHMARK_REFRESH_HZ {
                self.missed_deadlines += 1;
            }
            self.previous_completion = prev;
            self.samples += 1;
        }
        true
    }

    fn cleanup(&mut self) -> bool {
        self.phase_channel.close();
        let mut drained = true;
        unsafe {
            if !self.device.is_null() {
                if let Some(gdpa) = self.gdpa {
                    if self.acquired_wait_pending {
                        if let Some(submit) = load_dev::<
                            unsafe extern "system" fn(
                                ac::VkQueue,
                                u32,
                                *const ac::VkSubmitInfo,
                                ac::VkFence,
                            ) -> ac::VkResult,
                        >(gdpa, self.device, b"vkQueueSubmit\0")
                        {
                            let stage = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
                            let consume = ac::VkSubmitInfo {
                                sType: VK_STRUCTURE_TYPE_SUBMIT_INFO,
                                pNext: null(),
                                waitSemaphoreCount: 1,
                                pWaitSemaphores: &self.acquired,
                                pWaitDstStageMask: &stage,
                                commandBufferCount: 0,
                                pCommandBuffers: null(),
                                signalSemaphoreCount: 0,
                                pSignalSemaphores: null(),
                            };
                            let r = submit(self.queue, 1, &consume, 0);
                            if r != VK_SUCCESS && r != VK_ERROR_DEVICE_LOST {
                                println!("FAIL: acquired semaphore ownership remains retained for process cleanup");
                                return false;
                            }
                            self.acquired_wait_pending = false;
                        }
                    }
                    if self.present_fence_pending {
                        if let Some(wait) = load_dev::<
                            unsafe extern "system" fn(
                                ac::VkDevice,
                                u32,
                                *const ac::VkFence,
                                ac::VkBool32,
                                u64,
                            ) -> ac::VkResult,
                        >(gdpa, self.device, b"vkWaitForFences\0")
                        {
                            let r = wait(self.device, 1, &self.present_fence, VK_TRUE, GPU_TIMEOUT_NS);
                            if r != VK_SUCCESS && r != VK_ERROR_DEVICE_LOST {
                                println!("FAIL: presentation resources remain retained for process cleanup");
                                return false;
                            }
                            self.present_fence_pending = false;
                        }
                    }
                    let idle = load_dev::<unsafe extern "system" fn(ac::VkDevice) -> ac::VkResult>(
                        gdpa,
                        self.device,
                        b"vkDeviceWaitIdle\0",
                    )
                    .map(|f| f(self.device))
                    .unwrap_or(VK_ERROR_INITIALIZATION_FAILED);
                    drained = idle == VK_SUCCESS;
                    if idle != VK_SUCCESS && idle != VK_ERROR_DEVICE_LOST {
                        println!("FAIL: device work did not drain; process termination owns retained handles");
                        return false;
                    }
                    if let Some(dsem) = load_dev::<
                        unsafe extern "system" fn(ac::VkDevice, ac::VkSemaphore, *const c_void),
                    >(gdpa, self.device, b"vkDestroySemaphore\0")
                    {
                        if self.acquired != 0 {
                            dsem(self.device, self.acquired, null());
                        }
                        for sem in self.presented {
                            if sem != 0 {
                                dsem(self.device, sem, null());
                            }
                        }
                    }
                    if let Some(dfence) = load_dev::<
                        unsafe extern "system" fn(ac::VkDevice, ac::VkFence, *const c_void),
                    >(gdpa, self.device, b"vkDestroyFence\0")
                    {
                        if self.fence != 0 {
                            dfence(self.device, self.fence, null());
                        }
                        if self.present_fence != 0 {
                            dfence(self.device, self.present_fence, null());
                        }
                    }
                    if self.pool != 0 {
                        if let Some(dpool) = load_dev::<
                            unsafe extern "system" fn(ac::VkDevice, ac::VkCommandPool, *const c_void),
                        >(gdpa, self.device, b"vkDestroyCommandPool\0")
                        {
                            dpool(self.device, self.pool, null());
                        }
                    }
                    if self.swapchain != 0 {
                        if let Some(dsc) = load_dev::<
                            unsafe extern "system" fn(ac::VkDevice, ac::VkSwapchainKHR, *const c_void),
                        >(gdpa, self.device, b"vkDestroySwapchainKHR\0")
                        {
                            dsc(self.device, self.swapchain, null());
                        }
                    }
                    if let Some(ddev) = load_dev::<unsafe extern "system" fn(ac::VkDevice, *const c_void)>(
                        gdpa,
                        self.device,
                        b"vkDestroyDevice\0",
                    ) {
                        ddev(self.device, null());
                    }
                }
                self.device = VK_NULL_HANDLE_PTR;
            }
            if !self.instance.is_null() {
                if let Some(gipa) = self.gipa {
                    if self.surface != 0 {
                        if let Some(dsurf) = load_inst::<
                            unsafe extern "system" fn(ac::VkInstance, ac::VkSurfaceKHR, *const c_void),
                        >(gipa, self.instance, b"vkDestroySurfaceKHR\0")
                        {
                            dsurf(self.instance, self.surface, null());
                        }
                    }
                    if let Some(dinst) = load_inst::<
                        unsafe extern "system" fn(ac::VkInstance, *const c_void),
                    >(gipa, self.instance, b"vkDestroyInstance\0")
                    {
                        dinst(self.instance, null());
                    }
                }
            }
            if !self.window.is_null() && sys::IsWindow(self.window) != 0 {
                drained = (sys::DestroyWindow(self.window) != 0) && drained;
            }
            if self.window_class != 0 {
                let cls_w = to_wide(WINDOW_CLASS);
                drained = (sys::UnregisterClassW(cls_w.as_ptr(), self.application) != 0) && drained;
            }
            if !self.icd.is_null() {
                drained = (sys::FreeLibrary(self.icd) != 0) && drained;
            }
            if !self.loader.is_null() {
                drained = (sys::FreeLibrary(self.loader) != 0) && drained;
            }
        }
        drained
    }
}

fn main() {
    let dpi = unsafe { sys::SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 };
    let mut test = Presentation::default();
    let mut passed = dpi && test.configure();

    if test.benchmark {
        println!("BENCHMARK_STAGE initialization");
    }
    passed = passed && test.initialize();
    if !dpi {
        println!("FAIL: physical-pixel DPI awareness could not be established");
    }
    if passed {
        if test.benchmark {
            println!("BENCHMARK_STAGE warmup");
        }
        for frame in 0..FRAME_COUNT {
            if !test.frame(frame) {
                passed = false;
                break;
            }
        }
    }
    if passed && test.benchmark {
        passed = test.static_probe() && test.phase_channel.begin() && test.begin_benchmark();
        if passed {
            println!("BENCHMARK_STAGE measured_frames");
        }
        for frame in 0..test.target_samples {
            if !passed {
                break;
            }
            passed = test.frame(FRAME_COUNT + frame);
            if passed {
                test.print_progress();
            }
        }
        test.summarize_benchmark();
        if test.phase_channel.started {
            passed = test.phase_channel.end() && passed;
        }
    }
    if test.benchmark {
        println!("BENCHMARK_STAGE cleanup");
    }
    let cleaned = test.cleanup();
    let expected = FRAME_COUNT + if test.benchmark { test.target_samples } else { 0 };
    let expected_observed = FRAME_COUNT
        + if test.benchmark {
            if test.steady { 1 } else { test.target_samples }
        } else {
            0
        };
    passed = passed
        && cleaned
        && test.completed_frames == expected
        && test.observed_frames == expected_observed
        && (!test.benchmark || test.samples == test.target_samples);

    println!(
        "{{\"native_guest_vulkan_present_verified\":{passed},\"frames_observed\":{},\"frames_completed\":{},\"cleanup_completed\":{cleaned}{}}}",
        test.observed_frames,
        test.completed_frames,
        test.format_benchmark_json(),
    );
    if !passed {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn benchmark_summary_and_json_formatting_work_deterministically() {
        let mut p = Presentation::default();
        p.benchmark = true;
        p.frequency = 10_000_000;
        p.target_samples = 4;
        p.benchmark_started = 1_000_000;
        p.previous_completion = 1_666_667;
        p.timings = vec![[166_667; METRIC_COUNT]; 4];
        p.samples = 4;
        p.summarize_benchmark();
        let json = p.format_benchmark_json();
        assert!(json.contains("\"completed_samples\":4"));
        assert!(json.contains("\"frame_completion_interval\""));
        assert!(json.contains("\"static_pixel_probe\""));
    }
}
