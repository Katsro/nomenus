//! nomenus —— 最小 Android 宿主。
//!
//! Java 侧只提供一个全屏 `SurfaceView` 的 Surface；窗口、Vulkan 实例、
//! 交换链、渲染循环全部在这里（ash）。
//!
//! 屏幕上播放的是随时间变化的清屏色，用来证明
//! 「Java Surface → ANativeWindow → VkSurfaceKHR → 上屏」整条链路是通的。

#![allow(non_snake_case)]

use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ash::vk;
use jni::objects::{JClass, JObject};
use jni::sys::jobject;
use jni::JNIEnv;

#[link(name = "android")]
extern "C" {
    fn ANativeWindow_fromSurface(env: *mut c_void, surface: jobject) -> *mut c_void;
    fn ANativeWindow_release(window: *mut c_void);
}

#[link(name = "log")]
extern "C" {
    fn __android_log_print(prio: i32, tag: *const c_char, fmt: *const c_char, ...) -> i32;
}

const LOG_INFO: i32 = 4;
const LOG_ERROR: i32 = 6;

fn log(prio: i32, msg: &str) {
    let tag = c"nomenus";
    let fmt = c"%s";
    let body = CString::new(msg).unwrap_or_default();
    unsafe { __android_log_print(prio, tag.as_ptr(), fmt.as_ptr(), body.as_ptr()) };
}

macro_rules! logi {
    ($($t:tt)*) => { log(LOG_INFO, &format!($($t)*)) };
}
macro_rules! loge {
    ($($t:tt)*) => { log(LOG_ERROR, &format!($($t)*)) };
}

// ---------------------------------------------------------------- 控制通道

enum Cmd {
    Resize(u32, u32),
    Quit,
}

struct Ctl {
    tx: Sender<Cmd>,
    handle: JoinHandle<()>,
}

static CTL: Mutex<Option<Ctl>> = Mutex::new(None);

fn stop(ctl: Ctl) {
    let _ = ctl.tx.send(Cmd::Quit);
    let _ = ctl.handle.join();
}

// ---------------------------------------------------------------- JNI 入口

#[no_mangle]
pub extern "system" fn Java_com_nomenus_MainActivity_nativeSurfaceCreated(
    env: JNIEnv,
    _class: JClass,
    surface: JObject,
    width: i32,
    height: i32,
) {
    let mut guard = CTL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = guard.take() {
        stop(old);
    }

    let win = unsafe { ANativeWindow_fromSurface(env.get_raw() as *mut c_void, surface.as_raw()) };
    if win.is_null() {
        loge!("ANativeWindow_fromSurface 返回空指针");
        return;
    }

    let (w, h) = (width.max(1) as u32, height.max(1) as u32);
    let win_addr = win as usize;
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::Builder::new()
        .name("nomenus-vk".into())
        .spawn(move || {
            let win = win_addr as *mut c_void;
            let _window = WindowGuard(win);
            match Renderer::new(win, w, h) {
                Ok(mut r) => {
                    let (st, sl, sb, sr) = safe_area();
                    logi!("Vulkan 就绪，安全区 {st}/{sl}/{sb}/{sr}，开始出帧");
                    r.run(rx);
                }
                Err(e) => loge!("Vulkan 初始化失败: {e}"),
            }
        })
        .expect("spawn render thread");

    *guard = Some(Ctl { tx, handle });
}

#[no_mangle]
pub extern "system" fn Java_com_nomenus_MainActivity_nativeSurfaceChanged(
    _env: JNIEnv,
    _class: JClass,
    width: i32,
    height: i32,
) {
    let guard = CTL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ctl) = guard.as_ref() {
        let _ = ctl.tx.send(Cmd::Resize(width.max(1) as u32, height.max(1) as u32));
    }
}

#[no_mangle]
pub extern "system" fn Java_com_nomenus_MainActivity_nativeSurfaceDestroyed(
    _env: JNIEnv,
    _class: JClass,
) {
    let ctl = CTL.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(ctl) = ctl {
        stop(ctl);
    }
}

// ---------------------------------------------------------------- 安全区

