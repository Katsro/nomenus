//! GPU 侧的缓冲与 compute 管线。
//!
//! 第一步只做一件事：把「存储缓冲 + 描述符 + compute 管线 + dispatch」打通，
//! 并在真机上读回校验。世界数据的分区布局等这条链子稳了再往里填。

use ash::vk;

/// 一块存储缓冲，现在用 host-visible 便于直接读写校验。
pub struct Storage {
    pub buf: vk::Buffer,
    mem: vk::DeviceMemory,
    pub mapped: *mut u8,
    pub words: usize,
}

impl Storage {
    pub unsafe fn new(
        device: &ash::Device,
        mem_props: &vk::PhysicalDeviceMemoryProperties,
        words: usize,
    ) -> Result<Self, String> {
        let size = (words * 4) as u64;
        let buf = device
            .create_buffer(
                &vk::BufferCreateInfo {
                    size,
                    usage: vk::BufferUsageFlags::STORAGE_BUFFER,
                    sharing_mode: vk::SharingMode::EXCLUSIVE,
                    ..Default::default()
                },
                None,
            )
            .map_err(|e| format!("create_buffer: {e:?}"))?;

        let req = device.get_buffer_memory_requirements(buf);
        let idx = find_memory_type(
            mem_props,
            req.memory_type_bits,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )
        .ok_or("no HOST_VISIBLE|HOST_COHERENT memory for storage buffer")?;

        let mem = device
            .allocate_memory(
                &vk::MemoryAllocateInfo {
                    allocation_size: req.size,
                    memory_type_index: idx,
                    ..Default::default()
                },
                None,
            )
            .map_err(|e| format!("allocate_memory: {e:?}"))?;
        device
            .bind_buffer_memory(buf, mem, 0)
            .map_err(|e| format!("bind_buffer_memory: {e:?}"))?;
        let mapped = device
            .map_memory(mem, 0, req.size, vk::MemoryMapFlags::empty())
            .map_err(|e| format!("map_memory: {e:?}"))? as *mut u8;

        std::ptr::write_bytes(mapped, 0, size as usize);
        Ok(Self {
            buf,
            mem,
            mapped,
            words,
        })
    }

    pub unsafe fn words(&self) -> &[u32] {
        std::slice::from_raw_parts(self.mapped as *const u32, self.words)
    }

    pub unsafe fn destroy(&mut self, device: &ash::Device) {
        device.unmap_memory(self.mem);
        device.destroy_buffer(self.buf, None);
        device.free_memory(self.mem, None);
    }
}

fn find_memory_type(
    props: &vk::PhysicalDeviceMemoryProperties,
    filter: u32,
    want: vk::MemoryPropertyFlags,
) -> Option<u32> {
    (0..props.memory_type_count).find(|i| {
        let bit = 1u32 << i;
        filter & bit != 0 && props.memory_types[*i as usize].property_flags.contains(want)
    })
}

fn spv_words(bytes: &[u8]) -> Vec<u32> {
    let mut words = vec![0u32; bytes.len().div_ceil(4)];
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), words.as_mut_ptr() as *mut u8, bytes.len());
    }
    words
}

/// 跑 `gen.comp` 生成一块 16³，返回落堆后的 2048 字。
#[allow(clippy::too_many_arguments)]
pub unsafe fn gen_chunk(
    device: &ash::Device,
    queue: vk::Queue,
    cmd_pool: vk::CommandPool,
    mem_props: &vk::PhysicalDeviceMemoryProperties,
    prog: &[u32],
    var_idx: [i32; 4],
    seed: i32,
) -> Result<Vec<u32>, String> {
    let mut storage = Storage::new(device, mem_props, 2048)?;
    let mut prog_buf = Storage::new(device, mem_props, prog.len().max(2))?;
    std::ptr::copy_nonoverlapping(
        prog.as_ptr() as *const u8,
        prog_buf.mapped,
        prog.len() * 4,
    );
    let result = run_gen(device, queue, cmd_pool, &storage, &prog_buf, prog.len() as u32, var_idx, seed);
    prog_buf.destroy(device);
    let words = if result.is_ok() {
        storage.words().to_vec()
    } else {
        Vec::new()
    };
    storage.destroy(device);
    result.map(|_| words)
}

