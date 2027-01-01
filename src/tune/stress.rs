//! The GPU test. Uses Vulkan, which comes with every NVIDIA driver.
//! Runs as its own process: `throttle --stress <card> <load> <seconds>`.
//! Prints one line of JSON at the end.

use super::logic::Load;
use ash::vk;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const CORE: &[u8] = include_bytes!("shaders/core.spv");
const MEMORY: &[u8] = include_bytes!("shaders/memory.spv");

/// Each piece of work takes about this long, so your desktop stays usable
/// and Windows never thinks the driver is stuck.
const PIECE: Duration = Duration::from_millis(12);
const GROUP: u32 = 256;
const CORE_GROUPS: u32 = 4096;
/// Words each worker handles in the memory test. Same number as in the shader.
const EACH: u32 = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Work per second.
    pub core: f64,
    pub mem: f64,
    pub errors: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The driver gave up in the middle. The clock was too high.
    Lost,
    /// The test can not run here at all.
    CanNotRun(String),
}

impl From<vk::Result> for Failure {
    fn from(e: vk::Result) -> Self {
        match e {
            vk::Result::ERROR_DEVICE_LOST => Failure::Lost,
            e => Failure::CanNotRun(format!("Vulkan said {e}")),
        }
    }
}

/// Which card to test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    /// PCI vendor and device id of the NVIDIA GPU.
    Pci { vendor: u32, device: u32 },
    /// Whatever is there. For tests on a PC without NVIDIA.
    Any,
}

impl Card {
    /// NVML packs both ids into one number.
    pub fn from_nvml(id: u32) -> Self {
        Card::Pci { vendor: id & 0xFFFF, device: id >> 16 }
    }

    pub fn to_arg(self) -> String {
        match self {
            Card::Pci { vendor, device } => format!("{vendor:x}:{device:x}"),
            Card::Any => "any".into(),
        }
    }