/// 屏幕被刘海 / 状态栏 / 导航栏吃掉的部分，单位 px。
///
/// Surface 现在铺满物理屏幕，被挖掉的那块由 Java 侧量出来喂到这里，
/// 渲染层要把重要 UI 避开它。
pub struct SafeArea {
    v: [AtomicI32; 4], // top, left, bottom, right
}

impl SafeArea {
    const fn new() -> Self {
        Self {
            v: [const { AtomicI32::new(0) }; 4],
        }
    }

    fn set(&self, top: i32, left: i32, bottom: i32, right: i32) {
        self.v[0].store(top, Ordering::Relaxed);
        self.v[1].store(left, Ordering::Relaxed);
        self.v[2].store(bottom, Ordering::Relaxed);
        self.v[3].store(right, Ordering::Relaxed);
    }

    /// (top, left, bottom, right)
    pub fn get(&self) -> (i32, i32, i32, i32) {
        (
            self.v[0].load(Ordering::Relaxed),
            self.v[1].load(Ordering::Relaxed),
            self.v[2].load(Ordering::Relaxed),
            self.v[3].load(Ordering::Relaxed),
        )
    }
}

static SAFE_AREA: SafeArea = SafeArea::new();

/// 给渲染代码用：当前安全区。
pub fn safe_area() -> (i32, i32, i32, i32) {
    SAFE_AREA.get()
}

#[no_mangle]
pub extern "system" fn Java_com_nomenus_MainActivity_nativeSafeAreaChanged(
    _env: JNIEnv,
    _class: JClass,
    top: i32,
    left: i32,
    bottom: i32,
    right: i32,
) {
    SAFE_AREA.set(top, left, bottom, right);
    logi!("安全区 top={top} left={left} bottom={bottom} right={right}");
}

struct WindowGuard(*mut c_void);

impl Drop for WindowGuard {
    fn drop(&mut self) {
        unsafe { ANativeWindow_release(self.0) };
    }
}

// ---------------------------------------------------------------- 交换链

struct Chain {
    loader: ash::khr::swapchain::Device,
    swapchain: vk::SwapchainKHR,
    extent: vk::Extent2D,
    views: Vec<vk::ImageView>,
    framebuffers: Vec<vk::Framebuffer>,
}