unsafe fn run_gen(
    device: &ash::Device,
    queue: vk::Queue,
    cmd_pool: vk::CommandPool,
    storage: &Storage,
    prog_buf: &Storage,
    n_words: u32,
    var_idx: [i32; 4],
    seed: i32,
) -> Result<(), String> {
    let set_layout = device
        .create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo {
                binding_count: 2,
                p_bindings: [
                    vk::DescriptorSetLayoutBinding {
                        binding: 0,
                        descriptor_type: vk::DescriptorType::STORAGE_BUFFER,
                        descriptor_count: 1,
                        stage_flags: vk::ShaderStageFlags::COMPUTE,
                        ..Default::default()
                    },
                    vk::DescriptorSetLayoutBinding {
                        binding: 1,
                        descriptor_type: vk::DescriptorType::STORAGE_BUFFER,
                        descriptor_count: 1,
                        stage_flags: vk::ShaderStageFlags::COMPUTE,
                        ..Default::default()
                    },
                ]
                .as_ptr(),
                ..Default::default()
            },
            None,
        )
        .map_err(|e| format!("gen set_layout: {e:?}"))?;

    let pool = device
        .create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo {
                max_sets: 1,
                pool_size_count: 1,
                p_pool_sizes: &vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::STORAGE_BUFFER,
                    descriptor_count: 2,
                },
                ..Default::default()
            },
            None,
        )
        .map_err(|e| format!("gen pool: {e:?}"))?;

    let set = device
        .allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo {
                descriptor_pool: pool,
                descriptor_set_count: 1,
                p_set_layouts: &set_layout,
                ..Default::default()
            },
        )
        .map_err(|e| format!("gen alloc set: {e:?}"))?[0];

    let info = [
        vk::DescriptorBufferInfo {
            buffer: storage.buf,
            offset: 0,
            range: vk::WHOLE_SIZE,
        },
        vk::DescriptorBufferInfo {
            buffer: prog_buf.buf,
            offset: 0,
            range: vk::WHOLE_SIZE,
        },
    ];
    device.update_descriptor_sets(
        &[
            vk::WriteDescriptorSet {
                dst_set: set,
                dst_binding: 0,
                descriptor_count: 1,
                descriptor_type: vk::DescriptorType::STORAGE_BUFFER,
                p_buffer_info: &info[0],
                ..Default::default()
            },
            vk::WriteDescriptorSet {
                dst_set: set,
                dst_binding: 1,
                descriptor_count: 1,
                descriptor_type: vk::DescriptorType::STORAGE_BUFFER,
                p_buffer_info: &info[1],
                ..Default::default()
            },
        ],
        &[],
    );

    let layout = device
        .create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo {
                set_layout_count: 1,
                p_set_layouts: &set_layout,
                push_constant_range_count: 1,
                p_push_constant_ranges: &vk::PushConstantRange {
                    stage_flags: vk::ShaderStageFlags::COMPUTE,
                    offset: 0,
                    size: 24,
                },
                ..Default::default()
            },
            None,
        )
        .map_err(|e| format!("gen layout: {e:?}"))?;

    let spv = spv_words(include_bytes!("../../shaders/gen.comp.spv"));
    let module = device
        .create_shader_module(
            &vk::ShaderModuleCreateInfo {
                code_size: spv.len() * 4,
                p_code: spv.as_ptr(),
                ..Default::default()
            },
            None,
        )
        .map_err(|e| format!("gen module: {e:?}"))?;

    let pipeline = device
        .create_compute_pipelines(
            vk::PipelineCache::null(),
            &[vk::ComputePipelineCreateInfo {
                stage: vk::PipelineShaderStageCreateInfo {
                    stage: vk::ShaderStageFlags::COMPUTE,
                    module,
                    p_name: c"main".as_ptr(),
                    ..Default::default()
                },
                layout,
                ..Default::default()
            }],
            None,
        )
        .map_err(|(_, e)| format!("gen pipeline: {e:?}"))?[0];

    let cb = device
        .allocate_command_buffers(&vk::CommandBufferAllocateInfo {
            command_pool: cmd_pool,
            level: vk::CommandBufferLevel::PRIMARY,
            command_buffer_count: 1,
            ..Default::default()
        })
        .map_err(|e| format!("gen cb: {e:?}"))?[0];

    device
        .begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default())
        .map_err(|e| format!("gen begin: {e:?}"))?;
    device.cmd_bind_pipeline(cb, vk::PipelineBindPoint::COMPUTE, pipeline);
    device.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::COMPUTE, layout, 0, &[set], &[]);
    let mut pc = [0u8; 24];
    for i in 0..4 {
        pc[i * 4..i * 4 + 4].copy_from_slice(&var_idx[i].to_ne_bytes());
    }
    pc[16..20].copy_from_slice(&n_words.to_ne_bytes());
    pc[20..24].copy_from_slice(&seed.to_ne_bytes());
    device.cmd_push_constants(cb, layout, vk::ShaderStageFlags::COMPUTE, 0, &pc);
    device.cmd_dispatch(cb, 1, 1, 1);
    device.cmd_pipeline_barrier(
        cb,
        vk::PipelineStageFlags::COMPUTE_SHADER,
        vk::PipelineStageFlags::HOST,
        vk::DependencyFlags::empty(),
        &[vk::MemoryBarrier {
            src_access_mask: vk::AccessFlags::SHADER_WRITE,
            dst_access_mask: vk::AccessFlags::HOST_READ,
            ..Default::default()
        }],
        &[],
        &[],
    );
    device
        .end_command_buffer(cb)
        .map_err(|e| format!("gen end: {e:?}"))?;

    let fence = device
        .create_fence(&vk::FenceCreateInfo::default(), None)
        .map_err(|e| format!("gen fence: {e:?}"))?;
    device
        .queue_submit(
            queue,
            &[vk::SubmitInfo {
                command_buffer_count: 1,
                p_command_buffers: &cb,
                ..Default::default()
            }],
            fence,
        )
        .map_err(|e| format!("gen submit: {e:?}"))?;
    device
        .wait_for_fences(&[fence], true, u64::MAX)
        .map_err(|e| format!("gen wait: {e:?}"))?;

    device.destroy_fence(fence, None);
    device.free_command_buffers(cmd_pool, &[cb]);
    device.destroy_pipeline(pipeline, None);
    device.destroy_shader_module(module, None);
    device.destroy_pipeline_layout(layout, None);
    device.destroy_descriptor_pool(pool, None);
    device.destroy_descriptor_set_layout(set_layout, None);
    Ok(())
}