    pub fn from_arg(s: &str) -> Option<Self> {
        if s == "any" {
            return Some(Card::Any);
        }
        let (v, d) = s.split_once(':')?;
        Some(Card::Pci {
            vendor: u32::from_str_radix(v, 16).ok()?,
            device: u32::from_str_radix(d, 16).ok()?,
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Push {
    first: u32,
    rounds: u32,
    sabotage: u32,
    count: u32,
}

/// Runs the test. `sabotage` breaks one answer on purpose, to prove that we notice.
pub fn run(card: Card, load: Load, time: Duration, sabotage: bool) -> Result<Report, Failure> {
    let mut gpu = Vulkan::open(card)?;
    let (core_time, mem_time) = match load {
        Load::Core => (time, Duration::ZERO),
        Load::Mem => (Duration::ZERO, time),
        Load::Both => (time / 2, time / 2),
    };
    let core = gpu.core_test(core_time, sabotage)?;
    let mem = gpu.mem_test(mem_time, sabotage)?;
    Ok(Report { core, mem, errors: gpu.errors() })
}

struct Buffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
}

struct Vulkan {
    // Keeps the library loaded.
    _entry: ash::Entry,
    instance: ash::Instance,
    device: ash::Device,
    queue: vk::Queue,
    pool: vk::CommandPool,
    commands: vk::CommandBuffer,
    fence: vk::Fence,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    sets: vk::DescriptorPool,
    set: vk::DescriptorSet,
    pipelines: [vk::Pipeline; 2],
    answers: Buffer,
    big: Buffer,
    /// Where the CPU can read the answers.
    answers_ptr: *const u32,
    words: u32,
}

impl Vulkan {
    fn open(card: Card) -> Result<Self, Failure> {
        unsafe {
            let entry = ash::Entry::load()
                .map_err(|_| Failure::CanNotRun("Vulkan is not installed".into()))?;
            let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_1);
            let info = vk::InstanceCreateInfo::default().application_info(&app);
            let instance = entry.create_instance(&info, None)?;
            let found = instance.enumerate_physical_devices()?.into_iter().find(|p| {
                let props = instance.get_physical_device_properties(*p);
                match card {
                    Card::Any => true,
                    Card::Pci { vendor, device } => {
                        props.vendor_id == vendor && props.device_id == device
                    }
                }
            });
            let Some(physical) = found else {
                instance.destroy_instance(None);
                return Err(Failure::CanNotRun("Vulkan does not see your NVIDIA GPU".into()));
            };
            let family = instance
                .get_physical_device_queue_family_properties(physical)
                .iter()
                .position(|q| q.queue_flags.contains(vk::QueueFlags::COMPUTE))
                .ok_or_else(|| Failure::CanNotRun("this GPU can not do compute work".into()))?
                as u32;
            let priority = [0.5];
            let queues = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family)
                .queue_priorities(&priority)];
            let info = vk::DeviceCreateInfo::default().queue_create_infos(&queues);
            let device = instance.create_device(physical, &info, None)?;
            let queue = device.get_device_queue(family, 0);

            let pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            let commands = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .command_buffer_count(1),
            )?[0];
            let fence = device.create_fence(&vk::FenceCreateInfo::default(), None)?;

            let kinds = instance.get_physical_device_memory_properties(physical);
            let limits = instance.get_physical_device_properties(physical).limits;
            let make = |size: u64, want: vk::MemoryPropertyFlags| -> Result<Buffer, vk::Result> {
                let buffer = device.create_buffer(
                    &vk::BufferCreateInfo::default()
                        .size(size)
                        .usage(vk::BufferUsageFlags::STORAGE_BUFFER),
                    None,
                )?;
                let need = device.get_buffer_memory_requirements(buffer);
                let kind = (0..kinds.memory_type_count)
                    .find(|i| {
                        need.memory_type_bits & (1 << i) != 0
                            && kinds.memory_types[*i as usize].property_flags.contains(want)
                    })
                    .ok_or(vk::Result::ERROR_OUT_OF_DEVICE_MEMORY)?;
                let info = vk::MemoryAllocateInfo::default()
                    .allocation_size(need.size)
                    .memory_type_index(kind);
                let memory = match device.allocate_memory(&info, None) {
                    Ok(m) => m,
                    Err(e) => {
                        device.destroy_buffer(buffer, None);
                        return Err(e);
                    }
                };
                device.bind_buffer_memory(buffer, memory, 0)?;
                Ok(Buffer { buffer, memory })
            };
            let answers = make(
                4 * 1025,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            )?;
            let ptr = device.map_memory(answers.memory, 0, vk::WHOLE_SIZE, Default::default())?;
            std::ptr::write_bytes(ptr.cast::<u32>(), 0, 1025);

            // As much VRAM as we can get, but not so much that a small card runs out.
            let most = u64::from(limits.max_storage_buffer_range)
                .min(u64::from(limits.max_compute_work_group_count[0]) * (GROUP * EACH) as u64 * 4)
                .min(1 << 30);
            let mut size = most / 4096 * 4096;
            let big = loop {
                match make(size, vk::MemoryPropertyFlags::DEVICE_LOCAL) {
                    Ok(b) => break b,
                    Err(_) if size > 32 << 20 => size = size / 2 / 4096 * 4096,
                    Err(e) => return Err(e.into()),
                }
            };

            let bindings = [0, 1].map(|i| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(i)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::COMPUTE)
            });
            let set_layout = device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?;
            let sizes = [vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(2)];
            let sets = device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),
                None,
            )?;
            let layouts = [set_layout];
            let set = device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(sets)
                    .set_layouts(&layouts),
            )?[0];
            for (i, b) in [&answers, &big].into_iter().enumerate() {
                let info =
                    [vk::DescriptorBufferInfo::default().buffer(b.buffer).range(vk::WHOLE_SIZE)];
                let write = vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(i as u32)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .buffer_info(&info);
                device.update_descriptor_sets(&[write], &[]);
            }
            let push = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
                .size(size_of::<Push>() as u32)];
            let layout = device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&layouts)
                    .push_constant_ranges(&push),
                None,
            )?;
            let mut pipelines = [vk::Pipeline::null(); 2];
            for (spot, code) in pipelines.iter_mut().zip([CORE, MEMORY]) {
                let words = ash::util::read_spv(&mut std::io::Cursor::new(code))
                    .map_err(|e| Failure::CanNotRun(e.to_string()))?;
                let module = device.create_shader_module(
                    &vk::ShaderModuleCreateInfo::default().code(&words),
                    None,
                )?;
                let stage = vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::COMPUTE)
                    .module(module)
                    .name(c"main");
                let info = vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout);
                let made = device.create_compute_pipelines(Default::default(), &[info], None);
                device.destroy_shader_module(module, None);
                *spot = made.map_err(|(_, e)| e)?[0];
            }
            Ok(Self {
                _entry: entry,
                instance,
                device,
                queue,
                pool,
                commands,
                fence,
                set_layout,
                layout,
                sets,
                set,
                pipelines,
                answers,
                big,
                answers_ptr: ptr.cast(),
                words: (size / 4) as u32,
            })
        }
    }

    /// Runs one piece of work and waits for it.
    fn piece(&mut self, pipeline: usize, groups: u32, push: Push) -> Result<Duration, Failure> {
        let d = &self.device;
        unsafe {
            d.begin_command_buffer(self.commands, &vk::CommandBufferBeginInfo::default())?;
            let bind = vk::PipelineBindPoint::COMPUTE;
            d.cmd_bind_pipeline(self.commands, bind, self.pipelines[pipeline]);
            d.cmd_bind_descriptor_sets(self.commands, bind, self.layout, 0, &[self.set], &[]);
            let bytes = std::slice::from_raw_parts((&raw const push).cast(), size_of::<Push>());
            let stage = vk::ShaderStageFlags::COMPUTE;
            d.cmd_push_constants(self.commands, self.layout, stage, 0, bytes);
            d.cmd_dispatch(self.commands, groups, 1, 1);
            // The next piece and the CPU both need to see what this one wrote.
            let seen = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(
                    vk::AccessFlags::SHADER_READ
                        | vk::AccessFlags::SHADER_WRITE
                        | vk::AccessFlags::HOST_READ,
                )];
            d.cmd_pipeline_barrier(
                self.commands,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::HOST,
                Default::default(),
                &seen,
                &[],
                &[],
            );
            d.end_command_buffer(self.commands)?;
            let start = Instant::now();
            let list = [self.commands];
            let submit = [vk::SubmitInfo::default().command_buffers(&list)];
            d.queue_submit(self.queue, &submit, self.fence)?;
            match d.wait_for_fences(&[self.fence], true, 10_000_000_000) {
                // Ten seconds for something that takes milliseconds: the driver is stuck.
                Err(vk::Result::TIMEOUT) => return Err(Failure::Lost),
                r => r?,
            }
            d.reset_fences(&[self.fence])?;
            Ok(start.elapsed())
        }
    }

    fn core_test(&mut self, time: Duration, sabotage: bool) -> Result<f64, Failure> {
        if time.is_zero() {
            return Ok(0.0);
        }
        // Find out how much work fits into one piece on this GPU.
        let mut rounds = 64u32;
        loop {
            let push = Push { first: 1, rounds, sabotage: 0, count: 0 };
            let took = self.piece(0, CORE_GROUPS, push)?;
            if took >= PIECE / 2 || rounds >= 1 << 16 {
                break;
            }
            rounds *= 2;
        }
        let mut busy = Duration::ZERO;
        let mut work = 0u64;
        let start = Instant::now();
        while start.elapsed() < time {
            let push = Push { first: 0, rounds, sabotage: sabotage.into(), count: 0 };
            busy += self.piece(0, CORE_GROUPS, push)?;
            work += u64::from(rounds) * u64::from(CORE_GROUPS * GROUP);
        }
        Ok(work as f64 / busy.as_secs_f64().max(1e-6))
    }

    fn mem_test(&mut self, time: Duration, sabotage: bool) -> Result<f64, Failure> {
        if time.is_zero() {
            return Ok(0.0);
        }
        let groups = (self.words / EACH).div_ceil(GROUP);
        let count = self.words;
        self.piece(1, groups, Push { first: 1, rounds: 1, sabotage: 0, count })?;
        let mut busy = Duration::ZERO;
        let mut work = 0u64;
        let mut rounds = 1;
        let start = Instant::now();
        while start.elapsed() < time {
            rounds += 1;
            let push = Push { first: 0, rounds, sabotage: sabotage.into(), count };
            busy += self.piece(1, groups, push)?;
            // Every word is read once and written once.
            work += u64::from(count) * 8;
        }
        Ok(work as f64 / busy.as_secs_f64().max(1e-6))
    }

    fn errors(&self) -> u32 {
        // The GPU is done at this point and the memory is coherent.
        unsafe { self.answers_ptr.read_volatile() }
    }
}

impl Drop for Vulkan {
    fn drop(&mut self) {
        let d = &self.device;
        unsafe {
            let _ = d.device_wait_idle();
            for p in self.pipelines {
                d.destroy_pipeline(p, None);
            }
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_descriptor_pool(self.sets, None);
            d.destroy_descriptor_set_layout(self.set_layout, None);
            for b in [&self.answers, &self.big] {
                d.destroy_buffer(b.buffer, None);
                d.free_memory(b.memory, None);
            }
            d.destroy_fence(self.fence, None);
            d.destroy_command_pool(self.pool, None);
            d.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_ids_survive_the_command_line() {
        let c = Card::from_nvml(0x28A1_10DE);
        assert_eq!(c, Card::Pci { vendor: 0x10DE, device: 0x28A1 });
        assert_eq!(Card::from_arg(&c.to_arg()), Some(c));
        assert_eq!(Card::from_arg("any"), Some(Card::Any));
        assert_eq!(Card::from_arg("hello"), None);
    }
}