impl Chain {
    #[allow(clippy::too_many_arguments)]
    fn create(
        device: &ash::Device,
        physical: vk::PhysicalDevice,
        surface_loader: &ash::khr::surface::Instance,
        surface: vk::SurfaceKHR,
        instance: &ash::Instance,
        render_pass: vk::RenderPass,
        format: vk::Format,
        want: Option<vk::Extent2D>,
        old: Option<vk::SwapchainKHR>,
    ) -> Result<Self, String> {
        unsafe {
            let caps = surface_loader
                .get_physical_device_surface_capabilities(physical, surface)
                .map_err(|e| format!("surface_capabilities: {e:?}"))?;

            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                let w = want.map(|e| e.width).unwrap_or(caps.min_image_extent.width);
                let h = want
                    .map(|e| e.height)
                    .unwrap_or(caps.min_image_extent.height);
                vk::Extent2D {
                    width: w.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: h.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            };

            let mut count = caps.min_image_count + 1;
            if caps.max_image_count > 0 && count > caps.max_image_count {
                count = caps.max_image_count;
            }

            let composite = if caps
                .supported_composite_alpha
                .contains(vk::CompositeAlphaFlagsKHR::OPAQUE)
            {
                vk::CompositeAlphaFlagsKHR::OPAQUE
            } else {
                vk::CompositeAlphaFlagsKHR::INHERIT
            };

            let loader = ash::khr::swapchain::Device::new(instance, device);
            let info = vk::SwapchainCreateInfoKHR {
                surface,
                min_image_count: count,
                image_format: format,
                image_color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
                image_extent: extent,
                image_array_layers: 1,
                image_usage: vk::ImageUsageFlags::COLOR_ATTACHMENT,
                image_sharing_mode: vk::SharingMode::EXCLUSIVE,
                pre_transform: caps.current_transform,
                composite_alpha: composite,
                present_mode: vk::PresentModeKHR::FIFO,
                clipped: vk::TRUE,
                old_swapchain: old.unwrap_or(vk::SwapchainKHR::null()),
                ..Default::default()
            };
            let swapchain = loader
                .create_swapchain(&info, None)
                .map_err(|e| format!("create_swapchain: {e:?}"))?;

            let images = loader
                .get_swapchain_images(swapchain)
                .map_err(|e| format!("get_swapchain_images: {e:?}"))?;

            let mut views = Vec::with_capacity(images.len());
            for img in &images {
                let view = device
                    .create_image_view(
                        &vk::ImageViewCreateInfo {
                            image: *img,
                            view_type: vk::ImageViewType::TYPE_2D,
                            format,
                            components: vk::ComponentMapping::default(),
                            subresource_range: vk::ImageSubresourceRange {
                                aspect_mask: vk::ImageAspectFlags::COLOR,
                                base_mip_level: 0,
                                level_count: 1,
                                base_array_layer: 0,
                                layer_count: 1,
                            },
                            ..Default::default()
                        },
                        None,
                    )
                    .map_err(|e| format!("create_image_view: {e:?}"))?;
                views.push(view);
            }

            let mut framebuffers = Vec::with_capacity(views.len());
            for view in &views {
                let fb = device
                    .create_framebuffer(
                        &vk::FramebufferCreateInfo {
                            render_pass,
                            attachment_count: 1,
                            p_attachments: view,
                            width: extent.width,
                            height: extent.height,
                            layers: 1,
                            ..Default::default()
                        },
                        None,
                    )
                    .map_err(|e| format!("create_framebuffer: {e:?}"))?;
                framebuffers.push(fb);
            }

            Ok(Self {
                loader,
                swapchain,
                extent,
                views,
                framebuffers,
            })
        }
    }

    unsafe fn destroy(&mut self, device: &ash::Device) {
        for fb in self.framebuffers.drain(..) {
            device.destroy_framebuffer(fb, None);
        }
        for v in self.views.drain(..) {
            device.destroy_image_view(v, None);
        }
        if self.swapchain != vk::SwapchainKHR::null() {
            self.loader.destroy_swapchain(self.swapchain, None);
            self.swapchain = vk::SwapchainKHR::null();
        }
    }
}

// ---------------------------------------------------------------- 渲染器

struct Renderer {
    instance: ash::Instance,
    surface_loader: ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    physical: vk::PhysicalDevice,
    device: ash::Device,
    render_pass: vk::RenderPass,
    format: vk::Format,
    queue: vk::Queue,
    cmd_pool: vk::CommandPool,
    cmd_buf: vk::CommandBuffer,
    img_available: vk::Semaphore,
    render_done: vk::Semaphore,
    in_flight: vk::Fence,
    chain: Chain,
    want: Option<vk::Extent2D>,
    start: Instant,
}