/// 跑一次冒烟 compute：v[i] = i*3 + seed，读回并核对。
/// 返回一行给人看的结论，失败就是 `Err`。
pub unsafe fn smoke(
    device: &ash::Device,
    queue: vk::Queue,
    cmd_pool: vk::CommandPool,
    mem_props: &vk::PhysicalDeviceMemoryProperties,
    seed: u32,
) -> Result<String, String> {
    let count = 16usize;
    let mut storage = Storage::new(device, mem_props, count)?;
    let result = run_smoke(device, queue, cmd_pool, &storage, seed, count);
    storage.destroy(device);
    result
}

unsafe fn run_smoke(
    device: &ash::Device,
    queue: vk::Queue,
    cmd_pool: vk::CommandPool,
    storage: &Storage,
    seed: u32,
    count: usize,
) -> Result<String, String> {
    let set_layout = device
        .create_descriptor_set_layout(
            &vk::DescriptorSetLayoutCreateInfo {
                binding_count: 1,
                p_bindings: &vk::DescriptorSetLayoutBinding {
                    binding: 0,
                    descriptor_type: vk::DescriptorType::STORAGE_BUFFER,
                    descriptor_count: 1,
                    stage_flags: vk::ShaderStageFlags::COMPUTE,
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
        )
        .map_err(|e| format!("create_descriptor_set_layout: {e:?}"))?;

    let pool = device
        .create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo {
                max_sets: 1,
                pool_size_count: 1,
                p_pool_sizes: &vk::DescriptorPoolSize {
                    ty: vk::DescriptorType::STORAGE_BUFFER,
                    descriptor_count: 1,
                },
                ..Default::default()
            },
            None,
        )
        .map_err(|e| format!("create_descriptor_pool: {e:?}"))?;

    let sets = device
        .allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo {
                descriptor_pool: pool,
                descriptor_set_count: 1,
                p_set_layouts: &set_layout,
                ..Default::default()
            },
        )
        .map_err(|e| format!("allocate_descriptor_sets: {e:?}"))?;
    let set = sets[0];

    let info = [vk::DescriptorBufferInfo {
        buffer: storage.buf,
        offset: 0,
        range: vk::WHOLE_SIZE,
    }];
    device.update_descriptor_sets(
        &[vk::WriteDescriptorSet {
            dst_set: set,
            dst_binding: 0,
            descriptor_count: 1,
            descriptor_type: vk::DescriptorType::STORAGE_BUFFER,
            p_buffer_info: info.as_ptr(),
            ..Default::default()
        }],
        &[],
    );

    let push = [vk::PushConstantRange {
        stage_flags: vk::ShaderStageFlags::COMPUTE,
        offset: 0,
        size: 4,
    }];
    let layout = device
        .create_pipeline_layout(
            &vk::PipelineLayoutCreateInfo {
                set_layout_count: 1,
                p_set_layouts: &set_layout,
                push_constant_range_count: 1,
                p_push_constant_ranges: push.as_ptr(),
                ..Default::default()
            },
            None,
        )
        .map_err(|e| format!("create_pipeline_layout: {e:?}"))?;

    let spv = spv_words(include_bytes!("../../shaders/smoke.comp.spv"));
    let module = device
        .create_shader_module(
            &vk::ShaderModuleCreateInfo {
                code_size: spv.len() * 4,
                p_code: spv.as_ptr(),
                ..Default::default()
            },
            None,
        )
        .map_err(|e| format!("create_shader_module: {e:?}"))?;

    let pipeline = device
        .create_compute_pipelines(
            vk::PipelineCache::null(),
            &[vk::ComputePipelineCreateInfo {
                stage: vk::PipelineShaderStageCreateInfo {
                    stage: vk::ShaderStageFlags::COMPUTE,
                    module,
                    p_name: c"main".as_ptr(),
                    ..Default::default()
                },
                layout,
                ..Default::default()
            }],
            None,
        )
        .map_err(|(_, e)| format!("create_compute_pipelines: {e:?}"))?[0];

    let cb = device
        .allocate_command_buffers(&vk::CommandBufferAllocateInfo {
            command_pool: cmd_pool,
            level: vk::CommandBufferLevel::PRIMARY,
            command_buffer_count: 1,
            ..Default::default()
        })
        .map_err(|e| format!("allocate_command_buffers: {e:?}"))?[0];

    device
        .begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default())
        .map_err(|e| format!("begin_command_buffer: {e:?}"))?;
    device.cmd_bind_pipeline(cb, vk::PipelineBindPoint::COMPUTE, pipeline);
    device.cmd_bind_descriptor_sets(
        cb,
        vk::PipelineBindPoint::COMPUTE,
        layout,
        0,
        &[set],
        &[],
    );
    device.cmd_push_constants(cb, layout, vk::ShaderStageFlags::COMPUTE, 0, &seed.to_ne_bytes());
    device.cmd_dispatch(cb, 1, 1, 1);
    device.cmd_pipeline_barrier(
        cb,
        vk::PipelineStageFlags::COMPUTE_SHADER,
        vk::PipelineStageFlags::HOST,
        vk::DependencyFlags::empty(),
        &[vk::MemoryBarrier {
            src_access_mask: vk::AccessFlags::SHADER_WRITE,
            dst_access_mask: vk::AccessFlags::HOST_READ,
            ..Default::default()
        }],
        &[],
        &[],
    );
    device
        .end_command_buffer(cb)
        .map_err(|e| format!("end_command_buffer: {e:?}"))?;

    let fence = device
        .create_fence(&vk::FenceCreateInfo::default(), None)
        .map_err(|e| format!("create_fence: {e:?}"))?;
    device
        .queue_submit(
            queue,
            &[vk::SubmitInfo {
                command_buffer_count: 1,
                p_command_buffers: &cb,
                ..Default::default()
            }],
            fence,
        )
        .map_err(|e| format!("queue_submit: {e:?}"))?;
    device
        .wait_for_fences(&[fence], true, u64::MAX)
        .map_err(|e| format!("wait_for_fences: {e:?}"))?;

    let got = storage.words();
    let mut bad = 0;
    for i in 0..count {
        if got[i] != (i as u32) * 3 + seed {
            bad += 1;
        }
    }

    device.destroy_fence(fence, None);
    device.free_command_buffers(cmd_pool, &[cb]);
    device.destroy_pipeline(pipeline, None);
    device.destroy_shader_module(module, None);
    device.destroy_pipeline_layout(layout, None);
    device.destroy_descriptor_pool(pool, None);
    device.destroy_descriptor_set_layout(set_layout, None);

    if bad != 0 {
        return Err(format!("smoke: {bad}/{count} words wrong, first={}", got[0]));
    }
    Ok(format!("smoke ok: {} words, v[0]={}", count, got[0]))
}