impl Renderer {
    fn new(window: *mut c_void, w: u32, h: u32) -> Result<Self, String> {
        unsafe {
            let entry = ash::Entry::load().map_err(|e| format!("加载 libvulkan 失败: {e}"))?;

            let app_name = c"nomenus";
            let app_info = vk::ApplicationInfo {
                p_application_name: app_name.as_ptr(),
                application_version: 1,
                p_engine_name: app_name.as_ptr(),
                engine_version: 1,
                api_version: vk::make_api_version(0, 1, 1, 0),
                ..Default::default()
            };

            let exts: [*const c_char; 2] = [
                ash::khr::surface::NAME.as_ptr(),
                ash::khr::android_surface::NAME.as_ptr(),
            ];
            let instance = entry
                .create_instance(
                    &vk::InstanceCreateInfo {
                        p_application_info: &app_info,
                        enabled_extension_count: exts.len() as u32,
                        pp_enabled_extension_names: exts.as_ptr(),
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| format!("create_instance: {e:?}"))?;

            let surface_loader = ash::khr::surface::Instance::new(&entry, &instance);
            let android_loader = ash::khr::android_surface::Instance::new(&entry, &instance);
            let surface = android_loader
                .create_android_surface(
                    &vk::AndroidSurfaceCreateInfoKHR {
                        window: window as *mut vk::ANativeWindow,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| format!("create_android_surface: {e:?}"))?;

            let (physical, queue_family) = pick_device(&instance, &surface_loader, surface)?;

            let priorities = [1.0f32];
            let queue_info = [vk::DeviceQueueCreateInfo {
                queue_family_index: queue_family,
                queue_count: 1,
                p_queue_priorities: priorities.as_ptr(),
                ..Default::default()
            }];
            let dev_exts: [*const c_char; 1] = [ash::khr::swapchain::NAME.as_ptr()];
            let device = instance
                .create_device(
                    physical,
                    &vk::DeviceCreateInfo {
                        queue_create_info_count: 1,
                        p_queue_create_infos: queue_info.as_ptr(),
                        enabled_extension_count: 1,
                        pp_enabled_extension_names: dev_exts.as_ptr(),
                        p_enabled_features: std::ptr::null(),
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| format!("create_device: {e:?}"))?;

            let queue = device.get_device_queue(queue_family, 0);

            let format = pick_format(&surface_loader, physical, surface)?;
            let render_pass = create_render_pass(&device, format)?;

            let cmd_pool = device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo {
                        flags: vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER,
                        queue_family_index: queue_family,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(|e| format!("create_command_pool: {e:?}"))?;

            let cmd_buf = device
                .allocate_command_buffers(&vk::CommandBufferAllocateInfo {
                    command_pool: cmd_pool,
                    level: vk::CommandBufferLevel::PRIMARY,
                    command_buffer_count: 1,
                    ..Default::default()
                })
                .map_err(|e| format!("allocate_command_buffers: {e:?}"))?[0];

            let chain = Chain::create(
                &device,
                physical,
                &surface_loader,
                surface,
                &instance,
                render_pass,
                format,
                Some(vk::Extent2D {
                    width: w,
                    height: h,
                }),
                None,
            )?;

            let sem_info = vk::SemaphoreCreateInfo::default();
            let img_available = device.create_semaphore(&sem_info, None).map_err(vkfmt)?;
            let render_done = device.create_semaphore(&sem_info, None).map_err(vkfmt)?;
            let in_flight = device
                .create_fence(
                    &vk::FenceCreateInfo {
                        flags: vk::FenceCreateFlags::SIGNALED,
                        ..Default::default()
                    },
                    None,
                )
                .map_err(vkfmt)?;

            logi!(
                "swapchain {:?} {}x{}，{} 张图",
                format,
                chain.extent.width,
                chain.extent.height,
                chain.views.len()
            );

            Ok(Self {
                instance,
                surface_loader,
                surface,
                physical,
                device,
                render_pass,
                format,
                queue,
                cmd_pool,
                cmd_buf,
                img_available,
                render_done,
                in_flight,
                chain,
                want: None,
                start: Instant::now(),
            })
        }
    }

    fn run(&mut self, rx: Receiver<Cmd>) {
        loop {
            match rx.try_recv() {
                Ok(Cmd::Quit) | Err(TryRecvError::Disconnected) => break,
                Ok(Cmd::Resize(w, h)) => {
                    self.want = Some(vk::Extent2D {
                        width: w,
                        height: h,
                    })
                }
                Err(TryRecvError::Empty) => {}
            }

            if let Some(want) = self.want.take() {
                if want.width != self.chain.extent.width || want.height != self.chain.extent.height {
                    logi!("重建交换链 → {}x{}", want.width, want.height);
                    if let Err(e) = self.recreate(Some(want)) {
                        loge!("重建交换链失败: {e}");
                    }
                }
            }

            let t = self.start.elapsed().as_secs_f32();
            if let Err(e) = self.draw(t) {
                loge!("draw: {e:?}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        logi!("渲染循环退出");
    }

    fn recreate(&mut self, want: Option<vk::Extent2D>) -> Result<(), String> {
        unsafe {
            self.device
                .device_wait_idle()
                .map_err(|e| format!("wait_idle: {e:?}"))?;

            let old_swapchain = self.chain.swapchain;
            let mut new_chain = Chain::create(
                &self.device,
                self.physical,
                &self.surface_loader,
                self.surface,
                &self.instance,
                self.render_pass,
                self.format,
                want,
                Some(old_swapchain),
            )?;

            // 新链已建立，旧视图/帧缓冲/交换链才能拆
            std::mem::swap(&mut self.chain, &mut new_chain);
            new_chain.destroy(&self.device);
            Ok(())
        }
    }

    fn draw(&mut self, t: f32) -> Result<(), vk::Result> {
        unsafe {
            self.device
                .wait_for_fences(&[self.in_flight], true, u64::MAX)?;

            let image_index = match self.chain.loader.acquire_next_image(
                self.chain.swapchain,
                u64::MAX,
                self.img_available,
                vk::Fence::null(),
            ) {
                Ok((idx, _)) => idx,
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    let _ = self.recreate(None);
                    return Ok(());
                }
                Err(e) => return Err(e),
            };

            self.device.reset_fences(&[self.in_flight])?;

            let cb = self.cmd_buf;
            self.device
                .reset_command_buffer(cb, vk::CommandBufferResetFlags::empty())?;
            self.device
                .begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default())?;

            // 时间驱动的颜色：证明在持续出帧
            let r = 0.5 + 0.5 * (t * 0.7).sin();
            let g = 0.5 + 0.5 * (t * 0.9 + 2.1).sin();
            let b = 0.5 + 0.5 * (t * 1.1 + 4.2).sin();
            let clear = [vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [r, g, b, 1.0],
                },
            }];

            self.device.cmd_begin_render_pass(
                cb,
                &vk::RenderPassBeginInfo {
                    render_pass: self.render_pass,
                    framebuffer: self.chain.framebuffers[image_index as usize],
                    render_area: vk::Rect2D {
                        offset: vk::Offset2D { x: 0, y: 0 },
                        extent: self.chain.extent,
                    },
                    clear_value_count: 1,
                    p_clear_values: clear.as_ptr(),
                    ..Default::default()
                },
                vk::SubpassContents::INLINE,
            );
            self.device.cmd_end_render_pass(cb);
            self.device.end_command_buffer(cb)?;

            let wait_sems = [self.img_available];
            let wait_stages = [vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT];
            let signal_sems = [self.render_done];
            let cmds = [cb];
            self.device.queue_submit(
                self.queue,
                &[vk::SubmitInfo {
                    wait_semaphore_count: 1,
                    p_wait_semaphores: wait_sems.as_ptr(),
                    p_wait_dst_stage_mask: wait_stages.as_ptr(),
                    command_buffer_count: 1,
                    p_command_buffers: cmds.as_ptr(),
                    signal_semaphore_count: 1,
                    p_signal_semaphores: signal_sems.as_ptr(),
                    ..Default::default()
                }],
                self.in_flight,
            )?;

            let swapchains = [self.chain.swapchain];
            let indices = [image_index];
            match self.chain.loader.queue_present(
                self.queue,
                &vk::PresentInfoKHR {
                    wait_semaphore_count: 1,
                    p_wait_semaphores: signal_sems.as_ptr(),
                    swapchain_count: 1,
                    p_swapchains: swapchains.as_ptr(),
                    p_image_indices: indices.as_ptr(),
                    ..Default::default()
                },
            ) {
                Ok(_) => Ok(()),
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) | Err(vk::Result::SUBOPTIMAL_KHR) => {
                    let _ = self.recreate(None);
                    Ok(())
                }
                Err(e) => Err(e),
            }
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            self.chain.destroy(&self.device);
            self.device.destroy_fence(self.in_flight, None);
            self.device.destroy_semaphore(self.render_done, None);
            self.device.destroy_semaphore(self.img_available, None);
            self.device.destroy_command_pool(self.cmd_pool, None);
            self.device.destroy_render_pass(self.render_pass, None);
            self.device.destroy_device(None);
            self.surface_loader.destroy_surface(self.surface, None);
            self.instance.destroy_instance(None);
        }
    }
}

fn vkfmt(e: vk::Result) -> String {
    format!("{e:?}")
}

fn pick_format(
    surface_loader: &ash::khr::surface::Instance,
    physical: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
) -> Result<vk::Format, String> {
    unsafe {
        let formats = surface_loader
            .get_physical_device_surface_formats(physical, surface)
            .map_err(|e| format!("surface_formats: {e:?}"))?;
        let chosen = formats
            .iter()
            .find(|f| {
                f.format == vk::Format::B8G8R8A8_UNORM
                    && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
            })
            .or_else(|| {
                formats.iter().find(|f| {
                    f.format == vk::Format::R8G8B8A8_UNORM
                        && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
                })
            })
            .or_else(|| formats.first())
            .ok_or("surface 没有可用格式")?;
        Ok(chosen.format)
    }
}

fn pick_device(
    instance: &ash::Instance,
    surface_loader: &ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<(vk::PhysicalDevice, u32), String> {
    unsafe {
        let devices = instance
            .enumerate_physical_devices()
            .map_err(|e| format!("enumerate_physical_devices: {e:?}"))?;
        for pd in devices {
            let props = instance.get_physical_device_properties(pd);
            let families = instance.get_physical_device_queue_family_properties(pd);
            // 同时需要 VK_KHR_swapchain（设备扩展）
            let dev_exts = instance
                .enumerate_device_extension_properties(pd)
                .unwrap_or_default();
            let has_swapchain = dev_exts
                .iter()
                .any(|e| e.extension_name_as_c_str() == Ok(ash::khr::swapchain::NAME));
            if !has_swapchain {
                continue;
            }
            for (i, f) in families.iter().enumerate() {
                let graphics = f.queue_flags.contains(vk::QueueFlags::GRAPHICS);
                let present = surface_loader
                    .get_physical_device_surface_support(pd, i as u32, surface)
                    .unwrap_or(false);
                if graphics && present {
                    let name = CStr::from_ptr(props.device_name.as_ptr()).to_string_lossy();
                    logi!("选中 GPU: {name}");
                    return Ok((pd, i as u32));
                }
            }
        }
        Err("没有同时支持图形/呈现队列与 swapchain 的设备".into())
    }
}

fn create_render_pass(device: &ash::Device, format: vk::Format) -> Result<vk::RenderPass, String> {
    unsafe {
        let attachment = vk::AttachmentDescription {
            format,
            samples: vk::SampleCountFlags::TYPE_1,
            load_op: vk::AttachmentLoadOp::CLEAR,
            store_op: vk::AttachmentStoreOp::STORE,
            stencil_load_op: vk::AttachmentLoadOp::DONT_CARE,
            stencil_store_op: vk::AttachmentStoreOp::DONT_CARE,
            initial_layout: vk::ImageLayout::UNDEFINED,
            final_layout: vk::ImageLayout::PRESENT_SRC_KHR,
            ..Default::default()
        };
        let color_refs = [vk::AttachmentReference {
            attachment: 0,
            layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        }];
        let subpass = vk::SubpassDescription {
            pipeline_bind_point: vk::PipelineBindPoint::GRAPHICS,
            color_attachment_count: 1,
            p_color_attachments: color_refs.as_ptr(),
            ..Default::default()
        };
        let dep = vk::SubpassDependency {
            src_subpass: vk::SUBPASS_EXTERNAL,
            dst_subpass: 0,
            src_stage_mask: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            dst_stage_mask: vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
            dst_access_mask: vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
            ..Default::default()
        };
        device
            .create_render_pass(
                &vk::RenderPassCreateInfo {
                    attachment_count: 1,
                    p_attachments: &attachment,
                    subpass_count: 1,
                    p_subpasses: &subpass,
                    dependency_count: 1,
                    p_dependencies: &dep,
                    ..Default::default()
                },
                None,
            )
            .map_err(|e| format!("create_render_pass: {e:?}"))
    }
}
